//! Recipe → DuckDB SQL.
//!
//! A recipe becomes one query: each source and each enabled step is a CTE
//! that reads the one before it, and the query selects from the last one.
//!
//! ```sql
//! WITH
//!   "src_0" AS (SELECT * FROM read_csv_auto('/data/orders.csv')),
//!   "step_1" AS (SELECT * FROM "src_0" WHERE "status" = 'paid'),
//!   "step_2" AS (SELECT "region", sum("amount") AS "total" FROM "step_1" GROUP BY ALL)
//! SELECT * FROM "step_2"
//! ```
//!
//! A preview runs exactly this text with `LIMIT n + 1` appended, and a full
//! run (export, row count) runs it without, so a preview can only differ
//! from a full run in how many rows it returns.
//!
//! Identifiers and values are quoted with [`hds_file_engine::sql_text`].
//! The only SQL taken from the recipe is a calculated column's expression
//! and a custom SQL step's query; [`check_fragment`] makes sure neither can
//! reach outside its own place in the query.

use std::path::Path;

use hds_file_engine::FileKind;
use hds_file_engine::sql_text::{
    is_row_returning, leading_keyword, quote_ident as qi, quote_literal as ql, split_statements,
};

use crate::recipe::{
    AggFunction, CastError, Combine, CompareOp, Condition, DatePart, Fill, JoinKind, Recipe,
    SortKey, Source, StepKind, TextOp, WindowFunction,
};

/// Why a recipe could not be turned into SQL. `step` is the index of the
/// step at fault (`None` for the input source).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CompileError {
    pub step: Option<usize>,
    pub message: String,
}

fn err<T>(step: Option<usize>, message: impl Into<String>) -> Result<T, CompileError> {
    Err(CompileError {
        step,
        message: message.into(),
    })
}

/// A compiled recipe: the CTEs and the name of the last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    ctes: Vec<(String, String)>,
    last: String,
}

impl Plan {
    /// The full query.
    pub fn sql(&self) -> String {
        self.with_tail("")
    }

    /// The query limited to `limit + 1` rows, so the caller can tell whether
    /// there were more than `limit`.
    pub fn preview_sql(&self, limit: usize) -> String {
        self.with_tail(&format!("LIMIT {}", limit.saturating_add(1)))
    }

    /// `SELECT count(*)` over the full query.
    pub fn count_sql(&self) -> String {
        format!("SELECT count(*) AS \"rows\" FROM (\n{}\n)", self.sql())
    }

    /// `DESCRIBE` of the full query: its columns and types, without reading rows.
    pub fn describe_sql(&self) -> String {
        format!("DESCRIBE {}", self.sql())
    }

    fn with_tail(&self, tail: &str) -> String {
        let mut out = String::from("WITH\n");
        for (i, (name, body)) in self.ctes.iter().enumerate() {
            if i > 0 {
                out.push_str(",\n");
            }
            out.push_str(&format!("  {} AS (\n{body}\n  )", qi(name)));
        }
        out.push_str(&format!("\nSELECT * FROM {}", qi(&self.last)));
        if !tail.is_empty() {
            out.push('\n');
            out.push_str(tail);
        }
        out
    }
}

/// Compile the recipe up to and including step `upto` (all steps when
/// `None`; `Some(0)` with no steps… see below). `upto` counts steps from 0;
/// pass `None` for the whole recipe. To see the source alone, use
/// [`compile_source`].
pub fn compile(recipe: &Recipe, upto: Option<usize>) -> Result<Plan, CompileError> {
    let end = match upto {
        Some(i) if i >= recipe.steps.len() => {
            return err(None, format!("the recipe has no step {}", i + 1));
        }
        Some(i) => i + 1,
        None => recipe.steps.len(),
    };
    build(recipe, end)
}

/// The plan that reads the input source with no steps applied.
pub fn compile_source(recipe: &Recipe) -> Result<Plan, CompileError> {
    build(recipe, 0)
}

