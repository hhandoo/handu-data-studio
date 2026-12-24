//! Portable column types and their spelling in each dialect.
//!
//! A column type is either one of the portable names below (case-insensitive,
//! with optional arguments) or a dialect-specific type, which is passed
//! through unchanged after a syntax check so it cannot carry other SQL.
//!
//! | Portable | SQLite | PostgreSQL | MySQL | DuckDB |
//! | --- | --- | --- | --- | --- |
//! | `integer` | INTEGER | INTEGER | INT | INTEGER |
//! | `bigint` | INTEGER | BIGINT | BIGINT | BIGINT |
//! | `smallint` | INTEGER | SMALLINT | SMALLINT | SMALLINT |
//! | `decimal(p,s)` | NUMERIC(p,s) | NUMERIC(p,s) | DECIMAL(p,s) | DECIMAL(p,s) |
//! | `real` | REAL | REAL | FLOAT | REAL |
//! | `double` | REAL | DOUBLE PRECISION | DOUBLE | DOUBLE |
//! | `varchar(n)` | VARCHAR(n) | VARCHAR(n) | VARCHAR(n), 255 if omitted | VARCHAR |
//! | `char(n)` | CHAR(n) | CHAR(n) | CHAR(n) | VARCHAR |
//! | `text` | TEXT | TEXT | TEXT | VARCHAR |
//! | `boolean` | BOOLEAN | BOOLEAN | BOOLEAN | BOOLEAN |
//! | `date` | DATE | DATE | DATE | DATE |
//! | `time` | TIME | TIME | TIME | TIME |
//! | `timestamp` | TIMESTAMP | TIMESTAMP | DATETIME | TIMESTAMP |
//! | `timestamptz` | TIMESTAMP | TIMESTAMPTZ | TIMESTAMP | TIMESTAMPTZ |
//! | `uuid` | TEXT | UUID | CHAR(36) | UUID |
//! | `json` | TEXT | JSONB | JSON | JSON |
//! | `blob` | BLOB | BYTEA | BLOB | BLOB |

use crate::model::Dialect;

/// Broad family of a type, used to warn about mismatched key columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeFamily {
    Integer,
    Decimal,
    Float,
    Text,
    Boolean,
    Temporal,
    Binary,
    Uuid,
    Json,
    Other,
}

/// `(name, args)` with the name lower-cased and whitespace collapsed:
/// `"Character Varying(20)"` → `("character varying", Some("20"))`.
pub fn split_type(data_type: &str) -> (String, Option<String>) {
    let t = data_type.trim();
    let (name, args) = match t.find('(') {
        Some(i) => {
            let rest = &t[i + 1..];
            let args = rest.strip_suffix(')').unwrap_or(rest);
            (
                &t[..i],
                Some(args.split(',').map(str::trim).collect::<Vec<_>>().join(",")),
            )
        }
        None => (t, None),
    };
    let name = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    (name, args)
}

/// Words that start a clause of a column definition or of `ALTER COLUMN …
/// TYPE` rather than name a type: a type such as `geometry USING other`
/// would fill the column from another one when it is changed (security scan
/// C103).
const CLAUSE_WORDS: [&str; 33] = [
    "add",
    "after",
    "alter",
    "always",
    "as",
    "auto_increment",
    "autoincrement",
    "cascade",
    "check",
    "collate",
    "comment",
    "constraint",
    "default",
    "drop",
    "first",
    "foreign",
    "generated",
    "identity",
    "index",
    "key",
    "not",
    "null",
    "on",
    "primary",
    "references",
    "restrict",
    "set",
    "stored",
    "unique",
    "using",
    "virtual",
    "visible",
    "invisible",
];

/// Whether `data_type` is safe to paste into DDL: a name made of letters,
/// digits, underscores and spaces (none of them a clause word such as
/// `USING` or `DEFAULT`), optional numeric arguments, optional `[]`.
pub fn is_valid_type(data_type: &str) -> bool {
    let t = data_type.trim();
    if t.is_empty() || t.len() > 80 {
        return false;
    }
    let t = t.strip_suffix("[]").unwrap_or(t);
    let (name, args) = match t.find('(') {
        Some(i) => match t[i + 1..].strip_suffix(')') {
            Some(a) => (&t[..i], Some(a)),
            None => return false,
        },
        None => (t, None),
    };
    let name = name.trim();
    let name_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ' ')
        && !name
            .split_whitespace()
            .any(|w| CLAUSE_WORDS.contains(&w.to_ascii_lowercase().as_str()));
    let args_ok = args.is_none_or(|a| {
        !a.trim().is_empty()
            && a.chars()
                .all(|c| c.is_ascii_digit() || c == ',' || c == ' ')
    });
    name_ok && args_ok
}

pub fn family(data_type: &str) -> TypeFamily {
    let (name, _) = split_type(data_type);
    match name.as_str() {
        "integer" | "int" | "int2" | "int4" | "int8" | "bigint" | "smallint" | "tinyint"
        | "mediumint" | "serial" | "bigserial" | "smallserial" | "hugeint" | "ubigint"
        | "uinteger" | "usmallint" | "utinyint" => TypeFamily::Integer,
        "decimal" | "numeric" | "number" | "money" => TypeFamily::Decimal,
        "real" | "float" | "float4" | "float8" | "double" | "double precision" => TypeFamily::Float,
        "varchar" | "char" | "character" | "character varying" | "text" | "string" | "nvarchar"
        | "nchar" | "clob" | "tinytext" | "mediumtext" | "longtext" | "bpchar" | "name" => {
            TypeFamily::Text
        }
        "boolean" | "bool" | "bit" => TypeFamily::Boolean,
        "date"
        | "time"
        | "timestamp"
        | "timestamptz"
        | "datetime"
        | "interval"
        | "timestamp with time zone"
        | "timestamp without time zone"
        | "time with time zone"
        | "time without time zone"
        | "year" => TypeFamily::Temporal,
        "blob" | "bytea" | "binary" | "varbinary" | "longblob" | "mediumblob" | "tinyblob" => {
            TypeFamily::Binary
        }
        "uuid" => TypeFamily::Uuid,
        "json" | "jsonb" => TypeFamily::Json,
        _ => TypeFamily::Other,
    }
}

