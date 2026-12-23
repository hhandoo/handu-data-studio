//! Model validation. Errors block DDL generation; warnings are advice.

use std::collections::HashSet;

use hds_file_engine::sql_text;
use serde::{Deserialize, Serialize};

use crate::model::{Cardinality, DataModel, Dialect, ModelKind, RefAction};
use crate::types;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    /// Stable machine-readable code, e.g. `duplicate_column`.
    pub code: String,
    pub message: String,
    pub entity: Option<String>,
    pub column: Option<String>,
    pub relationship: Option<String>,
}

impl Issue {
    fn new(severity: Severity, code: &str, message: String) -> Self {
        Self {
            severity,
            code: code.into(),
            message,
            entity: None,
            column: None,
            relationship: None,
        }
    }
    fn entity(mut self, id: &str) -> Self {
        self.entity = Some(id.into());
        self
    }
    fn column(mut self, id: &str) -> Self {
        self.column = Some(id.into());
        self
    }
    fn relationship(mut self, id: &str) -> Self {
        self.relationship = Some(id.into());
        self
    }
}

pub fn has_errors(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.severity == Severity::Error)
}

/// Names that are safe and portable: 1–63 characters, no control characters.
/// Anything else is quoted in DDL, so this is only about usability.
fn name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("is empty")
    } else if name != name.trim() {
        Some("has leading or trailing spaces")
    } else if name.chars().count() > 63 {
        Some("is longer than 63 characters")
    } else if name.chars().any(char::is_control) {
        Some("contains control characters")
    } else {
        None
    }
}

/// SQL fragments (defaults, generated-column expressions) are inserted into
/// DDL as written. They must be a single expression, so statement
/// separators, comments and a comma outside brackets (which would start
/// another clause of an `ALTER TABLE`) are refused. So is anything whose end
/// the engines read differently: backslashes (MySQL escapes), `#` (MySQL
/// comments), `$` (dollar quoting) and `E'…'` strings, unbalanced `[…]`, and
/// any quote or name that one of the engines would leave open (SQLite reads
/// `[x` as the start of a name, PostgreSQL reads a quote inside `` `…` `` as
/// a string): the fragment must end, for every engine, outside any quote,
/// or a model's default could swallow the DDL that follows it (security
/// scan F9).
pub fn fragment_problem(sql: &str) -> Option<&'static str> {
    if sql.trim().is_empty() {
        return Some("is empty");
    } else if sql.contains(';') {
        return Some("contains ';'");
    } else if sql.contains("--") || sql.contains("/*") || sql.contains('#') {
        return Some("contains a comment");
    } else if sql.contains('\\') {
        return Some("contains a backslash");
    } else if sql.contains('$') {
        return Some("contains '$'");
    }
    for dialect in [
        sql_text::Dialect::DuckDb,
        sql_text::Dialect::Postgres,
        sql_text::Dialect::MySql,
        sql_text::Dialect::Sqlite,
    ] {
        if sql_text::tokenize(sql, dialect).iter().any(|t| !t.closed) {
            return Some("has a quote or name that is not closed for every database");
        }
    }
    let mut depth = 0i32;
    let mut brackets = 0i32;
    let mut quote: Option<char> = None;
    let mut prev: Option<char> = None;
    let mut before_prev: Option<char> = None;
    for c in sql.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'')
                if matches!(prev, Some('e' | 'E'))
                    && !before_prev.is_some_and(|b| b.is_alphabetic() || b == '_') =>
            {
                return Some("uses an E'…' string; use '…'");
            }
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth < 0 {
                    return Some("has unbalanced parentheses");
                }
            }
            (None, '[') => brackets += 1,
            (None, ']') => {
                brackets -= 1;
                if brackets < 0 {
                    return Some("has unbalanced square brackets");
                }
            }
            (None, ',') if depth == 0 => return Some("contains ',' outside brackets"),
            _ => {}
        }
        before_prev = prev;
        prev = Some(c);
    }
    if quote.is_some() {
        Some("has an unterminated quote")
    } else if depth != 0 {
        Some("has unbalanced parentheses")
    } else if brackets != 0 {
        Some("has unbalanced square brackets")
    } else {
        None
    }
}

