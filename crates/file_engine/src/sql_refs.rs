//! What SQL text reads and writes, for lineage.
//!
//! Each statement of a script is parsed on its own with the dialect of the
//! database that runs it, so one statement the parser does not understand
//! does not hide what the others do. Nothing is executed and no database is
//! asked: the result is what the text says, which is why lineage built from
//! it is labelled *inferred*.
//!
//! - **Reads:** every table or view named in a `FROM`, `JOIN`, `USING`,
//!   `MERGE … USING` or subquery, without the names of the statement's own
//!   CTEs. A table that is only written (`INSERT INTO t`, `UPDATE t`) is not
//!   a read.
//! - **Writes:** the target of `INSERT`, `CREATE TABLE`, `CREATE VIEW`,
//!   `UPDATE`, `DELETE` and `MERGE`.
//! - **Files:** DuckDB file readers (`read_csv('…')`, `read_parquet([…])`,
//!   `FROM 'orders.csv'`) and `COPY … FROM/TO 'file'`.
//! - **Columns:** for a single `SELECT` (a query, the body of `CREATE TABLE
//!   … AS`, `CREATE VIEW`, `COPY (…) TO` and `INSERT … (cols) SELECT`), which
//!   source columns each named output column comes from. Only references
//!   whose table is certain are kept: an unqualified column with more than
//!   one table in `FROM`, a column of a subquery or CTE, an unnamed
//!   expression or a set operation (`UNION`) leaves the statement's column
//!   lineage marked incomplete rather than guessed.

use std::collections::{BTreeSet, HashMap};
use std::ops::ControlFlow;

use sqlparser::ast::{
    CopySource, CopyTarget, Expr, FromTable, FunctionArg, FunctionArgExpr, Ident, ObjectName,
    ObjectNamePart, Query, Select, SelectItem, SetExpr, Statement, TableFactor, TableObject, Value,
    Visit, Visitor,
};
use sqlparser::dialect::{
    Dialect, DuckDbDialect, GenericDialect, MySqlDialect, PostgreSqlDialect, SQLiteDialect,
};
use sqlparser::parser::Parser;

use crate::sql_text::split_statements;

/// The SQL dialect a script is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDialect {
    Postgres,
    Mysql,
    Sqlite,
    Duckdb,
    Generic,
}

impl SqlDialect {
    fn parser(self) -> Box<dyn Dialect> {
        match self {
            SqlDialect::Postgres => Box::new(PostgreSqlDialect {}),
            SqlDialect::Mysql => Box::new(MySqlDialect {}),
            SqlDialect::Sqlite => Box::new(SQLiteDialect {}),
            SqlDialect::Duckdb => Box::new(DuckDbDialect {}),
            SqlDialect::Generic => Box::new(GenericDialect {}),
        }
    }
}

/// A table or view as the text names it: one to three parts (database,
/// schema, name), without quotes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Relation {
    pub parts: Vec<String>,
}

impl Relation {
    /// The last part: the table's own name.
    pub fn name(&self) -> &str {
        self.parts.last().map(String::as_str).unwrap_or("")
    }

    /// The part before the name, if the text gave one.
    pub fn schema(&self) -> Option<&str> {
        (self.parts.len() >= 2).then(|| self.parts[self.parts.len() - 2].as_str())
    }

    /// The first of three parts, if the text gave three.
    pub fn database(&self) -> Option<&str> {
        (self.parts.len() >= 3).then(|| self.parts[0].as_str())
    }

    fn from_object(name: &ObjectName) -> Option<Self> {
        let mut parts = Vec::new();
        for p in &name.0 {
            match p {
                ObjectNamePart::Identifier(i) => parts.push(i.value.clone()),
                ObjectNamePart::Function(_) => return None,
            }
        }
        (!parts.is_empty() && parts.len() <= 3).then_some(Self { parts })
    }

    fn display(&self) -> String {
        self.parts.join(".")
    }
}

/// A source column of an output column.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ColumnSource {
    pub relation: Relation,
    /// The column, or `*` for "every column, by the same name".
    pub column: String,
}