/// Whether a foreign key column of type `a` can reference a key of type `b`.
pub fn compatible(a: &str, b: &str) -> bool {
    let (fa, fb) = (family(a), family(b));
    fa == fb || fa == TypeFamily::Other || fb == TypeFamily::Other
}

/// The type as written in `dialect`'s DDL. Unknown types pass through as
/// written (they must satisfy [`is_valid_type`]).
pub fn render(data_type: &str, dialect: Dialect) -> String {
    use Dialect::*;
    let (name, args) = split_type(data_type);
    let with = |base: &str| match &args {
        Some(a) => format!("{base}({a})"),
        None => base.to_string(),
    };
    match (name.as_str(), dialect) {
        ("integer" | "int", Mysql) => "INT".into(),
        ("integer" | "int", _) => "INTEGER".into(),
        ("bigint", Sqlite) => "INTEGER".into(),
        ("bigint", _) => "BIGINT".into(),
        ("smallint", Sqlite) => "INTEGER".into(),
        ("smallint", _) => "SMALLINT".into(),
        ("decimal" | "numeric", Sqlite | Postgres) => with("NUMERIC"),
        ("decimal" | "numeric", _) => with("DECIMAL"),
        ("real" | "float", Mysql) => "FLOAT".into(),
        ("real" | "float", _) => "REAL".into(),
        ("double", Sqlite) => "REAL".into(),
        ("double", Postgres) => "DOUBLE PRECISION".into(),
        ("double", _) => "DOUBLE".into(),
        ("varchar" | "string", Duckdb) => "VARCHAR".into(),
        ("varchar" | "string", Mysql) if args.is_none() => "VARCHAR(255)".into(),
        ("varchar" | "string", _) => with("VARCHAR"),
        ("char", Duckdb) => "VARCHAR".into(),
        ("char", _) => with("CHAR"),
        ("text", Duckdb) => "VARCHAR".into(),
        ("text", _) => "TEXT".into(),
        ("boolean" | "bool", _) => "BOOLEAN".into(),
        ("date", _) => "DATE".into(),
        ("time", _) => "TIME".into(),
        ("timestamp", Mysql) => "DATETIME".into(),
        ("timestamp", _) => "TIMESTAMP".into(),
        ("timestamptz", Postgres | Duckdb) => "TIMESTAMPTZ".into(),
        ("timestamptz", _) => "TIMESTAMP".into(),
        ("uuid", Sqlite) => "TEXT".into(),
        ("uuid", Mysql) => "CHAR(36)".into(),
        ("uuid", _) => "UUID".into(),
        ("json", Sqlite) => "TEXT".into(),
        ("json", Postgres) => "JSONB".into(),
        ("json", _) => "JSON".into(),
        ("blob", Postgres) => "BYTEA".into(),
        ("blob", _) => "BLOB".into(),
        _ => data_type.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_type_syntax() {
        for ok in [
            "integer",
            "varchar(20)",
            "decimal(10, 2)",
            "character varying(5)",
            "int[]",
            "TIMESTAMP WITH TIME ZONE",
        ] {
            assert!(is_valid_type(ok), "{ok}");
        }
        for bad in [
            "",
            "int; DROP TABLE x",
            "varchar(",
            "text)",
            "x(abc)",
            "1int",
            "int -- c",
            "geometry using name",
            "integer DEFAULT 5",
            "text not null",
            "integer primary key",
            "varchar collate nocase",
        ] {
            assert!(!is_valid_type(bad), "{bad}");
        }
        for ok in [
            "double precision",
            "timestamp with time zone",
            "time without time zone",
            "int unsigned",
            "interval day to second",
            "bit varying(8)",
        ] {
            assert!(is_valid_type(ok), "{ok}");
        }
    }

    #[test]
    fn renders_per_dialect() {
        assert_eq!(render("varchar", Dialect::Mysql), "VARCHAR(255)");
        assert_eq!(render("varchar(20)", Dialect::Postgres), "VARCHAR(20)");
        assert_eq!(render("decimal(10, 2)", Dialect::Mysql), "DECIMAL(10,2)");
        assert_eq!(render("json", Dialect::Postgres), "JSONB");
        assert_eq!(render("timestamp", Dialect::Mysql), "DATETIME");
        assert_eq!(render("uuid", Dialect::Sqlite), "TEXT");
        assert_eq!(
            render("character varying(9)", Dialect::Postgres),
            "character varying(9)"
        );
    }

    #[test]
    fn families_drive_compatibility() {
        assert!(compatible("integer", "BIGINT"));
        assert!(compatible("int(11)", "integer"));
        assert!(!compatible("text", "integer"));
        assert!(
            compatible("geometry", "integer"),
            "unknown types are not flagged"
        );
    }
}
