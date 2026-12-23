//! Diff-to-ALTER: the statements that bring a live database's tables in line
//! with a model.
//!
//! The live side is a model built by reverse engineering
//! ([`crate::reverse_engineer`]), so both sides are compared in the same
//! terms. Tables are matched by schema and name and columns by name, both
//! ignoring case. A rename therefore looks like a drop plus an add; the plan
//! says so in its notes.
//!
//! Each step says whether it can destroy data (dropping a table or column,
//! narrowing a type). The caller shows that to the user and runs nothing
//! without confirmation. Changes a dialect cannot make with `ALTER TABLE`
//! (for example a type change on SQLite, which needs a table rebuild) are
//! not attempted: they are listed in [`MigrationPlan::manual`].

use std::collections::HashSet;

use serde::Serialize;

use crate::ddl::{create_table, creation_order, fk_clause, fk_relationships, quote, table_name};
use crate::model::{Column, DataModel, Dialect, Entity, Relationship};
use crate::types;
use crate::validate::{Issue, Severity, validate};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MigrationStep {
    /// One SQL statement, ending with `;`.
    pub sql: String,
    /// What the statement does, in words.
    pub summary: String,
    /// Dropping a table or column, or changing a column's type, can lose data.
    pub destructive: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MigrationPlan {
    pub steps: Vec<MigrationStep>,
    /// Differences that are not turned into SQL, with the reason.
    pub manual: Vec<String>,
}

impl MigrationPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.manual.is_empty()
    }

    pub fn has_destructive(&self) -> bool {
        self.steps.iter().any(|s| s.destructive)
    }

    /// The steps as one script, destructive ones marked with a comment.
    pub fn script(&self) -> String {
        let mut out = String::new();
        for s in &self.steps {
            out.push_str(&format!(
                "-- {}{}\n{}\n",
                if s.destructive {
                    "[may lose data] "
                } else {
                    ""
                },
                crate::ddl::comment_text(&s.summary),
                s.sql.trim()
            ));
        }
        for m in &self.manual {
            out.push_str(&format!(
                "-- Not changed: {}\n",
                crate::ddl::comment_text(m)
            ));
        }
        out
    }
}

/// Options for [`diff`].
#[derive(Debug, Clone, Copy, Default)]
pub struct DiffOptions {
    /// Drop live tables that the model does not have. Off by default: a
    /// model often covers only part of a database.
    pub drop_missing_tables: bool,
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn find_entity<'a>(live: &'a DataModel, e: &Entity) -> Option<&'a Entity> {
    live.entities.iter().find(|l| {
        same_name(&l.name, &e.name)
            && match (&l.schema, &e.schema) {
                (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => same_name(a, b),
                _ => true,
            }
    })
}

/// A type in canonical form for comparison: aliases folded, then rendered
/// for the dialect, with integer display widths (MySQL `int(11)`) ignored.
/// A type name with its aliases folded (`int4` → `integer`).
fn fold(name: &str) -> &str {
    match name {
        "int" | "int4" | "serial" | "integer" | "mediumint" => "integer",
        "int8" | "bigserial" => "bigint",
        "int2" | "smallserial" => "smallint",
        "character varying" | "nvarchar" => "varchar",
        "character" | "bpchar" | "nchar" => "char",
        "numeric" => "decimal",
        "float8" | "double precision" => "double",
        "float4" => "real",
        "bool" => "boolean",
        "timestamp without time zone" | "datetime" => "timestamp",
        "timestamp with time zone" => "timestamptz",
        "time without time zone" => "time",
        "jsonb" => "json",
        "bytea" => "blob",
        other => other,
    }
}

fn canonical_type(data_type: &str, dialect: Dialect) -> String {
    let (name, args) = types::split_type(data_type);
    let folded = fold(&name);
    let args = if types::family(folded) == types::TypeFamily::Integer {
        None
    } else {
        args
    };
    let t = match args {
        Some(a) => format!("{folded}({a})"),
        None => folded.to_string(),
    };
    types::render(&t, dialect).to_ascii_uppercase()
}

/// A default in canonical form: casts (`'a'::text`), outer parentheses and
/// case removed, so `('0')` and `0` compare equal.
fn canonical_default(d: &str) -> String {
    let mut s = d.trim().to_string();
    loop {
        let before = s.clone();
        if let Some(i) = s.rfind("::")
            && !s[i..].contains('\'')
            && !s[i..].contains(')')
        {
            s.truncate(i);
        }
        if s.starts_with('(') && s.ends_with(')') {
            s = s[1..s.len() - 1].trim().to_string();
        }
        if s.len() >= 2
            && s.starts_with('\'')
            && s.ends_with('\'')
            && !s[1..s.len() - 1].contains('\'')
        {
            s = s[1..s.len() - 1].to_string();
        }
        if s == before {
            break;
        }
    }
    s.to_ascii_lowercase()
}

