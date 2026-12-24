//! Forward engineering: `CREATE TABLE` scripts per dialect.
//!
//! Tables are ordered so that parents come before children. A foreign key that
//! still points "forward" (a cycle) is added afterwards with `ALTER TABLE` on
//! PostgreSQL and MySQL; SQLite checks foreign keys only when rows change, so
//! it keeps them inline; DuckDB cannot add them later, so validation refuses
//! cycles there.

use std::collections::{BTreeMap, HashMap, HashSet};

use hds_file_engine::sql_text;

use crate::model::{Cardinality, DataModel, Dialect, Entity, Relationship};
use crate::types;
use crate::validate::{Issue, has_errors, validate};

pub fn quote(dialect: Dialect, ident: &str) -> String {
    match dialect {
        Dialect::Mysql => format!("`{}`", ident.replace('`', "``")),
        _ => sql_text::quote_ident(ident),
    }
}

pub(crate) fn table_name(dialect: Dialect, e: &Entity) -> String {
    match (&e.schema, dialect) {
        // SQLite "schemas" are attached database files; a model targets one file.
        (Some(s), d) if d != Dialect::Sqlite && !s.is_empty() => {
            format!("{}.{}", quote(d, s), quote(d, &e.name))
        }
        _ => quote(dialect, &e.name),
    }
}

pub(crate) fn fk_relationships(model: &DataModel) -> impl Iterator<Item = &Relationship> {
    model
        .relationships
        .iter()
        .filter(|r| r.cardinality != Cardinality::ManyToMany)
}

/// Creation order: parents before children where possible (Kahn's
/// algorithm, ties broken by model order). Tables in a cycle come last.
pub(crate) fn creation_order(model: &DataModel) -> Vec<&Entity> {
    let index: HashMap<&str, usize> = model
        .entities
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut indegree = vec![0usize; model.entities.len()];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); model.entities.len()];
    let mut seen = HashSet::new();
    for r in fk_relationships(model) {
        if let (Some(&p), Some(&c)) = (index.get(r.parent.as_str()), index.get(r.child.as_str()))
            && p != c
            && seen.insert((p, c))
        {
            indegree[c] += 1;
            children[p].push(c);
        }
    }
    let mut ready: std::collections::BTreeSet<usize> =
        (0..indegree.len()).filter(|&i| indegree[i] == 0).collect();
    let mut order = Vec::new();
    let mut done = vec![false; model.entities.len()];
    while let Some(&i) = ready.iter().next() {
        ready.remove(&i);
        done[i] = true;
        order.push(i);
        for &c in &children[i] {
            indegree[c] -= 1;
            if indegree[c] == 0 {
                ready.insert(c);
            }
        }
    }
    order.extend((0..done.len()).filter(|&i| !done[i]));
    order.into_iter().map(|i| &model.entities[i]).collect()
}

/// Names of the tables in one foreign-key cycle, if any (self-references are
/// not cycles: every dialect accepts them inline).
pub fn fk_cycle(model: &DataModel) -> Option<Vec<String>> {
    let order = creation_order(model);
    let position: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut stuck: Vec<String> = Vec::new();
    for r in fk_relationships(model) {
        if let (Some(&p), Some(&c)) = (
            position.get(r.parent.as_str()),
            position.get(r.child.as_str()),
        ) && p > c
        {
            for id in [&r.child, &r.parent] {
                if let Some(e) = model.entity(id)
                    && !stuck.contains(&e.name)
                {
                    stuck.push(e.name.clone());
                }
            }
        }
    }
    (!stuck.is_empty()).then_some(stuck)
}

pub(crate) fn fk_clause(model: &DataModel, r: &Relationship, dialect: Dialect) -> Option<String> {
    let parent = model.entity(&r.parent)?;
    let child = model.entity(&r.child)?;
    let mut child_cols = Vec::new();
    let mut parent_cols = Vec::new();
    for pair in &r.columns {
        child_cols.push(quote(dialect, &child.column(&pair.child)?.name));
        parent_cols.push(quote(dialect, &parent.column(&pair.parent)?.name));
    }
    let name = constraint_name(r, parent, child);
    let mut s = format!(
        "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
        quote(dialect, &name),
        child_cols.join(", "),
        table_name(dialect, parent),
        parent_cols.join(", ")
    );
    if let Some(action) = r.on_delete.sql() {
        s.push_str(" ON DELETE ");
        s.push_str(action);
    }
    Some(s)
}

fn constraint_name(r: &Relationship, parent: &Entity, child: &Entity) -> String {
    if r.name.trim().is_empty() {
        let mut n = format!("fk_{}_{}", child.name, parent.name);
        n.truncate(63);
        n
    } else {
        r.name.trim().to_string()
    }
}