/// Where one output column comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnFlow {
    /// The output column's name, or `*` with a `*` source.
    pub output: String,
    pub sources: Vec<ColumnSource>,
    /// The value is copied as it is (a plain column reference), not
    /// computed from its sources.
    pub direct: bool,
}

/// What one statement reads and writes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatementRefs {
    /// `select`, `insert`, `create table`, `create view`, `update`,
    /// `delete`, `merge`, `copy` or `other`.
    pub kind: String,
    pub reads: Vec<Relation>,
    pub writes: Vec<Relation>,
    /// Files read (DuckDB readers, `COPY … FROM`).
    pub files_read: Vec<String>,
    /// Files written (`COPY … TO`).
    pub files_written: Vec<String>,
    /// Column lineage of the statement's result, where it is certain.
    pub columns: Vec<ColumnFlow>,
    /// Every output column's sources are listed in `columns`.
    pub columns_complete: bool,
    /// The parser's message when the statement could not be read.
    pub error: Option<String>,
}

/// What a script reads and writes, statement by statement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SqlRefs {
    pub statements: Vec<StatementRefs>,
}

impl SqlRefs {
    /// Every statement was understood.
    pub fn complete(&self) -> bool {
        self.statements.iter().all(|s| s.error.is_none())
    }

    /// Relations read by any statement and not written by an earlier one
    /// (a table the script itself creates and then reads is internal to
    /// it), in order of first appearance.
    pub fn reads(&self) -> Vec<Relation> {
        let mut written = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for s in &self.statements {
            for r in &s.reads {
                let k = lower(r);
                if !written.contains(&k) && seen.insert(k) {
                    out.push(r.clone());
                }
            }
            for w in &s.writes {
                written.insert(lower(w));
            }
        }
        out
    }

    /// Relations written by any statement, in order of first appearance.
    pub fn writes(&self) -> Vec<Relation> {
        let mut seen = BTreeSet::new();
        self.statements
            .iter()
            .flat_map(|s| s.writes.iter())
            .filter(|r| seen.insert(lower(r)))
            .cloned()
            .collect()
    }

    pub fn files_read(&self) -> Vec<String> {
        dedup(self.statements.iter().flat_map(|s| s.files_read.iter()))
    }

    pub fn files_written(&self) -> Vec<String> {
        dedup(self.statements.iter().flat_map(|s| s.files_written.iter()))
    }

    /// The parser's messages, with the statement's number (from 1).
    pub fn errors(&self) -> Vec<String> {
        self.statements
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.error
                    .as_ref()
                    .map(|e| format!("statement {}: {e}", i + 1))
            })
            .collect()
    }
}

fn lower(r: &Relation) -> Vec<String> {
    r.parts.iter().map(|p| p.to_lowercase()).collect()
}

fn dedup<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    items.filter(|f| seen.insert(*f)).cloned().collect()
}

/// The longest script that is read. Longer text is not parsed: its
/// lineage is reported as incomplete.
pub const MAX_SQL_LEN: usize = 1_000_000;

/// What `sql` reads and writes. Statements the parser does not understand
/// are kept, with their error, so the caller can say that lineage is
/// incomplete.
pub fn read_refs(sql: &str, dialect: SqlDialect) -> SqlRefs {
    if sql.len() > MAX_SQL_LEN {
        return SqlRefs {
            statements: vec![StatementRefs {
                kind: "other".into(),
                error: Some(format!(
                    "the script is longer than {MAX_SQL_LEN} bytes and was not read"
                )),
                ..StatementRefs::default()
            }],
        };
    }
    let d = dialect.parser();
    let mut out = Vec::new();
    for text in split_statements(sql) {
        match Parser::parse_sql(d.as_ref(), &text) {
            Ok(stmts) => {
                for s in &stmts {
                    out.push(statement_refs(s));
                }
            }
            Err(e) => out.push(StatementRefs {
                kind: "other".into(),
                error: Some(e.to_string()),
                ..StatementRefs::default()
            }),
        }
    }
    SqlRefs { statements: out }
}

