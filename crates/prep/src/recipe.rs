//! The recipe document: a source, optional extra sources for joins and
//! unions, and an ordered list of steps. Stored as JSON (`*.hdr.json`).
//!
//! Steps name columns and carry literal values; they never carry SQL except
//! in the two steps that exist for it ([`StepKind::Calculated`] and
//! [`StepKind::Sql`]). [`crate::compile`] turns a recipe into one DuckDB
//! query.

use serde::{Deserialize, Serialize};

/// Current recipe file format. Files with a larger number are refused.
///
/// Format 2 added spreadsheet sheets and database tables as sources. A
/// recipe is saved as format 1 unless it uses them, so earlier versions of
/// the app keep opening the recipes they can run. Those versions refuse
/// format 2, so they cannot drop the new fields by saving over the file.
pub const RECIPE_FORMAT_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub format: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The data the first step reads.
    pub input: Source,
    /// Further sources that join and union steps refer to by id.
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Recipe {
    pub fn new(id: impl Into<String>, name: impl Into<String>, input: Source) -> Self {
        Self {
            // The oldest format; saving records the one the recipe needs.
            format: 1,
            id: id.into(),
            name: name.into(),
            description: String::new(),
            input,
            sources: Vec::new(),
            steps: Vec::new(),
        }
    }

    /// The oldest file format that holds everything this recipe uses.
    pub fn required_format(&self) -> u32 {
        let needs_v2 = std::iter::once(&self.input)
            .chain(&self.sources)
            .any(|s| !s.sheet.is_empty() || s.table.is_some());
        if needs_v2 { 2 } else { 1 }
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        if self.input.id == id {
            Some(&self.input)
        } else {
            self.sources.iter().find(|s| s.id == id)
        }
    }
}

/// Where a recipe's rows come from: a local data file (the format is
/// detected when not given), a sheet of a spreadsheet file, or a table of a
/// database connection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    /// Shown in the step list and used as the default column prefix in joins.
    pub name: String,
    pub path: String,
    /// `csv`, `tsv`, `parquet`, `json` or `jsonl`; empty to detect.
    #[serde(default)]
    pub format: String,
    /// The worksheet of a spreadsheet source (Excel, OpenDocument); empty
    /// for the first one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sheet: String,
    /// A table of a database connection. When set, `path` and `format` are
    /// not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableSource>,
}

/// A table or view of a connection profile, read through its connector
/// when the recipe runs (the connection must be open).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSource {
    pub connection_id: String,
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    /// A disabled step is kept in the recipe but skipped.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(flatten)]
    pub kind: StepKind,
}

fn yes() -> bool {
    true
}