pub(crate) fn column_line(c: &crate::model::Column, dialect: Dialect) -> String {
    let mut s = format!(
        "{} {}",
        quote(dialect, &c.name),
        types::render(&c.data_type, dialect)
    );
    if let Some(x) = &c.expression {
        // SQLite and DuckDB support VIRTUAL; STORED is the portable choice
        // for PostgreSQL and MySQL. DuckDB only supports VIRTUAL.
        let kind = if dialect == Dialect::Duckdb {
            "VIRTUAL"
        } else {
            "STORED"
        };
        s.push_str(&format!(" GENERATED ALWAYS AS ({x}) {kind}"));
    }
    if !c.nullable {
        s.push_str(" NOT NULL");
    }
    if let Some(d) = &c.default_value {
        s.push_str(&format!(" DEFAULT {d}"));
    }
    s
}

/// `CREATE TABLE` for one entity: columns, primary key, unique sets (one-to-one
/// foreign keys included) and the given foreign-key clauses.
pub(crate) fn create_table(model: &DataModel, e: &Entity, fks: Vec<String>) -> String {
    let d = model.dialect;
    let mut lines: Vec<String> = e.columns.iter().map(|c| column_line(c, d)).collect();
    let pk: Vec<String> = e.primary_key().iter().map(|c| quote(d, &c.name)).collect();
    if !pk.is_empty() {
        lines.push(format!("PRIMARY KEY ({})", pk.join(", ")));
    }
    let mut unique_sets: Vec<Vec<String>> = e
        .columns
        .iter()
        .filter(|c| c.unique && !(c.primary_key && pk.len() == 1))
        .map(|c| vec![c.id.clone()])
        .collect();
    // One-to-one: the child's foreign key must be unique.
    for r in fk_relationships(model)
        .filter(|r| r.cardinality == Cardinality::OneToOne && r.child == e.id)
    {
        let cols: Vec<String> = r.columns.iter().map(|p| p.child.clone()).collect();
        let is_pk = {
            let mut a = cols.clone();
            let mut b: Vec<String> = e.primary_key().iter().map(|c| c.id.clone()).collect();
            a.sort();
            b.sort();
            a == b
        };
        if !is_pk && !unique_sets.contains(&cols) {
            unique_sets.push(cols);
        }
    }
    for set in unique_sets {
        let names: Vec<String> = set
            .iter()
            .filter_map(|id| e.column(id))
            .map(|c| quote(d, &c.name))
            .collect();
        lines.push(format!("UNIQUE ({})", names.join(", ")));
    }
    lines.extend(fks);
    format!(
        "\nCREATE TABLE {} (\n    {}\n);\n",
        table_name(d, e),
        lines.join(",\n    ")
    )
}

/// DDL for the whole model. Refused (with the blocking issues) when the
/// model has validation errors.
pub fn generate(model: &DataModel) -> Result<String, Vec<Issue>> {
    let issues = validate(model);
    if has_errors(&issues) {
        return Err(issues
            .into_iter()
            .filter(|i| i.severity == crate::validate::Severity::Error)
            .collect());
    }
    let d = model.dialect;
    let order = creation_order(model);
    let position: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();

    // Foreign keys grouped by child table; forward references deferred.
    let mut inline: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut deferred: Vec<String> = Vec::new();
    for r in fk_relationships(model) {
        let (Some(&p), Some(&c)) = (
            position.get(r.parent.as_str()),
            position.get(r.child.as_str()),
        ) else {
            continue;
        };
        let Some(clause) = fk_clause(model, r, d) else {
            continue;
        };
        if p > c && matches!(d, Dialect::Postgres | Dialect::Mysql) {
            let child = model
                .entity(&r.child)
                .map(|e| table_name(d, e))
                .unwrap_or_default();
            deferred.push(format!("ALTER TABLE {child} ADD {clause};"));
        } else {
            inline.entry(c).or_default().push(clause);
        }
    }

    let mut out = format!(
        "-- {} ({})\n-- Generated by handuFORGE.\n",
        comment_text(&model.name),
        d.token()
    );
    for (i, e) in order.iter().enumerate() {
        out.push_str(&create_table(
            model,
            e,
            inline.remove(&i).unwrap_or_default(),
        ));
    }
    if !deferred.is_empty() {
        out.push('\n');
        for s in deferred {
            out.push_str(&s);
            out.push('\n');
        }
    }
    Ok(out)
}