fn is_generated_default(d: &str) -> bool {
    let l = d.to_ascii_lowercase();
    l.starts_with("nextval(") || l.contains("auto_increment") || l.starts_with("generated ")
}

fn defaults_differ(model: &Option<String>, live: &Option<String>) -> bool {
    match (model, live) {
        (None, None) => false,
        (None, Some(l)) => !is_generated_default(l) && !l.eq_ignore_ascii_case("null"),
        (Some(m), None) => !m.eq_ignore_ascii_case("null"),
        (Some(m), Some(l)) => {
            let (a, b) = (canonical_default(m), canonical_default(l));
            // Engines echo numeric defaults in their own form (0 → 0.00).
            match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(x), Ok(y)) => x != y,
                _ => a != b,
            }
        }
    }
}

/// Whether moving from type `from` to type `to` on `d` can lose values: a
/// different family, a smaller type of the same family (`bigint` →
/// `integer`, `double` → `real`, `timestamp` → `date`), or a shorter length,
/// precision or scale (security scan C88). Only changes known to widen are
/// not marked.
fn narrows(from: &str, to: &str, d: Dialect) -> bool {
    use types::TypeFamily as F;
    let family = types::family(from);
    if family != types::family(to) {
        return true;
    }
    let (na, aa) = types::split_type(from);
    let (nb, ab) = types::split_type(to);
    let (na, nb) = (fold(&na), fold(&nb));
    let nums = |s: Option<String>| -> Vec<u64> {
        s.map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default()
    };
    let (a, b) = (nums(aa), nums(ab));
    // Same name: a limit added where there was none, or a smaller one.
    let shorter_args = || match (a.first(), b.first()) {
        (None, Some(_)) => true,
        (Some(x), Some(y)) => y < x || b.get(1).unwrap_or(&0) < a.get(1).unwrap_or(&0),
        _ => false,
    };
    // Room as a number: `None` is unlimited.
    let smaller = |x: Option<u64>, y: Option<u64>| match (x, y) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(x), Some(y)) => y < x,
    };
    match family {
        F::Integer => {
            let rank = |n: &str| match n {
                "tinyint" | "utinyint" => 1,
                "smallint" | "usmallint" => 2,
                "integer" | "uinteger" => 4,
                "bigint" | "ubigint" => 8,
                "hugeint" => 16,
                _ => 0,
            };
            let unsigned = |n: &str| n.starts_with('u');
            rank(nb) < rank(na) || unsigned(na) != unsigned(nb) || (rank(na) == 0 && na != nb)
        }
        F::Float => {
            // MySQL's and DuckDB's FLOAT has four bytes, PostgreSQL's eight.
            let rank = |n: &str| match n {
                "real" => 4,
                "float" if d == Dialect::Postgres => 8,
                "float" => 4,
                _ => 8,
            };
            rank(nb) < rank(na)
        }
        F::Decimal => {
            // (digits before the point, after it); `None` is unlimited.
            let room = |args: &[u64]| -> Option<(u64, u64)> {
                match (args.first(), d) {
                    (Some(&p), _) => {
                        let s = args.get(1).copied().unwrap_or(0);
                        Some((p.saturating_sub(s), s))
                    }
                    (None, Dialect::Mysql) => Some((10, 0)),
                    (None, Dialect::Duckdb) => Some((15, 3)),
                    (None, _) => None,
                }
            };
            match (room(&a), room(&b)) {
                (_, None) => false,
                (None, Some(_)) => true,
                (Some((ia, sa)), Some((ib, sb))) => ib < ia || sb < sa,
            }
        }
        F::Text => {
            let cap = |n: &str, args: &[u64]| -> Option<u64> {
                match (n, args.first(), d) {
                    (_, Some(&len), _) if d != Dialect::Duckdb => Some(len),
                    (_, _, Dialect::Duckdb) => None,
                    ("char", None, _) => Some(1),
                    ("varchar", None, Dialect::Mysql) => Some(255),
                    ("tinytext", ..) => Some(255),
                    ("text", None, Dialect::Mysql) => Some(65_535),
                    ("mediumtext", ..) => Some(16_777_215),
                    ("name", ..) => Some(63),
                    _ => None,
                }
            };
            smaller(cap(na, &a), cap(nb, &b))
        }
        F::Binary => {
            let cap = |n: &str, args: &[u64]| -> Option<u64> {
                match (n, args.first(), d) {
                    (_, Some(&len), _) => Some(len),
                    ("tinyblob", ..) => Some(255),
                    ("blob", None, Dialect::Mysql) => Some(65_535),
                    ("mediumblob", ..) => Some(16_777_215),
                    ("binary" | "varbinary", None, _) => Some(1),
                    _ => None,
                }
            };
            smaller(cap(na, &a), cap(nb, &b))
        }
        F::Temporal => {
            if na == nb {
                return shorter_args();
            }
            // MySQL's TIMESTAMP holds 1970–2038 only.
            let widens = match (na, nb) {
                ("date", "timestamp") => true,
                ("date" | "timestamp", "timestamptz") => d != Dialect::Mysql,
                _ => false,
            };
            !widens || shorter_args()
        }
        F::Json | F::Uuid => false,
        F::Boolean | F::Other => na != nb || shorter_args(),
    }
}