pub fn validate(model: &DataModel) -> Vec<Issue> {
    use Severity::*;
    let mut out = Vec::new();
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    // The model's name heads generated DDL as a comment.
    if model.name.chars().any(char::is_control) {
        out.push(Issue::new(
            Error,
            "invalid_name",
            "The model name contains control characters (such as a line break)".into(),
        ));
    }
    for e in &model.entities {
        if !ids.insert(e.id.as_str()) {
            out.push(
                Issue::new(
                    Error,
                    "duplicate_id",
                    format!("Id {} is used more than once", e.id),
                )
                .entity(&e.id),
            );
        }
        if let Some(p) = name_problem(&e.name) {
            out.push(Issue::new(Error, "invalid_name", format!("Table name {p}")).entity(&e.id));
        }
        let key = (
            e.schema.clone().unwrap_or_default().to_lowercase(),
            e.name.to_lowercase(),
        );
        if !names.insert(key) {
            out.push(
                Issue::new(
                    Error,
                    "duplicate_table",
                    format!("Two tables are named {}", e.name),
                )
                .entity(&e.id),
            );
        }
        if e.columns.is_empty() {
            out.push(
                Issue::new(Error, "no_columns", format!("{} has no columns", e.name)).entity(&e.id),
            );
        }
        if model.kind == ModelKind::Physical && !e.columns.is_empty() && e.primary_key().is_empty()
        {
            out.push(
                Issue::new(
                    Warning,
                    "no_primary_key",
                    format!("{} has no primary key", e.name),
                )
                .entity(&e.id),
            );
        }
        let mut cols = HashSet::new();
        for c in &e.columns {
            if !ids.insert(c.id.as_str()) {
                out.push(
                    Issue::new(
                        Error,
                        "duplicate_id",
                        format!("Id {} is used more than once", c.id),
                    )
                    .column(&c.id),
                );
            }
            let at = |code: &str, sev, msg: String| {
                Issue::new(sev, code, msg).entity(&e.id).column(&c.id)
            };
            if let Some(p) = name_problem(&c.name) {
                out.push(at(
                    "invalid_name",
                    Error,
                    format!("A column name in {} {p}", e.name),
                ));
            }
            if !cols.insert(c.name.to_lowercase()) {
                out.push(at(
                    "duplicate_column",
                    Error,
                    format!("{} has two columns named {}", e.name, c.name),
                ));
            }
            if !types::is_valid_type(&c.data_type) {
                out.push(at(
                    "invalid_type",
                    Error,
                    format!(
                        "{}.{}: \"{}\" is not a valid type",
                        e.name, c.name, c.data_type
                    ),
                ));
            }
            if c.primary_key && c.nullable {
                out.push(at(
                    "nullable_key",
                    Warning,
                    format!(
                        "{}.{} is in the primary key but allows NULL",
                        e.name, c.name
                    ),
                ));
            }
            if let Some(d) = &c.default_value
                && let Some(p) = fragment_problem(d)
            {
                out.push(at(
                    "invalid_default",
                    Error,
                    format!("Default of {}.{} {p}", e.name, c.name),
                ));
            }
            if let Some(x) = &c.expression {
                if let Some(p) = fragment_problem(x) {
                    out.push(at(
                        "invalid_expression",
                        Error,
                        format!("Expression of {}.{} {p}", e.name, c.name),
                    ));
                }
                if c.primary_key {
                    out.push(at(
                        "calculated_key",
                        Error,
                        format!(
                            "{}.{} is calculated and cannot be in the primary key",
                            e.name, c.name
                        ),
                    ));
                }
                if c.default_value.is_some() {
                    out.push(at(
                        "calculated_default",
                        Error,
                        format!(
                            "{}.{} is calculated and cannot have a default",
                            e.name, c.name
                        ),
                    ));
                }
            }
        }
    }

    for r in &model.relationships {
        let at = |code: &str, sev, msg: String| Issue::new(sev, code, msg).relationship(&r.id);
        if !ids.insert(r.id.as_str()) {
            out.push(at(
                "duplicate_id",
                Error,
                format!("Id {} is used more than once", r.id),
            ));
        }
        let (Some(parent), Some(child)) = (model.entity(&r.parent), model.entity(&r.child)) else {
            out.push(at(
                "dangling_relationship",
                Error,
                "A relationship refers to a table that no longer exists".into(),
            ));
            continue;
        };
        let label = format!("{} → {}", parent.name, child.name);
        if r.cardinality == Cardinality::ManyToMany {
            if model.kind == ModelKind::Physical {
                out.push(at(
                    "unresolved_many_to_many",
                    Error,
                    format!(
                        "{label} is many-to-many; resolve it into a bridge table to generate DDL"
                    ),
                ));
            }
            continue;
        }
        if r.columns.is_empty() {
            out.push(at(
                "no_join_columns",
                Error,
                format!("{label} has no join columns"),
            ));
            continue;
        }
        let mut parent_cols = Vec::new();
        for pair in &r.columns {
            match (parent.column(&pair.parent), child.column(&pair.child)) {
                (Some(p), Some(c)) => {
                    parent_cols.push(p);
                    if c.expression.is_some() {
                        out.push(at(
                            "calculated_foreign_key",
                            Error,
                            format!("{label}: {}.{} is calculated", child.name, c.name),
                        ));
                    }
                    if !types::compatible(&c.data_type, &p.data_type) {
                        out.push(at(
                            "type_mismatch",
                            Warning,
                            format!(
                                "{label}: {}.{} ({}) and {}.{} ({}) have different types",
                                child.name, c.name, c.data_type, parent.name, p.name, p.data_type
                            ),
                        ));
                    }
                }
                _ => out.push(at(
                    "dangling_relationship",
                    Error,
                    format!("{label} refers to a column that no longer exists"),
                )),
            }
        }
        if parent_cols.len() == r.columns.len() {
            let pk: HashSet<&str> = parent.primary_key().iter().map(|c| c.id.as_str()).collect();
            let used: HashSet<&str> = parent_cols.iter().map(|c| c.id.as_str()).collect();
            let single_unique = parent_cols.len() == 1 && parent_cols[0].unique;
            if used != pk && !single_unique {
                out.push(at(
                    "parent_not_key",
                    Error,
                    format!("{label}: the referenced columns of {} must be its primary key or a unique column", parent.name),
                ));
            }
        }
    }

    if model.kind == ModelKind::Physical && model.dialect == Dialect::Duckdb {
        // DuckDB foreign keys only support NO ACTION / RESTRICT.
        for r in &model.relationships {
            if matches!(r.on_delete, RefAction::Cascade | RefAction::SetNull) {
                let mut issue = Issue::new(
                    Error,
                    "duckdb_on_delete",
                    format!(
                        "DuckDB foreign keys cannot use ON DELETE {} ({}); choose No action or Restrict",
                        r.on_delete.sql().unwrap_or_default(),
                        if r.name.is_empty() {
                            r.id.as_str()
                        } else {
                            r.name.as_str()
                        }
                    ),
                );
                issue.relationship = Some(r.id.clone());
                out.push(issue);
            }
        }
        // DuckDB cannot add foreign keys after CREATE TABLE, so cycles cannot be created.
        if let Some(cycle) = crate::ddl::fk_cycle(model) {
            out.push(Issue::new(
                Error,
                "foreign_key_cycle",
                format!(
                    "DuckDB cannot create circular foreign keys ({})",
                    cycle.join(" → ")
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::tests_support::shop;

    fn codes(m: &DataModel) -> Vec<String> {
        validate(m).into_iter().map(|i| i.code).collect()
    }

    #[test]
    fn a_sound_model_has_no_issues() {
        assert!(validate(&shop()).is_empty(), "{:?}", validate(&shop()));
    }

    #[test]
    fn detects_structural_errors() {
        let mut m = shop();
        m.entities[1].columns[2].name = "Customer_ID".into();
        m.entities[1].columns[1].data_type = "int; drop table x".into();
        assert!(codes(&m).contains(&"duplicate_column".into()));
        assert!(codes(&m).contains(&"invalid_type".into()));

        let mut m = shop();
        m.relationships[0].columns[0].parent = "c2".into();
        assert!(codes(&m).contains(&"parent_not_key".into()));

        let mut m = shop();
        m.entities.remove(0);
        assert!(codes(&m).contains(&"dangling_relationship".into()));

        let mut m = shop();
        m.relationships[0].cardinality = Cardinality::ManyToMany;
        assert!(codes(&m).contains(&"unresolved_many_to_many".into()));
        m.kind = ModelKind::Logical;
        assert!(!codes(&m).contains(&"unresolved_many_to_many".into()));
    }

    #[test]
    fn warns_without_blocking() {
        let mut m = shop();
        m.entities[1].columns[1].data_type = "text".into();
        m.entities[0].columns[0].nullable = true;
        let issues = validate(&m);
        assert!(!has_errors(&issues));
        let codes: Vec<_> = issues.iter().map(|i| i.code.as_str()).collect();
        assert_eq!(codes, ["nullable_key", "type_mismatch"]);
    }

    #[test]
    fn refuses_sql_fragments_that_could_carry_statements() {
        assert!(fragment_problem("price * quantity").is_none());
        assert!(
            fragment_problem("'a;b'").is_some(),
            "semicolons are refused even in literals"
        );
        assert!(fragment_problem("1); DROP TABLE t; --").is_some());
        assert!(fragment_problem("(a + b").is_some());
        assert!(fragment_problem("'open").is_some());
        assert!(fragment_problem("x /* c */").is_some());
        // Security audit: another ALTER TABLE clause after a default, and
        // text whose end MySQL and PostgreSQL read differently.
        for bad in [
            "0, DROP COLUMN \"salary\"",
            "'a\\', DROP COLUMN salary, ADD x INT DEFAULT '",
            "1 # comment",
            "E'\\''",
            "$$x$$",
            // Security scan F9: names SQLite (and MySQL) quote that other
            // engines read as code, left open or holding another quote.
            "[x",
            "x]",
            "[a'b]",
            "`x",
            "`'`",
            "\"a\" || [b",
        ] {
            assert!(fragment_problem(bad).is_some(), "accepted {bad:?}");
        }
        for good in [
            "coalesce(a, b)",
            "'it''s, fine'",
            "now()",
            "lower(name)",
            "date '2024-01-01'",
            "'[x'",
            "'a]'",
            "[1]",
            "\"x\"",
        ] {
            assert!(fragment_problem(good).is_none(), "refused {good:?}");
        }
        let mut named = shop();
        named.name = "Shop\nDROP TABLE orders;".into();
        assert!(codes(&named).contains(&"invalid_name".into()));
        assert!(!crate::ddl::comment_text("a\nDROP TABLE t;\r").contains('\n'));
        let mut m = shop();
        m.entities[1].columns[2].expression = Some("1); drop table orders".into());
        assert!(codes(&m).contains(&"invalid_expression".into()));
    }

    #[test]
    fn duckdb_refuses_cascading_foreign_keys() {
        let mut m = crate::tests_support::shop();
        m.dialect = Dialect::Duckdb;
        assert!(!validate(&m).iter().any(|i| i.code == "duckdb_on_delete"));
        m.relationships[0].on_delete = RefAction::Cascade;
        let issue = validate(&m)
            .into_iter()
            .find(|i| i.code == "duckdb_on_delete")
            .expect("refused");
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.relationship.as_deref(), Some("r1"));
        m.dialect = Dialect::Postgres;
        assert!(!validate(&m).iter().any(|i| i.code == "duckdb_on_delete"));
    }
}