/// Text for a `--` comment: line breaks and other control characters
/// become spaces, so a name (which can come from a shared project file)
/// can never end the comment and start a statement.
pub fn comment_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    use crate::tests_support::shop;

    #[test]
    fn sqlite_ddl_orders_parents_first() {
        let mut m = shop();
        m.entities.reverse();
        let ddl = generate(&m).expect("valid");
        let c = ddl.find("CREATE TABLE \"customers\"").expect("customers");
        let o = ddl.find("CREATE TABLE \"orders\"").expect("orders");
        assert!(c < o, "{ddl}");
        assert!(ddl.contains("CONSTRAINT \"fk_orders_customers\" FOREIGN KEY (\"customer_id\") REFERENCES \"customers\" (\"id\")"), "{ddl}");
        assert!(ddl.contains("\"total\" NUMERIC(10,2)"), "{ddl}");
    }

    #[test]
    fn mysql_uses_backticks_and_its_types() {
        let mut m = shop();
        m.dialect = Dialect::Mysql;
        m.entities[0].schema = Some("shop".into());
        let ddl = generate(&m).expect("valid");
        assert!(ddl.contains("CREATE TABLE `shop`.`customers`"), "{ddl}");
        assert!(ddl.contains("`id` INT NOT NULL"), "{ddl}");
        assert!(
            ddl.contains("REFERENCES `shop`.`customers` (`id`)"),
            "{ddl}"
        );
    }

    #[test]
    fn cycles_are_deferred_on_postgres_and_refused_on_duckdb() {
        let mut m = shop();
        m.dialect = Dialect::Postgres;
        let mut fav = Column::new("c9", "favourite_order", "integer");
        fav.unique = false;
        m.entities[0].columns.push(fav);
        m.relationships.push(Relationship {
            id: "r2".into(),
            name: "fk_fav".into(),
            parent: "e2".into(),
            child: "e1".into(),
            cardinality: Cardinality::OneToOne,
            columns: vec![ColumnPair {
                parent: "c3".into(),
                child: "c9".into(),
            }],
            on_delete: RefAction::SetNull,
        });
        let ddl = generate(&m).expect("valid");
        assert!(ddl.contains("ALTER TABLE"), "{ddl}");
        assert!(ddl.contains("ON DELETE SET NULL"), "{ddl}");
        assert!(
            ddl.contains("UNIQUE (\"favourite_order\")"),
            "one-to-one makes the key unique: {ddl}"
        );

        m.dialect = Dialect::Duckdb;
        let errors = generate(&m).expect_err("cycle");
        assert!(
            errors.iter().any(|e| e.code == "foreign_key_cycle"),
            "{errors:?}"
        );
    }

    #[test]
    fn calculated_columns_and_defaults() {
        let mut m = shop();
        m.entities[1].columns.push(Column {
            expression: Some("total * 1.2".into()),
            ..Column::new("c8", "gross", "decimal(10,2)")
        });
        m.entities[1].columns[2].default_value = Some("0".into());
        let ddl = generate(&m).expect("valid");
        assert!(
            ddl.contains("\"gross\" NUMERIC(10,2) GENERATED ALWAYS AS (total * 1.2) STORED"),
            "{ddl}"
        );
        assert!(ddl.contains("\"total\" NUMERIC(10,2) DEFAULT 0"), "{ddl}");
    }

    #[test]
    fn invalid_models_are_refused() {
        let mut m = shop();
        m.relationships[0].cardinality = Cardinality::ManyToMany;
        assert!(generate(&m).is_err());
    }

    /// Security scan F9: SQLite reads `[` up to the next `]` as a name, so
    /// a default of `[x` used to swallow the next column's quotes and let a
    /// column name end the statement and start another.
    #[test]
    fn sqlite_bracket_default_cannot_open_a_name() {
        let mut m = shop();
        m.entities[1].columns[2].default_value = Some("[x".into());
        m.entities[1]
            .columns
            .push(Column::new("c9", "]);DROP TABLE users;--", "integer"));
        match generate(&m) {
            Err(issues) => assert!(
                issues.iter().any(|i| i.code == "invalid_default"),
                "{issues:?}"
            ),
            Ok(ddl) => {
                let db = rusqlite::Connection::open_in_memory().expect("db");
                db.execute_batch("CREATE TABLE users (id INTEGER)")
                    .expect("users");
                let ran = db.execute_batch(&ddl);
                let left: i64 = db
                    .query_row(
                        "SELECT count(*) FROM sqlite_master WHERE name = 'users'",
                        [],
                        |r| r.get(0),
                    )
                    .expect("count");
                panic!("DDL generated ({ran:?}; users tables left: {left}):\n{ddl}");
            }
        }
    }

    #[test]
    fn identifiers_are_quoted() {
        let mut m = shop();
        m.entities[0].name = "we\"ird".into();
        let ddl = generate(&m).expect("valid");
        assert!(ddl.contains("CREATE TABLE \"we\"\"ird\""), "{ddl}");
    }
}