/// Checks that `sql` is one query that only reads, before SQL a project
/// supplies (a data-quality rule) is run: exactly one statement, a query
/// (`SELECT`, `WITH … SELECT`, `VALUES`, set operations), with no statement
/// inside it that changes data (`WITH d AS (DELETE … RETURNING *)`) and no
/// `SELECT … INTO`, which creates a table. The functions a query calls are
/// not examined, which is why such SQL also needs approval (ADR-0031).
pub fn check_read_query(sql: &str, dialect: SqlDialect) -> Result<(), String> {
    if sql.len() > MAX_SQL_LEN {
        return Err(format!("the SQL is longer than {MAX_SQL_LEN} bytes"));
    }
    let d = dialect.parser();
    let stmts = Parser::parse_sql(d.as_ref(), sql)
        .map_err(|e| format!("the SQL could not be read: {e}"))?;
    let statement = match stmts.as_slice() {
        [s @ Statement::Query(_)] => s,
        [] => return Err("write one query".into()),
        [_] => return Err("only a query that reads (SELECT or WITH … SELECT) can be run".into()),
        _ => {
            return Err(format!(
                "write exactly one query; this has {} statements",
                stmts.len()
            ));
        }
    };
    struct Guard {
        statements: usize,
        into: bool,
    }
    fn has_into(e: &SetExpr) -> bool {
        match e {
            SetExpr::Select(s) => s.into.is_some(),
            SetExpr::SetOperation { left, right, .. } => has_into(left) || has_into(right),
            _ => false,
        }
    }
    impl Visitor for Guard {
        type Break = ();
        fn pre_visit_statement(&mut self, _: &Statement) -> ControlFlow<()> {
            self.statements += 1;
            ControlFlow::Continue(())
        }
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            self.into |= has_into(&q.body);
            ControlFlow::Continue(())
        }
    }
    let mut g = Guard {
        statements: 0,
        into: false,
    };
    let _ = statement.visit(&mut g);
    if g.statements > 1 {
        return Err("the query contains a statement that changes data".into());
    }
    if g.into {
        return Err("SELECT … INTO creates a table; only a query that reads can be run".into());
    }
    Ok(())
}

/// The file readers of DuckDB whose first argument is a path or a list of
/// paths.
const FILE_READERS: &[&str] = &[
    "read_csv",
    "read_csv_auto",
    "read_parquet",
    "parquet_scan",
    "read_json",
    "read_json_auto",
    "read_ndjson",
    "read_ndjson_auto",
    "read_json_objects",
    "read_text",
    "read_blob",
    "read_xlsx",
];

/// Collects relations, files and CTE names anywhere in a statement.
#[derive(Default)]
struct Collector {
    relations: Vec<Relation>,
    files: Vec<String>,
    ctes: BTreeSet<String>,
}

impl Visitor for Collector {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            for c in &with.cte_tables {
                self.ctes.insert(c.alias.name.value.to_lowercase());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::Table { name, args, .. } = tf {
            match args {
                Some(a) => {
                    if let Some(r) = Relation::from_object(name) {
                        let f = r.name().to_lowercase();
                        if FILE_READERS.contains(&f.as_str())
                            && let Some(first) = a.args.first()
                        {
                            self.files.extend(arg_paths(first));
                        }
                    }
                }
                None => {
                    if let [ObjectNamePart::Identifier(i)] = name.0.as_slice()
                        && i.quote_style == Some('\'')
                    {
                        // DuckDB: `FROM 'orders.csv'`.
                        self.files.push(i.value.clone());
                    } else if let Some(r) = Relation::from_object(name) {
                        self.relations.push(r);
                    }
                }
            }
        }
        ControlFlow::Continue(())
    }
}