fn build(recipe: &Recipe, end: usize) -> Result<Plan, CompileError> {
    let mut ctes = vec![(
        "src_0".to_string(),
        source_body(recipe, &recipe.input, None)?,
    )];
    let mut prev = "src_0".to_string();
    // Extra sources are added once, the first time a step refers to them.
    let mut extra: Vec<(String, String)> = Vec::new();
    for (i, step) in recipe.steps.iter().enumerate().take(end) {
        if !step.enabled {
            continue;
        }
        let mut source_cte = |id: &str| -> Result<String, CompileError> {
            let index = recipe
                .sources
                .iter()
                .position(|s| s.id == id)
                .ok_or_else(|| CompileError {
                    step: Some(i),
                    message: "the source this step uses is no longer in the recipe".into(),
                })?;
            let name = format!("src_{}", index + 1);
            if !extra.iter().any(|(n, _)| *n == name) {
                extra.push((
                    name.clone(),
                    source_body(recipe, &recipe.sources[index], Some(i))?,
                ));
            }
            Ok(name)
        };
        let body = step_body(&step.kind, &prev, i, &mut source_cte)?;
        let name = format!("step_{}", i + 1);
        ctes.push((name.clone(), body));
        prev = name;
    }
    // Sources first, so every CTE only refers to ones defined before it.
    let mut all = Vec::with_capacity(ctes.len() + extra.len());
    all.push(ctes.remove(0));
    all.extend(extra);
    all.extend(ctes);
    let plan = Plan {
        ctes: all,
        last: prev,
    };
    // Belt and braces: whatever the steps contain, the result must be one
    // statement, so running it can never execute anything else.
    if split_statements(&plan.sql()).len() != 1 {
        return err(None, "the recipe does not compile to a single query");
    }
    Ok(plan)
}

fn kind_from_token(token: &str) -> Option<FileKind> {
    Some(match token.trim().to_ascii_lowercase().as_str() {
        "csv" => FileKind::Csv,
        "tsv" => FileKind::Tsv,
        "parquet" => FileKind::Parquet,
        "json" => FileKind::Json,
        "jsonl" | "ndjson" | "json_lines" => FileKind::JsonLines,
        "xlsx" | "xlsm" | "xlsb" => FileKind::Xlsx,
        "xls" => FileKind::Xls,
        "ods" => FileKind::Ods,
        _ => return None,
    })
}

/// The key of a source's staged table ([`hds_file_engine::stage`]): sheets
/// and database tables are loaded into the session before the recipe runs.
pub fn stage_key(recipe: &Recipe, source: &Source) -> String {
    format!("{}_{}", recipe.id, source.id)
}

/// The file kind of a file source (detected when its format is empty).
pub fn file_kind(source: &Source) -> Result<FileKind, String> {
    if source.format.trim().is_empty() {
        hds_file_engine::detect(Path::new(&source.path))
            .map(|d| d.kind)
            .map_err(|e| format!("{}: {e}", source.name))
    } else {
        kind_from_token(&source.format)
            .ok_or_else(|| format!("unknown file format {:?}", source.format))
    }
}

pub fn is_spreadsheet(kind: FileKind) -> bool {
    matches!(kind, FileKind::Xlsx | FileKind::Xls | FileKind::Ods)
}

fn source_body(
    recipe: &Recipe,
    source: &Source,
    step: Option<usize>,
) -> Result<String, CompileError> {
    let staged = || {
        format!(
            "SELECT * FROM {}",
            qi(&hds_file_engine::stage::table_name(&stage_key(
                recipe, source
            )))
        )
    };
    if source.table.is_some() {
        return Ok(staged());
    }
    let kind = file_kind(source).map_err(|message| CompileError { step, message })?;
    if is_spreadsheet(kind) {
        return Ok(staged());
    }
    let path = Path::new(&source.path);
    let reader = hds_file_engine::tabular::reader_sql(path, kind).map_err(|e| CompileError {
        step,
        message: format!("{}: {e}", source.name),
    })?;
    Ok(format!("SELECT * FROM {reader}"))
}

// ---- checks --------------------------------------------------------------------------------