fn column_def(model: &DataModel, c: &Column) -> String {
    let d = model.dialect;
    let mut s = format!("{} {}", quote(d, &c.name), types::render(&c.data_type, d));
    if !c.nullable {
        s.push_str(" NOT NULL");
    }
    if let Some(v) = &c.default_value {
        s.push_str(&format!(" DEFAULT {v}"));
    }
    s
}

/// The statements that make `live` match `model`.
///
/// Refused (with the blocking issues) when the model has validation errors.
pub fn diff(
    model: &DataModel,
    live: &DataModel,
    opts: DiffOptions,
) -> Result<MigrationPlan, Vec<Issue>> {
    let issues = validate(model);
    if issues.iter().any(|i| i.severity == Severity::Error) {
        return Err(issues
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .collect());
    }
    let d = model.dialect;
    let mut plan = MigrationPlan::default();

    let mut creates: Vec<MigrationStep> = Vec::new();
    let mut fk_adds: Vec<MigrationStep> = Vec::new();
    let mut fk_drops: Vec<MigrationStep> = Vec::new();
    let mut table_drops: Vec<MigrationStep> = Vec::new();
    // Tables the model adds, in creation order (parents first).
    let new_ids: HashSet<&str> = model
        .entities
        .iter()
        .filter(|e| find_entity(live, e).is_none())
        .map(|e| e.id.as_str())
        .collect();
    let mut created: HashSet<&str> = HashSet::new();
    let mut later_fks: Vec<(&Relationship, String)> = Vec::new();
    for e in creation_order(model)
        .into_iter()
        .filter(|e| new_ids.contains(e.id.as_str()))
    {
        let mut inline = Vec::new();
        for r in fk_relationships(model).filter(|r| r.child == e.id) {
            let Some(clause) = fk_clause(model, r, d) else {
                continue;
            };
            let parent_ready = !new_ids.contains(r.parent.as_str())
                || created.contains(r.parent.as_str())
                || r.parent == e.id;
            if parent_ready || !matches!(d, Dialect::Postgres | Dialect::Mysql) {
                inline.push(clause);
            } else {
                later_fks.push((r, clause));
            }
        }
        creates.push(MigrationStep {
            sql: create_table(model, e, inline).trim().to_string(),
            summary: format!("Create table {}", e.name),
            destructive: false,
        });
        created.insert(e.id.as_str());
    }

    // Changes to tables both sides have.
    for e in &model.entities {
        let Some(l) = find_entity(live, e) else {
            continue;
        };
        let t = table_name(d, e);
        let steps_before = plan.steps.len();
        for c in &e.columns {
            let Some(lc) = l.column_by_name(&c.name) else {
                if c.expression.is_some() {
                    plan.manual.push(format!(
                        "{}.{} is a calculated column; add it by rebuilding the table",
                        e.name, c.name
                    ));
                    continue;
                }
                if !c.nullable && c.default_value.is_none() {
                    plan.manual.push(format!(
                        "{}.{} is NOT NULL without a default, so it cannot be added to a table that may hold rows; give it a default first",
                        e.name, c.name
                    ));
                    continue;
                }
                if c.primary_key || c.unique {
                    plan.manual.push(format!(
                        "{}.{} is a key column; adding key columns to an existing table is not automated",
                        e.name, c.name
                    ));
                    continue;
                }
                plan.steps.push(MigrationStep {
                    sql: format!("ALTER TABLE {t} ADD COLUMN {};", column_def(model, c)),
                    summary: format!("Add column {}.{}", e.name, c.name),
                    destructive: false,
                });
                continue;
            };
            alter_column(&mut plan, model, e, &t, c, lc);
        }
        for lc in &l.columns {
            if e.column_by_name(&lc.name).is_none() {
                if d == Dialect::Sqlite && (lc.primary_key || lc.unique) {
                    plan.manual.push(format!(
                        "{}.{} is a key column on SQLite, which cannot drop it without a table rebuild",
                        e.name, lc.name
                    ));
                    continue;
                }
                plan.steps.push(MigrationStep {
                    sql: format!("ALTER TABLE {t} DROP COLUMN {};", quote(d, &lc.name)),
                    summary: format!(
                        "Drop column {}.{} (a renamed column also shows as drop and add)",
                        e.name, lc.name
                    ),
                    destructive: true,
                });
            }
        }
        // DuckDB refuses ALTER TABLE on a table that other tables' foreign
        // keys depend on, so those changes cannot be applied in place.
        if d == Dialect::Duckdb
            && plan.steps.len() > steps_before
            && fk_relationships(live).any(|r| r.parent == l.id && r.child != l.id)
        {
            for step in plan.steps.drain(steps_before..).collect::<Vec<_>>() {
                plan.manual.push(format!(
                    "{} (DuckDB cannot alter {} while other tables' foreign keys refer to it)",
                    step.summary, e.name
                ));
            }
        }
        let model_pk: Vec<String> = e
            .primary_key()
            .iter()
            .map(|c| c.name.to_ascii_lowercase())
            .collect();
        let live_pk: Vec<String> = l
            .primary_key()
            .iter()
            .map(|c| c.name.to_ascii_lowercase())
            .collect();
        if model_pk != live_pk {
            plan.manual.push(format!(
                "the primary key of {} differs; changing primary keys is not automated",
                e.name
            ));
        }
    }

    // Foreign keys between tables that both sides have.
    for r in fk_relationships(model) {
        if new_ids.contains(r.child.as_str()) {
            continue;
        }
        if live_has_fk(model, live, r) {
            continue;
        }
        let Some(clause) = fk_clause(model, r, d) else {
            continue;
        };
        let child = model
            .entity(&r.child)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        match d {
            Dialect::Postgres | Dialect::Mysql => later_fks.push((r, clause)),
            _ => plan.manual.push(format!(
                "foreign key {clause} on {child}: {} cannot add foreign keys to an existing table",
                d.token()
            )),
        }
    }
    for (r, clause) in later_fks {
        if let Some(child) = model.entity(&r.child) {
            fk_adds.push(MigrationStep {
                sql: format!("ALTER TABLE {} ADD {clause};", table_name(d, child)),
                summary: format!("Add foreign key from {}", child.name),
                destructive: false,
            });
        }
    }
    for r in fk_relationships(live) {
        if model_has_fk(live, model, r) {
            continue;
        }
        let (Some(child), Some(parent)) = (live.entity(&r.child), live.entity(&r.parent)) else {
            continue;
        };
        // Only for tables the model keeps; dropped tables take their keys along.
        if find_entity(model, child).is_none() {
            continue;
        }
        let name = r.name.trim();
        match (d, name.is_empty()) {
            (Dialect::Postgres, false) => fk_drops.push(MigrationStep {
                sql: format!("ALTER TABLE {} DROP CONSTRAINT {};", table_name(d, child), quote(d, name)),
                summary: format!("Drop foreign key {name} from {} to {}", child.name, parent.name),
                destructive: false,
            }),
            (Dialect::Mysql, false) => fk_drops.push(MigrationStep {
                sql: format!("ALTER TABLE {} DROP FOREIGN KEY {};", table_name(d, child), quote(d, name)),
                summary: format!("Drop foreign key {name} from {} to {}", child.name, parent.name),
                destructive: false,
            }),
            _ => plan.manual.push(format!(
                "the foreign key from {} to {} is not in the model; removing it is not automated on {}",
                child.name,
                parent.name,
                d.token()
            )),
        }
    }

    // Live tables the model does not have.
    let mut extra: Vec<&Entity> = live
        .entities
        .iter()
        .filter(|l| find_entity(model, l).is_none())
        .collect();
    if opts.drop_missing_tables {
        // Children first, so foreign keys do not block the drops.
        let order = creation_order(live);
        extra.sort_by_key(|e| std::cmp::Reverse(order.iter().position(|o| o.id == e.id)));
        for l in extra {
            table_drops.push(MigrationStep {
                sql: format!("DROP TABLE {};", table_name(d, l)),
                summary: format!("Drop table {} (not in the model)", l.name),
                destructive: true,
            });
        }
    } else {
        for l in extra {
            plan.manual.push(format!(
                "table {} is not in the model and is left as it is",
                l.name
            ));
        }
    }
    // Order: old keys go first so columns can change, new tables come after
    // the columns they may refer to, and new keys after their tables.
    let alters = std::mem::take(&mut plan.steps);
    plan.steps = fk_drops
        .into_iter()
        .chain(alters)
        .chain(creates)
        .chain(fk_adds)
        .chain(table_drops)
        .collect();
    Ok(plan)
}