fn arg_paths(arg: &FunctionArg) -> Vec<String> {
    let e = match arg {
        FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => e,
        FunctionArg::Named {
            arg: FunctionArgExpr::Expr(e),
            ..
        } => e,
        _ => return Vec::new(),
    };
    match e {
        Expr::Value(v) => string_value(&v.value).into_iter().collect(),
        Expr::Array(a) => a
            .elem
            .iter()
            .filter_map(|x| match x {
                Expr::Value(v) => string_value(&v.value),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn string_value(v: &Value) -> Option<String> {
    match v {
        Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => Some(s.clone()),
        _ => None,
    }
}

fn statement_refs(stmt: &Statement) -> StatementRefs {
    let mut c = Collector::default();
    let _ = stmt.visit(&mut c);
    let (kind, targets, written_files) = targets(stmt);
    let target_keys: BTreeSet<Vec<String>> = targets.iter().map(lower).collect();
    let mut seen = BTreeSet::new();
    let reads: Vec<Relation> = c
        .relations
        .into_iter()
        .filter(|r| !(r.parts.len() == 1 && c.ctes.contains(&r.parts[0].to_lowercase())))
        .filter(|r| !target_keys.contains(&lower(r)))
        .filter(|r| seen.insert(lower(r)))
        .collect();
    let mut files_read = c.files;
    if let Statement::Copy {
        to: false,
        target: CopyTarget::File { filename },
        ..
    } = stmt
    {
        files_read.push(filename.clone());
    }
    let (columns, columns_complete) = match result_query(stmt) {
        Some((q, names)) => column_flows(q, &names, &c.ctes),
        None => (Vec::new(), true),
    };
    StatementRefs {
        kind: kind.into(),
        reads,
        writes: targets,
        files_read: dedup(files_read.iter()),
        files_written: written_files,
        columns,
        columns_complete,
        error: None,
    }
}

/// The statement's kind, the tables it writes and the files it writes.
fn targets(stmt: &Statement) -> (&'static str, Vec<Relation>, Vec<String>) {
    let one = |n: &ObjectName| Relation::from_object(n).into_iter().collect::<Vec<_>>();
    match stmt {
        Statement::Query(q) => match q.body.as_ref() {
            SetExpr::Insert(s) | SetExpr::Update(s) | SetExpr::Delete(s) | SetExpr::Merge(s) => {
                targets(s)
            }
            _ => ("select", Vec::new(), Vec::new()),
        },
        Statement::Insert(i) => match &i.table {
            TableObject::TableName(n) => ("insert", one(n), Vec::new()),
            _ => ("insert", Vec::new(), Vec::new()),
        },
        Statement::CreateTable(t) => ("create table", one(&t.name), Vec::new()),
        Statement::CreateView(v) => ("create view", one(&v.name), Vec::new()),
        Statement::Update(u) => ("update", factor_name(&u.table.relation), Vec::new()),
        Statement::Delete(d) => {
            let mut out: Vec<Relation> =
                d.tables.iter().filter_map(Relation::from_object).collect();
            if out.is_empty() {
                let from = match &d.from {
                    FromTable::WithFromKeyword(t) | FromTable::WithoutKeyword(t) => t,
                };
                out = from.iter().flat_map(|t| factor_name(&t.relation)).collect();
            }
            ("delete", out, Vec::new())
        }
        Statement::Merge(m) => ("merge", factor_name(&m.table), Vec::new()),
        Statement::Copy {
            source, to, target, ..
        } => {
            let file = match target {
                CopyTarget::File { filename } => Some(filename.clone()),
                _ => None,
            };
            match (to, source) {
                (true, _) => ("copy", Vec::new(), file.into_iter().collect()),
                (false, CopySource::Table { table_name, .. }) => {
                    ("copy", one(table_name), Vec::new())
                }
                (false, CopySource::Query(_)) => ("copy", Vec::new(), Vec::new()),
            }
        }
        _ => ("other", Vec::new(), Vec::new()),
    }
}

fn factor_name(tf: &TableFactor) -> Vec<Relation> {
    match tf {
        TableFactor::Table {
            name, args: None, ..
        } => Relation::from_object(name).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The query whose rows are the statement's result, with the names the
/// result gives its columns (empty: the query's own names).
fn result_query(stmt: &Statement) -> Option<(&Query, Vec<String>)> {
    match stmt {
        Statement::Query(q) => match q.body.as_ref() {
            SetExpr::Insert(s) => result_query(s),
            SetExpr::Update(_) | SetExpr::Delete(_) | SetExpr::Merge(_) => None,
            _ => Some((q, Vec::new())),
        },
        Statement::CreateTable(t) => t.query.as_deref().map(|q| (q, Vec::new())),
        Statement::CreateView(v) => Some((
            v.query.as_ref(),
            v.columns.iter().map(|c| c.name.value.clone()).collect(),
        )),
        Statement::Insert(i) => {
            // Without a column list the target's columns are matched by
            // position, which the text does not tell.
            let q = i.source.as_deref()?;
            if i.columns.is_empty() {
                return None;
            }
            let names = i
                .columns
                .iter()
                .map(|c| {
                    c.0.last()
                        .and_then(|p| match p {
                            ObjectNamePart::Identifier(id) => Some(id.value.clone()),
                            ObjectNamePart::Function(_) => None,
                        })
                        .unwrap_or_default()
                })
                .collect();
            Some((q, names))
        }
        Statement::Copy {
            source: CopySource::Query(q),
            to: true,
            ..
        } => Some((q.as_ref(), Vec::new())),
        _ => None,
    }
}

/// Where the tables of a `FROM` clause come from: an alias (or a table's
/// own name) to the relation, or `None` for a subquery, function or CTE.
fn from_scope(select: &Select, ctes: &BTreeSet<String>) -> HashMap<String, Option<Relation>> {
    let mut scope = HashMap::new();
    let mut add = |tf: &TableFactor| match tf {
        TableFactor::Table {
            name, alias, args, ..
        } => {
            let rel = Relation::from_object(name);
            let is_cte = rel
                .as_ref()
                .is_some_and(|r| r.parts.len() == 1 && ctes.contains(&r.parts[0].to_lowercase()));
            let known = if args.is_some() || is_cte {
                None
            } else {
                rel.clone()
            };
            let key = match alias {
                Some(a) => a.name.value.to_lowercase(),
                None => rel
                    .as_ref()
                    .map(|r| r.name().to_lowercase())
                    .unwrap_or_default(),
            };
            scope.insert(key, known);
        }
        TableFactor::Derived { alias, .. }
        | TableFactor::TableFunction { alias, .. }
        | TableFactor::Function { alias, .. }
        | TableFactor::UNNEST { alias, .. } => {
            let key = alias
                .as_ref()
                .map(|a| a.name.value.to_lowercase())
                .unwrap_or_default();
            scope.insert(key, None);
        }
        _ => {
            scope.insert(String::new(), None);
        }
    };
    for t in &select.from {
        add(&t.relation);
        for j in &t.joins {
            add(&j.relation);
        }
    }
    scope
}

/// Column references inside an expression; `Err` when one is inside a
/// subquery or its table cannot be told.
fn expr_columns(
    expr: &Expr,
    scope: &HashMap<String, Option<Relation>>,
) -> Result<Vec<ColumnSource>, ()> {
    struct Refs<'a> {
        scope: &'a HashMap<String, Option<Relation>>,
        out: Vec<ColumnSource>,
        failed: bool,
    }
    impl Visitor for Refs<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            match e {
                Expr::Identifier(i) => match resolve(self.scope, None, i) {
                    Some(s) => self.out.push(s),
                    None => self.failed = true,
                },
                Expr::CompoundIdentifier(parts) => {
                    let (col, table) = parts.split_last().unwrap_or((&parts[0], &[]));
                    match resolve(self.scope, Some(table), col) {
                        Some(s) => self.out.push(s),
                        None => self.failed = true,
                    }
                }
                _ => {}
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_query(&mut self, _q: &Query) -> ControlFlow<()> {
            // A subquery (`(SELECT …)`, `EXISTS`, `IN (SELECT …)`) has its
            // own tables: its columns are not traced.
            self.failed = true;
            ControlFlow::Break(())
        }
    }
    let mut r = Refs {
        scope,
        out: Vec::new(),
        failed: false,
    };
    let _ = expr.visit(&mut r);
    if r.failed {
        return Err(());
    }
    r.out.sort();
    r.out.dedup();
    Ok(r.out)
}

fn resolve(
    scope: &HashMap<String, Option<Relation>>,
    table: Option<&[Ident]>,
    col: &Ident,
) -> Option<ColumnSource> {
    let rel = match table {
        None | Some([]) => {
            // Unqualified: certain only with one table in FROM.
            if scope.len() != 1 {
                return None;
            }
            scope.values().next()?.clone()?
        }
        Some([alias]) => scope.get(&alias.value.to_lowercase())?.clone()?,
        Some(parts) => {
            // `schema.table.col`: the relation as written, if it is in FROM.
            let want: Vec<String> = parts.iter().map(|p| p.value.to_lowercase()).collect();
            scope
                .values()
                .flatten()
                .find(|r| {
                    let have = lower(r);
                    have.len() >= want.len() && have[have.len() - want.len()..] == want[..]
                })?
                .clone()
        }
    };
    Some(ColumnSource {
        relation: rel,
        column: col.value.clone(),
    })
}

fn column_flows(q: &Query, names: &[String], ctes: &BTreeSet<String>) -> (Vec<ColumnFlow>, bool) {
    let mut body = q.body.as_ref();
    while let SetExpr::Query(inner) = body {
        body = inner.body.as_ref();
    }
    let SetExpr::Select(select) = body else {
        return (Vec::new(), false);
    };
    let scope = from_scope(select, ctes);
    let mut out = Vec::new();
    let mut complete = true;
    for (i, item) in select.projection.iter().enumerate() {
        let renamed = names.get(i).filter(|n| !n.is_empty()).cloned();
        let (output, expr) = match item {
            SelectItem::UnnamedExpr(e) => {
                let name = match e {
                    Expr::Identifier(id) => Some(id.value.clone()),
                    Expr::CompoundIdentifier(p) => p.last().map(|id| id.value.clone()),
                    _ => None,
                };
                match renamed.or(name) {
                    Some(n) => (n, e),
                    None => {
                        complete = false;
                        continue;
                    }
                }
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                (renamed.unwrap_or_else(|| alias.value.clone()), expr)
            }
            SelectItem::Wildcard(_) => {
                // Every column of the only table, by the same name.
                match (scope.len(), scope.values().next()) {
                    (1, Some(Some(rel))) if names.is_empty() => out.push(ColumnFlow {
                        output: "*".into(),
                        sources: vec![ColumnSource {
                            relation: rel.clone(),
                            column: "*".into(),
                        }],
                        direct: true,
                    }),
                    _ => complete = false,
                }
                continue;
            }
            SelectItem::QualifiedWildcard(kind, _) => {
                let rel = match kind {
                    sqlparser::ast::SelectItemQualifiedWildcardKind::ObjectName(n) => {
                        Relation::from_object(n).and_then(|r| {
                            if r.parts.len() == 1 {
                                scope.get(&r.parts[0].to_lowercase()).cloned().flatten()
                            } else {
                                None
                            }
                        })
                    }
                    _ => None,
                };
                match rel {
                    Some(rel) if names.is_empty() => out.push(ColumnFlow {
                        output: "*".into(),
                        sources: vec![ColumnSource {
                            relation: rel,
                            column: "*".into(),
                        }],
                        direct: true,
                    }),
                    _ => complete = false,
                }
                continue;
            }
            _ => {
                complete = false;
                continue;
            }
        };
        match expr_columns(expr, &scope) {
            Ok(sources) => {
                let direct = matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_));
                out.push(ColumnFlow {
                    output,
                    sources,
                    direct,
                });
            }
            Err(()) => complete = false,
        }
    }
    (out, complete)
}

/// A relation's name as text, for messages.
pub fn relation_text(r: &Relation) -> String {
    r.display()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(parts: &[&str]) -> Relation {
        Relation {
            parts: parts.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn src(parts: &[&str], col: &str) -> ColumnSource {
        ColumnSource {
            relation: rel(parts),
            column: col.into(),
        }
    }

    #[test]
    fn only_one_query_that_reads_passes_the_check() {
        for ok in [
            "SELECT * FROM t WHERE x IN (SELECT y FROM u)",
            "WITH a AS (SELECT 1 AS n) SELECT * FROM a",
            "SELECT id FROM t UNION SELECT id FROM u",
            "  select 1 ; ",
        ] {
            assert_eq!(check_read_query(ok, SqlDialect::Postgres), Ok(()), "{ok}");
        }
        assert!(check_read_query("SELECT `id` FROM `t`", SqlDialect::Mysql).is_ok());
        for (bad, why) in [
            ("SELECT 1; SELECT 2", "exactly one query"),
            ("DELETE FROM t", "only a query"),
            ("", "one query"),
            (
                "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
                "changes data",
            ),
            ("SELECT * INTO copy_of_t FROM t", "INTO"),
            ("SELECT FROM WHERE (", "could not be read"),
        ] {
            let e = check_read_query(bad, SqlDialect::Postgres).expect_err(bad);
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn reads_and_writes_of_each_statement() {
        let r = read_refs(
            "CREATE TABLE staging AS SELECT * FROM raw.orders o JOIN raw.customers c ON o.cid = c.id;\n\
             INSERT INTO mart.daily (day, total) SELECT day, sum(amount) FROM staging GROUP BY day;\n\
             UPDATE mart.daily SET total = 0 FROM ignore_list i WHERE mart.daily.day = i.day;\n\
             DELETE FROM old_rows;\n\
             DROP TABLE staging",
            SqlDialect::Postgres,
        );
        assert!(r.complete(), "{:?}", r.errors());
        let kinds: Vec<&str> = r.statements.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["create table", "insert", "update", "delete", "other"]
        );
        assert_eq!(
            r.statements[0].reads,
            vec![rel(&["raw", "orders"]), rel(&["raw", "customers"])]
        );
        assert_eq!(r.statements[0].writes, vec![rel(&["staging"])]);
        assert_eq!(r.statements[2].reads, vec![rel(&["ignore_list"])]);
        assert_eq!(r.statements[2].writes, vec![rel(&["mart", "daily"])]);
        assert_eq!(r.statements[3].writes, vec![rel(&["old_rows"])]);
        // `staging` is made by the script: not an input of it.
        assert_eq!(
            r.reads(),
            vec![
                rel(&["raw", "orders"]),
                rel(&["raw", "customers"]),
                rel(&["ignore_list"])
            ]
        );
        assert_eq!(
            r.writes(),
            vec![
                rel(&["staging"]),
                rel(&["mart", "daily"]),
                rel(&["old_rows"])
            ]
        );
    }

    #[test]
    fn ctes_subqueries_and_merge() {
        let r = read_refs(
            "WITH recent AS (SELECT * FROM sales.orders WHERE day > now() - interval '7 days')\n\
             SELECT r.id FROM recent r WHERE r.cid IN (SELECT id FROM sales.vip)",
            SqlDialect::Postgres,
        );
        assert!(r.complete());
        assert_eq!(
            r.reads(),
            vec![rel(&["sales", "orders"]), rel(&["sales", "vip"])]
        );
        // `r` is a CTE: its columns are not traced.
        assert!(!r.statements[0].columns_complete);

        let m = read_refs(
            "MERGE INTO dim.customer t USING staging.customer s ON t.id = s.id \
             WHEN MATCHED THEN UPDATE SET name = s.name WHEN NOT MATCHED THEN INSERT (id, name) VALUES (s.id, s.name)",
            SqlDialect::Postgres,
        );
        assert!(m.complete(), "{:?}", m.errors());
        assert_eq!(m.statements[0].kind, "merge");
        assert_eq!(m.reads(), vec![rel(&["staging", "customer"])]);
        assert_eq!(m.writes(), vec![rel(&["dim", "customer"])]);
    }

    #[test]
    fn duckdb_file_readers_and_copy() {
        let r = read_refs(
            "CREATE TABLE t AS SELECT * FROM read_csv('/data/a.csv') a JOIN 'b.parquet' b USING (id);\n\
             SELECT * FROM read_parquet(['p1.parquet', 'p2.parquet']);\n\
             COPY (SELECT id, total FROM t) TO '/out/t.parquet' (FORMAT parquet);\n\
             COPY t FROM '/in/more.csv'",
            SqlDialect::Duckdb,
        );
        assert!(r.complete(), "{:?}", r.errors());
        assert_eq!(
            r.files_read(),
            vec![
                "/data/a.csv",
                "b.parquet",
                "p1.parquet",
                "p2.parquet",
                "/in/more.csv"
            ]
        );
        assert_eq!(r.files_written(), vec!["/out/t.parquet"]);
        // `read_csv` is a reader, not a table.
        assert!(r.reads().is_empty(), "{:?}", r.reads());
        assert_eq!(r.writes(), vec![rel(&["t"])]);
        let copy = &r.statements[2];
        assert_eq!(copy.kind, "copy");
        assert!(copy.columns_complete);
        assert_eq!(copy.columns.len(), 2);
    }

    #[test]
    fn column_flows_are_kept_only_when_certain() {
        let r = read_refs(
            "CREATE VIEW v (customer, spend) AS SELECT c.name, sum(o.amount) * 1.1 FROM shop.orders o JOIN shop.customers c ON o.cid = c.id GROUP BY c.name",
            SqlDialect::Duckdb,
        );
        let s = &r.statements[0];
        assert!(s.columns_complete, "{s:?}");
        assert_eq!(
            s.columns,
            vec![
                ColumnFlow {
                    output: "customer".into(),
                    sources: vec![src(&["shop", "customers"], "name")],
                    direct: true,
                },
                ColumnFlow {
                    output: "spend".into(),
                    sources: vec![src(&["shop", "orders"], "amount")],
                    direct: false,
                },
            ]
        );

        // One table: unqualified columns and `*` are certain.
        let r = read_refs(
            "SELECT id, upper(name) AS name_uc, * FROM people",
            SqlDialect::Sqlite,
        );
        let s = &r.statements[0];
        assert!(s.columns_complete);
        assert_eq!(s.columns[0].sources, vec![src(&["people"], "id")]);
        assert_eq!(s.columns[1].output, "name_uc");
        assert!(!s.columns[1].direct);
        assert_eq!(s.columns[2].output, "*");

        // Two tables: an unqualified column is not guessed.
        let r = read_refs("SELECT id FROM a, b", SqlDialect::Generic);
        assert!(!r.statements[0].columns_complete);
        assert!(r.statements[0].columns.is_empty());

        // An unnamed expression and a set operation are incomplete.
        assert!(
            !read_refs("SELECT a + 1 FROM t", SqlDialect::Generic).statements[0].columns_complete
        );
        assert!(
            !read_refs("SELECT a FROM t UNION SELECT a FROM u", SqlDialect::Generic).statements[0]
                .columns_complete
        );

        // INSERT with a column list maps by position.
        let r = read_refs(
            "INSERT INTO tgt (x, y) SELECT a, b FROM src",
            SqlDialect::Mysql,
        );
        assert_eq!(r.statements[0].columns[1].output, "y");
        assert_eq!(r.statements[0].columns[1].sources, vec![src(&["src"], "b")]);
    }

    #[test]
    fn dialects_and_text_that_is_not_understood() {
        let r = read_refs("SELECT `id` FROM `shop`.`orders`", SqlDialect::Mysql);
        assert_eq!(r.reads(), vec![rel(&["shop", "orders"])]);
        let r = read_refs(
            "SELECT 1 FROM \"My Schema\".\"Odd \"\"Name\"\"\"",
            SqlDialect::Postgres,
        );
        assert_eq!(r.reads(), vec![rel(&["My Schema", "Odd \"Name\""])]);

        // One bad statement does not hide the others.
        let r = read_refs(
            "SELECT * FROM good; SELEC nonsense FROM; INSERT INTO out SELECT * FROM good2",
            SqlDialect::Postgres,
        );
        assert!(!r.complete());
        assert_eq!(r.errors().len(), 1);
        assert!(r.errors()[0].starts_with("statement 2:"));
        assert_eq!(r.reads(), vec![rel(&["good"]), rel(&["good2"])]);
        assert_eq!(r.writes(), vec![rel(&["out"])]);

        // Text too long is not read.
        let long = "SELECT 1;".repeat(MAX_SQL_LEN / 9 + 1);
        assert!(!read_refs(&long, SqlDialect::Generic).complete());

        // Deep nesting is refused, not a crash.
        let deep = format!("SELECT {}1{}", "(".repeat(5000), ")".repeat(5000));
        assert!(!read_refs(&deep, SqlDialect::Generic).complete());
    }
}