fn column(step: usize, name: &str) -> Result<String, CompileError> {
    if name.trim().is_empty() {
        return err(Some(step), "choose a column");
    }
    Ok(qi(name))
}

fn columns(step: usize, names: &[String], what: &str) -> Result<Vec<String>, CompileError> {
    if names.is_empty() {
        return err(Some(step), format!("choose at least one column {what}"));
    }
    names.iter().map(|n| column(step, n)).collect()
}

/// A name for a column the step creates.
fn new_name(step: usize, name: &str) -> Result<String, CompileError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return err(Some(step), "give the new column a name");
    }
    if trimmed.chars().count() > 255 || trimmed.chars().any(char::is_control) {
        return err(
            Some(step),
            "column names are at most 255 characters, without control characters",
        );
    }
    Ok(qi(trimmed))
}

const TYPES: &[&str] = &[
    "BOOLEAN",
    "TINYINT",
    "SMALLINT",
    "INTEGER",
    "INT",
    "BIGINT",
    "HUGEINT",
    "UTINYINT",
    "USMALLINT",
    "UINTEGER",
    "UBIGINT",
    "FLOAT",
    "REAL",
    "DOUBLE",
    "DECIMAL",
    "NUMERIC",
    "VARCHAR",
    "TEXT",
    "STRING",
    "DATE",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "INTERVAL",
    "UUID",
    "BLOB",
];

/// A type name from [`TYPES`], optionally with `(precision[, scale])`.
pub fn check_type(step: usize, raw: &str) -> Result<String, CompileError> {
    let t = raw.trim().to_ascii_uppercase();
    let (base, args) = match t.find('(') {
        Some(open) => (t[..open].trim().to_string(), Some(&t[open..])),
        None => (t.clone(), None),
    };
    let args_ok = match args {
        None => true,
        Some(a) => {
            a.ends_with(')')
                && a[1..a.len() - 1]
                    .split(',')
                    .all(|n| !n.trim().is_empty() && n.trim().chars().all(|c| c.is_ascii_digit()))
                && a[1..a.len() - 1].split(',').count() <= 2
        }
    };
    if !TYPES.contains(&base.as_str()) || !args_ok {
        return err(
            Some(step),
            format!(
                "{raw:?} is not a type this step can convert to; use one of {}",
                TYPES.join(", ")
            ),
        );
    }
    Ok(match args {
        Some(a) => format!("{base}{}", a.replace(' ', "")),
        None => base,
    })
}

/// Check SQL taken from the recipe (a calculated column's expression, or a
/// custom step's query) so it stays inside the parentheses it is put in:
/// strings, quoted names and comments must be closed, brackets must never
/// close more than they opened, and there is no `;` except one at the end.
/// Returns the text without that trailing `;`.
pub fn check_fragment(step: usize, text: &str) -> Result<String, CompileError> {
    let trimmed = text.trim().trim_end_matches(';').trim_end();
    if trimmed.is_empty() {
        return err(Some(step), "write the SQL for this step");
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut depth: i64 = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' | '"' => {
                // E'…' strings take backslash escapes, so this scanner could
                // disagree with DuckDB about where they end: refuse them.
                let escape_string = c == '\''
                    && i > 0
                    && matches!(chars[i - 1], 'e' | 'E')
                    && (i < 2 || !(chars[i - 2].is_alphanumeric() || chars[i - 2] == '_'));
                if escape_string {
                    return err(Some(step), "E'…' strings are not supported here; use '…'");
                }
                // Quoted text; a doubled quote is an escaped quote.
                let mut j = i + 1;
                loop {
                    match chars.get(j) {
                        None => return err(Some(step), "a quote is not closed"),
                        Some(&q) if q == c => {
                            if chars.get(j + 1) == Some(&c) {
                                j += 2;
                                continue;
                            }
                            break;
                        }
                        Some(_) => j += 1,
                    }
                }
                i = j + 1;
                continue;
            }
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                let mut j = i + 2;
                loop {
                    if j + 1 >= chars.len() {
                        return err(Some(step), "a /* comment is not closed");
                    }
                    if chars[j] == '*' && chars[j + 1] == '/' {
                        break;
                    }
                    j += 1;
                }
                i = j + 2;
                continue;
            }
            '$' => {
                return err(
                    Some(step),
                    "dollar-quoted text ($…$) is not supported here; use '…'",
                );
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return err(Some(step), "a closing bracket has no opening bracket");
                }
            }
            ';' => return err(Some(step), "only one statement is allowed (remove the ';')"),
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return err(Some(step), "a bracket is not closed");
    }
    Ok(trimmed.to_string())
}