fn alter_column(
    plan: &mut MigrationPlan,
    model: &DataModel,
    e: &Entity,
    t: &str,
    c: &Column,
    lc: &Column,
) {
    let d = model.dialect;
    let col = quote(d, &c.name);
    let type_changed = canonical_type(&c.data_type, d) != canonical_type(&lc.data_type, d);
    let null_changed = c.nullable != lc.nullable && !c.primary_key;
    let default_changed = defaults_differ(&c.default_value, &lc.default_value);
    if !(type_changed || null_changed || default_changed) {
        return;
    }
    let what = |s: &str| format!("{s} of {}.{}", e.name, c.name);
    match d {
        Dialect::Sqlite => {
            let mut parts = Vec::new();
            if type_changed {
                parts.push(format!("type ({} → {})", lc.data_type, c.data_type));
            }
            if null_changed {
                parts.push("nullability".to_string());
            }
            if default_changed {
                parts.push("default".to_string());
            }
            plan.manual.push(format!(
                "{}.{}: {} differ; SQLite cannot alter a column without rebuilding the table",
                e.name,
                c.name,
                parts.join(", ")
            ));
        }
        Dialect::Mysql => {
            // MODIFY restates the whole column, so one statement covers every change.
            plan.steps.push(MigrationStep {
                sql: format!("ALTER TABLE {t} MODIFY COLUMN {};", column_def(model, c)),
                summary: if type_changed {
                    format!(
                        "Change {} ({} → {})",
                        what("the column"),
                        lc.data_type,
                        c.data_type
                    )
                } else {
                    format!("Change {}", what("nullability or default"))
                },
                destructive: type_changed && narrows(&lc.data_type, &c.data_type, d),
            });
        }
        Dialect::Postgres | Dialect::Duckdb => {
            if type_changed {
                let ty = types::render(&c.data_type, d);
                let using = if d == Dialect::Postgres {
                    format!(" USING {col}::{ty}")
                } else {
                    String::new()
                };
                plan.steps.push(MigrationStep {
                    sql: format!("ALTER TABLE {t} ALTER COLUMN {col} TYPE {ty}{using};"),
                    summary: format!(
                        "Change {} ({} → {})",
                        what("the type"),
                        lc.data_type,
                        c.data_type
                    ),
                    destructive: narrows(&lc.data_type, &c.data_type, d),
                });
            }
            if default_changed {
                plan.steps.push(MigrationStep {
                    sql: match &c.default_value {
                        Some(v) => format!("ALTER TABLE {t} ALTER COLUMN {col} SET DEFAULT {v};"),
                        None => format!("ALTER TABLE {t} ALTER COLUMN {col} DROP DEFAULT;"),
                    },
                    summary: format!("Change {}", what("the default")),
                    destructive: false,
                });
            }
            if null_changed {
                plan.steps.push(MigrationStep {
                    sql: format!(
                        "ALTER TABLE {t} ALTER COLUMN {col} {} NOT NULL;",
                        if c.nullable { "DROP" } else { "SET" }
                    ),
                    summary: if c.nullable {
                        format!("Allow NULL in {}.{}", e.name, c.name)
                    } else {
                        format!(
                            "Require values in {}.{} (fails if rows hold NULL)",
                            e.name, c.name
                        )
                    },
                    destructive: false,
                });
            }
        }
    }
}