/// What a step does. Serialised with an `op` tag, e.g.
/// `{"op": "filter", "match": "all", "conditions": [...]}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StepKind {
    /// Keep these columns, in this order.
    Select {
        columns: Vec<String>,
    },
    Remove {
        columns: Vec<String>,
    },
    Rename {
        renames: Vec<Rename>,
    },
    /// Change a column's type. With `on_error = null`, values that do not
    /// convert become NULL; with `fail`, the step fails on the first one.
    Cast {
        column: String,
        to: String,
        #[serde(default)]
        on_error: CastError,
    },
    Filter {
        #[serde(rename = "match", default)]
        combine: Combine,
        conditions: Vec<Condition>,
    },
    Sort {
        keys: Vec<SortKey>,
    },
    /// Remove duplicate rows. With columns, rows count as duplicates when
    /// those columns match, and the row that sorts first is kept.
    Distinct {
        #[serde(default)]
        columns: Vec<String>,
    },
    /// Replace missing (NULL) values.
    FillNull {
        columns: Vec<String>,
        #[serde(default)]
        with: Fill,
        #[serde(default)]
        value: String,
    },
    /// Remove rows with a missing value in any of the columns (all columns
    /// when none are given).
    DropNulls {
        #[serde(default)]
        columns: Vec<String>,
    },
    Text {
        column: String,
        #[serde(flatten)]
        transform: TextOp,
        /// Write to a new column instead of replacing `column`.
        #[serde(default)]
        new_column: String,
    },
    Date {
        column: String,
        part: DatePart,
        /// strftime/strptime pattern for `format` and `parse`.
        #[serde(default)]
        pattern: String,
        #[serde(default)]
        new_column: String,
    },
    /// Replace exact values in a column (for standardising spellings).
    ReplaceValues {
        column: String,
        mappings: Vec<Mapping>,
    },
    /// A new column from rules, like `CASE WHEN ... THEN ... ELSE ... END`.
    Conditional {
        name: String,
        rules: Vec<Rule>,
        #[serde(default)]
        otherwise: Option<String>,
        /// Optional type of the result, e.g. `INTEGER`; text when empty.
        #[serde(default)]
        result_type: String,
    },
    /// A new column from a DuckDB SQL expression over the row.
    Calculated {
        name: String,
        expression: String,
    },
    GroupBy {
        keys: Vec<String>,
        aggregations: Vec<Aggregation>,
    },
    Pivot {
        /// Its distinct values become column names.
        column: String,
        value: String,
        function: AggFunction,
        /// The columns kept as rows; empty means every other column.
        #[serde(default)]
        group_by: Vec<String>,
        /// Fixed list of values to turn into columns; empty means all.
        #[serde(default)]
        values: Vec<String>,
    },
    Unpivot {
        columns: Vec<String>,
        name_column: String,
        value_column: String,
    },
    /// Append the rows of other sources, matching columns by name.
    Union {
        sources: Vec<String>,
        #[serde(default)]
        distinct: bool,
    },
    Join {
        source: String,
        kind: JoinKind,
        #[serde(default)]
        on: Vec<JoinKey>,
        /// Prefix for the joined source's columns; empty keeps their names
        /// (DuckDB then renames clashes to `name_1`).
        #[serde(default)]
        prefix: String,
    },
    Window {
        name: String,
        function: WindowFunction,
        #[serde(default)]
        column: String,
        #[serde(default)]
        partition_by: Vec<String>,
        #[serde(default)]
        order_by: Vec<SortKey>,
        /// `n` for `ntile`, the offset for `lag` and `lead`.
        #[serde(default)]
        n: u32,
    },
    /// A query over the previous step, which it reads as `input`.
    Sql {
        query: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rename {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastError {
    #[default]
    Null,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Combine {
    #[default]
    All,
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    pub column: String,
    pub op: CompareOp,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Matches,
    IsNull,
    NotNull,
}

impl CompareOp {
    /// Operators that take no value.
    pub fn is_unary(self) -> bool {
        matches!(self, CompareOp::IsNull | CompareOp::NotNull)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SortKey {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    #[default]
    Value,
    Mean,
    Median,
    /// The most common value.
    Mode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "text_op", rename_all = "snake_case")]
pub enum TextOp {
    Trim,
    Upper,
    Lower,
    /// Collapse runs of whitespace to one space and trim.
    CollapseSpaces,
    Replace {
        find: String,
        #[serde(default)]
        with: String,
    },
    /// Replace every match of a regular expression.
    RegexReplace {
        pattern: String,
        #[serde(default)]
        with: String,
    },
    /// Characters from `start` (1-based), `length` of them (0 = to the end).
    Substring {
        start: u32,
        #[serde(default)]
        length: u32,
    },
    /// The `index`-th part (1-based) after splitting on `delimiter`.
    SplitPart {
        delimiter: String,
        index: u32,
    },
    /// Pad on the left to `length` with `fill`.
    PadLeft {
        length: u32,
        fill: String,
    },
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatePart {
    Year,
    Quarter,
    Month,
    Day,
    /// 0 = Sunday … 6 = Saturday, as DuckDB's `dayofweek`.
    Weekday,
    Hour,
    Minute,
    /// The date without the time.
    Date,
    StartOfMonth,
    StartOfYear,
    /// Text in `pattern` (strftime).
    Format,
    /// Parse text with `pattern` (strptime); NULL when it does not match.
    Parse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub column: String,
    pub op: CompareOp,
    #[serde(default)]
    pub value: String,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aggregation {
    pub function: AggFunction,
    /// Not needed for `count`.
    #[serde(default)]
    pub column: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggFunction {
    Count,
    CountDistinct,
    Sum,
    Avg,
    Min,
    Max,
    Median,
    First,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
    /// Rows of the input that have a match (no columns are added).
    Semi,
    /// Rows of the input that have no match.
    Anti,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinKey {
    /// Column of the input.
    pub left: String,
    /// Column of the joined source.
    pub right: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowFunction {
    RowNumber,
    Rank,
    DenseRank,
    PercentRank,
    Ntile,
    Lag,
    Lead,
    RunningSum,
    RunningAvg,
    RunningCount,
}

impl WindowFunction {
    pub fn needs_column(self) -> bool {
        matches!(
            self,
            WindowFunction::Lag
                | WindowFunction::Lead
                | WindowFunction::RunningSum
                | WindowFunction::RunningAvg
        )
    }
}