// ---- conditions ----------------------------------------------------------------------------

fn as_text(col: &str) -> String {
    format!("CAST({col} AS VARCHAR)")
}

/// A boolean expression for one condition. `<>` keeps rows whose value is
/// missing, as a person reading "is not x" expects; ordering comparisons
/// leave them out.
fn condition(step: usize, c: &Condition) -> Result<String, CompileError> {
    let col = column(step, &c.column)?;
    let v = ql(&c.value);
    if !c.op.is_unary() && c.value.is_empty() && matches!(c.op, CompareOp::Matches) {
        return err(Some(step), "write the pattern to match");
    }
    Ok(match c.op {
        CompareOp::Eq => format!("{col} = {v}"),
        CompareOp::Ne => format!("{col} IS DISTINCT FROM {v}"),
        CompareOp::Lt => format!("{col} < {v}"),
        CompareOp::Le => format!("{col} <= {v}"),
        CompareOp::Gt => format!("{col} > {v}"),
        CompareOp::Ge => format!("{col} >= {v}"),
        CompareOp::Contains => format!("contains({}, {v})", as_text(&col)),
        CompareOp::NotContains => format!("NOT coalesce(contains({}, {v}), false)", as_text(&col)),
        CompareOp::StartsWith => format!("starts_with({}, {v})", as_text(&col)),
        CompareOp::EndsWith => format!("ends_with({}, {v})", as_text(&col)),
        CompareOp::Matches => format!("regexp_matches({}, {v})", as_text(&col)),
        CompareOp::IsNull => format!("{col} IS NULL"),
        CompareOp::NotNull => format!("{col} IS NOT NULL"),
    })
}

fn order_by(step: usize, keys: &[SortKey]) -> Result<String, CompileError> {
    let parts = keys
        .iter()
        .map(|k| {
            Ok(format!(
                "{} {} NULLS LAST",
                column(step, &k.column)?,
                if k.descending { "DESC" } else { "ASC" }
            ))
        })
        .collect::<Result<Vec<_>, CompileError>>()?;
    Ok(parts.join(", "))
}

fn aggregate(step: usize, f: AggFunction, col: &str) -> Result<String, CompileError> {
    if col.is_empty() && f != AggFunction::Count {
        return err(Some(step), "choose the column to aggregate");
    }
    let c = if col.is_empty() {
        String::new()
    } else {
        qi(col)
    };
    Ok(match f {
        AggFunction::Count if c.is_empty() => "count(*)".into(),
        AggFunction::Count => format!("count({c})"),
        AggFunction::CountDistinct => format!("count(DISTINCT {c})"),
        AggFunction::Sum => format!("sum({c})"),
        AggFunction::Avg => format!("avg({c})"),
        AggFunction::Min => format!("min({c})"),
        AggFunction::Max => format!("max({c})"),
        AggFunction::Median => format!("median({c})"),
        AggFunction::First => format!("first({c})"),
    })
}

/// Put `expr` either in place of `column` or into a new column.
fn put(
    step: usize,
    input: &str,
    column_name: &str,
    new_column: &str,
    expr: &str,
) -> Result<String, CompileError> {
    if new_column.trim().is_empty() {
        let col = column(step, column_name)?;
        Ok(format!("SELECT * REPLACE ({expr} AS {col}) FROM {input}"))
    } else {
        Ok(format!(
            "SELECT *, {expr} AS {} FROM {input}",
            new_name(step, new_column)?
        ))
    }
}