/// Column-name signature of a foreign key: (child table, parent table, [(child col, parent col)]).
type FkSignature = (String, String, Vec<(String, String)>);

fn fk_signature(m: &DataModel, r: &Relationship) -> Option<FkSignature> {
    let child = m.entity(&r.child)?;
    let parent = m.entity(&r.parent)?;
    let mut cols: Vec<(String, String)> = r
        .columns
        .iter()
        .map(|p| {
            Some((
                child.column(&p.child)?.name.to_ascii_lowercase(),
                parent.column(&p.parent)?.name.to_ascii_lowercase(),
            ))
        })
        .collect::<Option<_>>()?;
    cols.sort();
    Some((
        child.name.to_ascii_lowercase(),
        parent.name.to_ascii_lowercase(),
        cols,
    ))
}

fn live_has_fk(model: &DataModel, live: &DataModel, r: &Relationship) -> bool {
    let Some(sig) = fk_signature(model, r) else {
        return true;
    };
    fk_relationships(live).any(|l| fk_signature(live, l).as_ref() == Some(&sig))
}

fn model_has_fk(live: &DataModel, model: &DataModel, r: &Relationship) -> bool {
    let Some(sig) = fk_signature(live, r) else {
        return true;
    };
    fk_relationships(model).any(|m| fk_signature(model, m).as_ref() == Some(&sig))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::tests_support::shop;

    fn sqls(p: &MigrationPlan) -> Vec<&str> {
        p.steps.iter().map(|s| s.sql.as_str()).collect()
    }

    #[test]
    fn identical_models_need_nothing() {
        let m = shop();
        let plan = diff(&m, &m, DiffOptions::default()).expect("valid");
        assert!(plan.is_empty(), "{plan:?}");
    }

    #[test]
    fn aliases_and_display_widths_are_not_changes() {
        let mut live = shop();
        live.dialect = Dialect::Mysql;
        let mut m = live.clone();
        live.entities[0].columns[0].data_type = "int(11)".into();
        m.entities[0].columns[0].data_type = "integer".into();
        live.entities[1].columns[2].data_type = "NUMERIC(10, 2)".into();
        live.entities[1].columns[2].default_value = Some("'0'".into());
        m.entities[1].columns[2].default_value = Some("0".into());
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        assert!(plan.steps.is_empty(), "{plan:?}");
        assert_eq!(
            canonical_type("character varying(50)", Dialect::Postgres),
            canonical_type("varchar(50)", Dialect::Postgres)
        );
        assert_eq!(canonical_default("('abc'::character varying)"), "abc");
    }

    #[test]
    fn new_tables_and_columns_on_postgres() {
        let live = DataModel {
            dialect: Dialect::Postgres,
            ..shop()
        };
        let mut m = live.clone();
        m.entities[0]
            .columns
            .push(Column::new("c9", "email", "varchar(200)"));
        m.entities.push(Entity {
            id: "e3".into(),
            name: "payments".into(),
            schema: None,
            role: EntityRole::Table,
            description: String::new(),
            columns: vec![
                Column {
                    primary_key: true,
                    nullable: false,
                    ..Column::new("p1", "id", "integer")
                },
                Column::new("p2", "order_id", "integer"),
            ],
            position: Point::default(),
        });
        m.relationships.push(Relationship {
            id: "r9".into(),
            name: String::new(),
            parent: "e2".into(),
            child: "e3".into(),
            cardinality: Cardinality::OneToMany,
            columns: vec![ColumnPair {
                parent: "c3".into(),
                child: "p2".into(),
            }],
            on_delete: RefAction::Cascade,
        });
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        let s = sqls(&plan);
        assert!(s[1].starts_with("CREATE TABLE \"payments\""), "{s:?}");
        assert!(
            s[1].contains("REFERENCES \"orders\" (\"id\") ON DELETE CASCADE"),
            "{s:?}"
        );
        assert!(
            s.contains(&"ALTER TABLE \"customers\" ADD COLUMN \"email\" VARCHAR(200);"),
            "{s:?}"
        );
        assert!(!plan.has_destructive());
    }

    #[test]
    fn type_nullability_and_default_changes_per_dialect() {
        for d in [
            Dialect::Postgres,
            Dialect::Duckdb,
            Dialect::Mysql,
            Dialect::Sqlite,
        ] {
            let live = DataModel {
                dialect: d,
                ..shop()
            };
            let mut m = live.clone();
            // orders.total: decimal(10,2) → decimal(8,2), NOT NULL, default 0.
            let total = &mut m.entities[1].columns[2];
            total.data_type = "decimal(8,2)".into();
            total.nullable = false;
            total.default_value = Some("0".into());
            let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
            match d {
                Dialect::Sqlite => {
                    assert!(plan.steps.is_empty(), "{plan:?}");
                    assert!(plan.manual[0].contains("rebuilding the table"), "{plan:?}");
                }
                Dialect::Mysql => {
                    assert_eq!(
                        sqls(&plan),
                        vec![
                            "ALTER TABLE `orders` MODIFY COLUMN `total` DECIMAL(8,2) NOT NULL DEFAULT 0;"
                        ]
                    );
                    assert!(plan.steps[0].destructive, "precision shrinks");
                }
                _ => {
                    let s = sqls(&plan);
                    assert_eq!(s.len(), 3, "{s:?}");
                    assert!(s[0].contains("ALTER COLUMN \"total\" TYPE"), "{s:?}");
                    assert!(s.iter().any(|x| x.ends_with("SET DEFAULT 0;")), "{s:?}");
                    assert!(s.iter().any(|x| x.ends_with("SET NOT NULL;")), "{s:?}");
                    assert!(plan.steps[0].destructive);
                }
            }
        }
    }

    /// The plan for changing orders.total from `from` to `to` on `d`.
    fn retype(d: Dialect, from: &str, to: &str) -> Result<MigrationPlan, Vec<Issue>> {
        let mut live = DataModel {
            dialect: d,
            ..shop()
        };
        live.entities[1].columns[2].data_type = from.into();
        let mut m = live.clone();
        m.entities[1].columns[2].data_type = to.into();
        diff(&m, &live, DiffOptions::default())
    }

    /// Security scan C88: changes within one family that can lose values
    /// are marked as able to lose data; widening changes are not.
    #[test]
    fn narrowing_within_a_family_may_lose_data() {
        for d in [Dialect::Postgres, Dialect::Duckdb, Dialect::Mysql] {
            for (from, to) in [
                ("bigint", "integer"),
                ("integer", "smallint"),
                ("timestamp", "date"),
                ("timestamptz", "timestamp"),
                ("timestamp", "time"),
                ("double", "real"),
                ("decimal(10,2)", "decimal(10,4)"),
                ("decimal(10,2)", "integer"),
                ("text", "char(1)"),
                ("text", "varchar(10)"),
                ("varchar(20)", "char(10)"),
                ("integer", "utinyint"),
            ] {
                if d == Dialect::Duckdb && types::family(from) == types::TypeFamily::Text {
                    // DuckDB's VARCHAR has no length: these are no change there.
                    assert!(retype(d, from, to).expect("valid").steps.is_empty());
                    continue;
                }
                let plan = retype(d, from, to).expect("valid");
                assert!(
                    plan.steps.iter().any(|s| s.destructive),
                    "{d:?} {from} -> {to}: {plan:?}"
                );
            }
            for (from, to) in [
                ("integer", "bigint"),
                ("smallint", "integer"),
                ("date", "timestamp"),
                ("real", "double"),
                ("decimal(8,2)", "decimal(10,2)"),
                ("varchar(10)", "varchar(20)"),
                ("char(10)", "varchar(10)"),
            ] {
                let plan = retype(d, from, to).expect("valid");
                assert!(
                    !plan.steps.is_empty() || d == Dialect::Duckdb,
                    "{d:?} {from} -> {to}: {plan:?}"
                );
                assert!(!plan.has_destructive(), "{d:?} {from} -> {to}: {plan:?}");
            }
        }
        // Dropping the precision: unlimited on PostgreSQL, DECIMAL(10,0) on
        // MySQL and DECIMAL(18,3) on DuckDB.
        let p = |d, from| retype(d, from, "decimal").expect("valid");
        assert!(!p(Dialect::Postgres, "decimal(10,2)").has_destructive());
        assert!(p(Dialect::Mysql, "decimal(10,2)").has_destructive());
        assert!(!p(Dialect::Duckdb, "decimal(10,2)").has_destructive());
        assert!(p(Dialect::Duckdb, "decimal(20,2)").has_destructive());
        // A length dropped: unlimited, except MySQL's VARCHAR(255).
        assert!(
            !retype(Dialect::Postgres, "varchar(1000)", "varchar")
                .expect("valid")
                .has_destructive()
        );
        assert!(
            retype(Dialect::Mysql, "varchar(1000)", "varchar")
                .expect("valid")
                .has_destructive()
        );
        assert!(
            !retype(Dialect::Postgres, "varchar(20)", "text")
                .expect("valid")
                .has_destructive()
        );
    }

    /// Security scan C103: a type cannot carry clauses such as DuckDB's
    /// `USING`, which would fill the column from another one.
    #[test]
    fn types_cannot_carry_clauses() {
        for to in [
            "geometry using name",
            "geometry USING customer_id",
            "integer default 5",
            "integer primary key",
            "varchar collate nocase",
            "integer not null",
            "integer references users",
        ] {
            match retype(Dialect::Duckdb, "geometry", to) {
                Err(issues) => assert!(
                    issues.iter().any(|i| i.code == "invalid_type"),
                    "{to}: {issues:?}"
                ),
                Ok(plan) => panic!("{to}: planned {plan:?}"),
            }
        }
    }

    #[test]
    fn drops_are_marked_and_tables_are_only_dropped_when_asked() {
        let live = DataModel {
            dialect: Dialect::Postgres,
            ..shop()
        };
        let mut m = live.clone();
        let removed = m.entities[1].columns.remove(2);
        m.relationships.clear();
        m.entities.remove(0);
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        assert!(
            plan.steps
                .iter()
                .any(|s| s.destructive
                    && s.sql.contains(&format!("DROP COLUMN \"{}\"", removed.name))),
            "{plan:?}"
        );
        assert!(
            plan.manual
                .iter()
                .any(|x| x.contains("customers is not in the model")),
            "{plan:?}"
        );
        assert!(!plan.steps.iter().any(|s| s.sql.starts_with("DROP TABLE")));
        let plan = diff(
            &m,
            &live,
            DiffOptions {
                drop_missing_tables: true,
            },
        )
        .expect("valid");
        let drop = plan
            .steps
            .iter()
            .find(|s| s.sql.starts_with("DROP TABLE"))
            .expect("drop");
        assert!(
            drop.destructive && drop.sql.contains("customers"),
            "{plan:?}"
        );
    }

    #[test]
    fn foreign_keys_are_added_and_dropped_where_the_dialect_can() {
        let mut live = DataModel {
            dialect: Dialect::Postgres,
            ..shop()
        };
        live.relationships[0].name = "orders_customer_fk".into();
        let mut m = live.clone();
        m.relationships.clear();
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        assert_eq!(
            sqls(&plan),
            vec!["ALTER TABLE \"orders\" DROP CONSTRAINT \"orders_customer_fk\";"]
        );
        let plan = diff(&live, &m, DiffOptions::default()).expect("valid");
        assert!(
            sqls(&plan)[0].starts_with(
                "ALTER TABLE \"orders\" ADD CONSTRAINT \"orders_customer_fk\" FOREIGN KEY"
            ),
            "{plan:?}"
        );

        let lite = DataModel {
            dialect: Dialect::Sqlite,
            ..m.clone()
        };
        let lite_target = DataModel {
            dialect: Dialect::Sqlite,
            ..live.clone()
        };
        let plan = diff(&lite_target, &lite, DiffOptions::default()).expect("valid");
        assert!(
            plan.steps.is_empty() && plan.manual[0].contains("cannot add foreign keys"),
            "{plan:?}"
        );
    }

    #[test]
    fn not_null_columns_without_default_are_not_added() {
        let live = DataModel {
            dialect: Dialect::Postgres,
            ..shop()
        };
        let mut m = live.clone();
        m.entities[0].columns.push(Column {
            nullable: false,
            ..Column::new("c9", "code", "text")
        });
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        assert!(plan.steps.is_empty());
        assert!(
            plan.manual[0].contains("NOT NULL without a default"),
            "{plan:?}"
        );
    }

    #[test]
    fn invalid_models_are_refused() {
        let live = shop();
        let mut m = live.clone();
        m.entities[0].columns[0].data_type = "int; drop table x".into();
        assert!(diff(&m, &live, DiffOptions::default()).is_err());
    }

    #[test]
    fn script_marks_destructive_steps() {
        let plan = MigrationPlan {
            steps: vec![MigrationStep {
                sql: "DROP TABLE t;".into(),
                summary: "Drop table t".into(),
                destructive: true,
            }],
            manual: vec!["x".into()],
        };
        assert_eq!(
            plan.script(),
            "-- [may lose data] Drop table t\nDROP TABLE t;\n-- Not changed: x\n"
        );
    }

    #[test]
    fn duckdb_does_not_alter_referenced_tables() {
        let live = DataModel {
            dialect: Dialect::Duckdb,
            ..shop()
        };
        let mut m = live.clone();
        m.entities[0]
            .columns
            .push(Column::new("c9", "email", "text"));
        m.entities[1]
            .columns
            .push(Column::new("c8", "note", "text"));
        let plan = diff(&m, &live, DiffOptions::default()).expect("valid");
        assert_eq!(
            sqls(&plan),
            vec!["ALTER TABLE \"orders\" ADD COLUMN \"note\" VARCHAR;"],
            "orders is not referenced"
        );
        assert!(
            plan.manual[0].contains("Add column customers.email (DuckDB cannot alter customers"),
            "{plan:?}"
        );
    }
}