// ---- steps ---------------------------------------------------------------------------------

fn step_body(
    kind: &StepKind,
    prev: &str,
    step: usize,
    source_cte: &mut dyn FnMut(&str) -> Result<String, CompileError>,
) -> Result<String, CompileError> {
    let input = qi(prev);
    Ok(match kind {
        StepKind::Select { columns: cols } => {
            format!(
                "SELECT {} FROM {input}",
                columns(step, cols, "to keep")?.join(", ")
            )
        }
        StepKind::Remove { columns: cols } => format!(
            "SELECT * EXCLUDE ({}) FROM {input}",
            columns(step, cols, "to remove")?.join(", ")
        ),
        StepKind::Rename { renames } => {
            if renames.is_empty() {
                return err(Some(step), "add a column to rename");
            }
            let mut seen = std::collections::HashSet::new();
            let mut parts = Vec::new();
            for r in renames {
                let to = new_name(step, &r.to)?;
                if !seen.insert(r.to.trim().to_lowercase()) {
                    return err(
                        Some(step),
                        format!("two columns would be named {:?}", r.to.trim()),
                    );
                }
                parts.push(format!("{} AS {to}", column(step, &r.from)?));
            }
            format!("SELECT * RENAME ({}) FROM {input}", parts.join(", "))
        }
        StepKind::Cast {
            column: c,
            to,
            on_error,
        } => {
            let col = column(step, c)?;
            let t = check_type(step, to)?;
            let f = match on_error {
                CastError::Null => "TRY_CAST",
                CastError::Fail => "CAST",
            };
            format!("SELECT * REPLACE ({f}({col} AS {t}) AS {col}) FROM {input}")
        }
        StepKind::Filter {
            combine,
            conditions,
        } => {
            if conditions.is_empty() {
                return err(Some(step), "add a condition");
            }
            let joiner = match combine {
                Combine::All => " AND ",
                Combine::Any => " OR ",
            };
            let parts = conditions
                .iter()
                .map(|c| condition(step, c).map(|s| format!("({s})")))
                .collect::<Result<Vec<_>, _>>()?;
            format!("SELECT * FROM {input} WHERE {}", parts.join(joiner))
        }
        StepKind::Sort { keys } => {
            if keys.is_empty() {
                return err(Some(step), "choose a column to sort by");
            }
            format!("SELECT * FROM {input} ORDER BY {}", order_by(step, keys)?)
        }
        StepKind::Distinct { columns: cols } => {
            if cols.is_empty() {
                format!("SELECT DISTINCT * FROM {input}")
            } else {
                // Keep, for each key, the row that sorts first (rows compare
                // as structs), so the choice does not depend on scan order.
                let keys = columns(step, cols, "")?.join(", ");
                let row = qi("__hds_row");
                format!(
                    "SELECT {row}.* FROM {input} AS {row} QUALIFY row_number() OVER (PARTITION BY {keys} ORDER BY {row}) = 1"
                )
            }
        }
        StepKind::FillNull {
            columns: cols,
            with,
            value,
        } => {
            let cols = columns(step, cols, "to fill")?;
            if *with == Fill::Value && value.is_empty() {
                return err(
                    Some(step),
                    "write the value to put in place of missing values",
                );
            }
            let parts = cols
                .iter()
                .map(|c| {
                    let fill = match with {
                        Fill::Value => ql(value),
                        Fill::Mean => format!("avg({c}) OVER ()"),
                        Fill::Median => format!("median({c}) OVER ()"),
                        Fill::Mode => format!("mode({c}) OVER ()"),
                    };
                    format!("coalesce({c}, {fill}) AS {c}")
                })
                .collect::<Vec<_>>();
            format!("SELECT * REPLACE ({}) FROM {input}", parts.join(", "))
        }
        StepKind::DropNulls { columns: cols } => {
            if cols.is_empty() {
                format!("SELECT * FROM {input} WHERE COLUMNS(*) IS NOT NULL")
            } else {
                let parts = columns(step, cols, "")?
                    .iter()
                    .map(|c| format!("{c} IS NOT NULL"))
                    .collect::<Vec<_>>();
                format!("SELECT * FROM {input} WHERE {}", parts.join(" AND "))
            }
        }
        StepKind::Text {
            column: c,
            transform,
            new_column,
        } => {
            let x = as_text(&column(step, c)?);
            let expr = match transform {
                TextOp::Trim => format!("trim({x})"),
                TextOp::Upper => format!("upper({x})"),
                TextOp::Lower => format!("lower({x})"),
                TextOp::CollapseSpaces => format!("trim(regexp_replace({x}, '\\s+', ' ', 'g'))"),
                TextOp::Replace { find, with } => {
                    if find.is_empty() {
                        return err(Some(step), "write the text to find");
                    }
                    format!("replace({x}, {}, {})", ql(find), ql(with))
                }
                TextOp::RegexReplace { pattern, with } => {
                    if pattern.is_empty() {
                        return err(Some(step), "write the pattern to replace");
                    }
                    format!("regexp_replace({x}, {}, {}, 'g')", ql(pattern), ql(with))
                }
                TextOp::Substring { start, length } => {
                    if *start == 0 {
                        return err(Some(step), "positions start at 1");
                    }
                    if *length == 0 {
                        format!("substring({x}, {start})")
                    } else {
                        format!("substring({x}, {start}, {length})")
                    }
                }
                TextOp::SplitPart { delimiter, index } => {
                    if delimiter.is_empty() || *index == 0 {
                        return err(Some(step), "write the delimiter and a part number from 1");
                    }
                    format!("split_part({x}, {}, {index})", ql(delimiter))
                }
                TextOp::PadLeft { length, fill } => {
                    if fill.is_empty() || *length == 0 {
                        return err(Some(step), "write the length and the fill character");
                    }
                    format!("lpad({x}, {length}, {})", ql(fill))
                }
                TextOp::Length => format!("length({x})"),
            };
            put(step, &input, c, new_column, &expr)?
        }
        StepKind::Date {
            column: c,
            part,
            pattern,
            new_column,
        } => {
            let col = column(step, c)?;
            let needs_pattern = matches!(part, DatePart::Format | DatePart::Parse);
            if needs_pattern && pattern.is_empty() {
                return err(Some(step), "write the date pattern, for example %Y-%m-%d");
            }
            let expr = match part {
                DatePart::Year => format!("year({col})"),
                DatePart::Quarter => format!("quarter({col})"),
                DatePart::Month => format!("month({col})"),
                DatePart::Day => format!("day({col})"),
                DatePart::Weekday => format!("dayofweek({col})"),
                DatePart::Hour => format!("hour({col})"),
                DatePart::Minute => format!("minute({col})"),
                DatePart::Date => format!("CAST({col} AS DATE)"),
                DatePart::StartOfMonth => format!("CAST(date_trunc('month', {col}) AS DATE)"),
                DatePart::StartOfYear => format!("CAST(date_trunc('year', {col}) AS DATE)"),
                DatePart::Format => format!("strftime({col}, {})", ql(pattern)),
                DatePart::Parse => format!("try_strptime({}, {})", as_text(&col), ql(pattern)),
            };
            put(step, &input, c, new_column, &expr)?
        }
        StepKind::ReplaceValues {
            column: c,
            mappings,
        } => {
            let col = column(step, c)?;
            if mappings.is_empty() {
                return err(Some(step), "add a value to replace");
            }
            let whens = mappings
                .iter()
                .map(|m| format!("WHEN {} THEN {}", ql(&m.from), ql(&m.to)))
                .collect::<Vec<_>>();
            format!(
                "SELECT * REPLACE (CASE {col} {} ELSE {col} END AS {col}) FROM {input}",
                whens.join(" ")
            )
        }
        StepKind::Conditional {
            name,
            rules,
            otherwise,
            result_type,
        } => {
            let target = new_name(step, name)?;
            if rules.is_empty() {
                return err(Some(step), "add a rule");
            }
            let mut case = String::from("CASE");
            for r in rules {
                let cond = condition(
                    step,
                    &Condition {
                        column: r.column.clone(),
                        op: r.op,
                        value: r.value.clone(),
                    },
                )?;
                case.push_str(&format!(" WHEN {cond} THEN {}", ql(&r.result)));
            }
            match otherwise {
                Some(o) => case.push_str(&format!(" ELSE {}", ql(o))),
                None => case.push_str(" ELSE NULL"),
            }
            case.push_str(" END");
            let expr = if result_type.trim().is_empty() {
                case
            } else {
                format!("CAST({case} AS {})", check_type(step, result_type)?)
            };
            format!("SELECT *, {expr} AS {target} FROM {input}")
        }
        StepKind::Calculated { name, expression } => {
            let target = new_name(step, name)?;
            let expr = check_fragment(step, expression)?;
            format!("SELECT *, (\n{expr}\n) AS {target} FROM {input}")
        }
        StepKind::GroupBy { keys, aggregations } => {
            if keys.is_empty() && aggregations.is_empty() {
                return err(
                    Some(step),
                    "choose columns to group by or add an aggregation",
                );
            }
            let mut parts = keys
                .iter()
                .map(|k| column(step, k))
                .collect::<Result<Vec<_>, _>>()?;
            for a in aggregations {
                parts.push(format!(
                    "{} AS {}",
                    aggregate(step, a.function, &a.column)?,
                    new_name(step, &a.name)?
                ));
            }
            let group = if keys.is_empty() { "" } else { " GROUP BY ALL" };
            format!("SELECT {} FROM {input}{group}", parts.join(", "))
        }
        StepKind::Pivot {
            column: c,
            value,
            function,
            group_by,
            values,
        } => {
            let col = column(step, c)?;
            let using = aggregate(step, *function, value)?;
            let within = if values.is_empty() {
                String::new()
            } else {
                format!(
                    " IN ({})",
                    values.iter().map(|v| ql(v)).collect::<Vec<_>>().join(", ")
                )
            };
            let group = if group_by.is_empty() {
                String::new()
            } else {
                format!(" GROUP BY {}", columns(step, group_by, "")?.join(", "))
            };
            format!("PIVOT {input} ON {col}{within} USING {using}{group}")
        }
        StepKind::Unpivot {
            columns: cols,
            name_column,
            value_column,
        } => format!(
            "UNPIVOT {input} ON {} INTO NAME {} VALUE {}",
            columns(step, cols, "to turn into rows")?.join(", "),
            new_name(step, name_column)?,
            new_name(step, value_column)?
        ),
        StepKind::Union { sources, distinct } => {
            if sources.is_empty() {
                return err(Some(step), "choose the data to append");
            }
            let op = if *distinct {
                "UNION BY NAME"
            } else {
                "UNION ALL BY NAME"
            };
            let mut sql = format!("SELECT * FROM {input}");
            for s in sources {
                sql.push_str(&format!("\n{op} SELECT * FROM {}", qi(&source_cte(s)?)));
            }
            sql
        }
        StepKind::Join {
            source,
            kind,
            on,
            prefix,
        } => {
            let right = qi(&source_cte(source)?);
            let (l, r) = (qi("__hds_l"), qi("__hds_r"));
            let cond = if *kind == JoinKind::Cross {
                if !on.is_empty() {
                    return err(
                        Some(step),
                        "a cross join pairs every row; it takes no matching columns",
                    );
                }
                String::new()
            } else {
                if on.is_empty() {
                    return err(Some(step), "choose the columns to match");
                }
                let parts = on
                    .iter()
                    .map(|k| {
                        Ok(format!(
                            "{l}.{} = {r}.{}",
                            column(step, &k.left)?,
                            column(step, &k.right)?
                        ))
                    })
                    .collect::<Result<Vec<_>, CompileError>>()?;
                format!(" ON {}", parts.join(" AND "))
            };
            let right_cols = if prefix.trim().is_empty() {
                format!("{r}.*")
            } else {
                if prefix.chars().any(|c| c.is_control() || c == '\\') {
                    return err(
                        Some(step),
                        "the column prefix cannot contain control characters or '\\'",
                    );
                }
                format!("COLUMNS({r}.*) AS {}", qi(&format!("{}\\0", prefix.trim())))
            };
            let (join, select) = match kind {
                JoinKind::Inner => ("JOIN", format!("{l}.*, {right_cols}")),
                JoinKind::Left => ("LEFT JOIN", format!("{l}.*, {right_cols}")),
                JoinKind::Right => ("RIGHT JOIN", format!("{l}.*, {right_cols}")),
                JoinKind::Full => ("FULL JOIN", format!("{l}.*, {right_cols}")),
                JoinKind::Cross => ("CROSS JOIN", format!("{l}.*, {right_cols}")),
                JoinKind::Semi => ("SEMI JOIN", format!("{l}.*")),
                JoinKind::Anti => ("ANTI JOIN", format!("{l}.*")),
            };
            format!("SELECT {select} FROM {input} AS {l} {join} {right} AS {r}{cond}")
        }
        StepKind::Window {
            name,
            function,
            column: c,
            partition_by,
            order_by: keys,
            n,
        } => {
            let target = new_name(step, name)?;
            if function.needs_column() && c.is_empty() {
                return err(Some(step), "choose the column for this function");
            }
            let ordered = !matches!(function, WindowFunction::RowNumber);
            if ordered && keys.is_empty() {
                return err(
                    Some(step),
                    "choose a column to order by; this function depends on row order",
                );
            }
            let col = if c.is_empty() { String::new() } else { qi(c) };
            let running = " ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW";
            let (f, frame) = match function {
                WindowFunction::RowNumber => ("row_number()".to_string(), ""),
                WindowFunction::Rank => ("rank()".into(), ""),
                WindowFunction::DenseRank => ("dense_rank()".into(), ""),
                WindowFunction::PercentRank => ("percent_rank()".into(), ""),
                WindowFunction::Ntile => {
                    if *n == 0 {
                        return err(Some(step), "choose how many groups (at least 1)");
                    }
                    (format!("ntile({n})"), "")
                }
                WindowFunction::Lag => (format!("lag({col}, {})", (*n).max(1)), ""),
                WindowFunction::Lead => (format!("lead({col}, {})", (*n).max(1)), ""),
                WindowFunction::RunningSum => (format!("sum({col})"), running),
                WindowFunction::RunningAvg => (format!("avg({col})"), running),
                WindowFunction::RunningCount => ("count(*)".into(), running),
            };
            let mut over = Vec::new();
            if !partition_by.is_empty() {
                over.push(format!(
                    "PARTITION BY {}",
                    columns(step, partition_by, "")?.join(", ")
                ));
            }
            if !keys.is_empty() {
                over.push(format!("ORDER BY {}{frame}", order_by(step, keys)?));
            }
            format!(
                "SELECT *, {f} OVER ({}) AS {target} FROM {input}",
                over.join(" ")
            )
        }
        StepKind::Sql { query } => {
            let q = check_fragment(step, query)?;
            if !is_row_returning(&q) {
                return err(
                    Some(step),
                    "the query must return rows (SELECT, WITH, VALUES or FROM …)",
                );
            }
            hds_file_engine::analytics::check_statement_allowed(&q).map_err(|e| CompileError {
                step: Some(step),
                message: e.to_string(),
            })?;
            let input_cte = format!("{} AS (SELECT * FROM {input})", qi("input"));
            if leading_keyword(&q) == "with" {
                // Merge with the query's own WITH: `WITH input AS (…), <its CTEs>`.
                let rest = q.trim_start()[4..].trim_start();
                let (recursive, rest) = match rest.get(..9) {
                    Some(w) if w.eq_ignore_ascii_case("recursive") => {
                        ("RECURSIVE ", rest[9..].trim_start())
                    }
                    _ => ("", rest),
                };
                format!("WITH {recursive}{input_cte},\n{rest}\n")
            } else {
                format!("WITH {input_cte}\n{q}\n")
            }
        }
    })
}
