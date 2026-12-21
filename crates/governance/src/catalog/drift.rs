//! Schema drift: how an asset's columns changed between two scans.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::model::Column;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum ColumnChange {
    Added {
        column: String,
        data_type: String,
    },
    Removed {
        column: String,
        data_type: String,
    },
    TypeChanged {
        column: String,
        from: String,
        to: String,
    },
    NullabilityChanged {
        column: String,
        nullable: bool,
    },
    /// Same columns in another order (matters for positional readers).
    Reordered,
}

impl ColumnChange {
    /// One line for people.
    pub fn describe(&self) -> String {
        match self {
            ColumnChange::Added { column, data_type } => format!("{column} added ({data_type})"),
            ColumnChange::Removed { column, data_type } => {
                format!("{column} removed (was {data_type})")
            }
            ColumnChange::TypeChanged { column, from, to } => {
                format!("{column} changed from {from} to {to}")
            }
            ColumnChange::NullabilityChanged { column, nullable } => {
                if *nullable {
                    format!("{column} now allows NULL")
                } else {
                    format!("{column} no longer allows NULL")
                }
            }
            ColumnChange::Reordered => "columns reordered".to_string(),
        }
    }
}

/// What changed from `before` to `after`. Column names are compared
/// exactly; type names ignoring case and surrounding space.
pub fn diff(before: &[Column], after: &[Column]) -> Vec<ColumnChange> {
    let mut out = Vec::new();
    for b in before {
        match after.iter().find(|a| a.name == b.name) {
            None => out.push(ColumnChange::Removed {
                column: b.name.clone(),
                data_type: b.data_type.clone(),
            }),
            Some(a) => {
                if !same_type(&a.data_type, &b.data_type) {
                    out.push(ColumnChange::TypeChanged {
                        column: b.name.clone(),
                        from: b.data_type.clone(),
                        to: a.data_type.clone(),
                    });
                }
                if let (Some(x), Some(y)) = (b.nullable, a.nullable)
                    && x != y
                {
                    out.push(ColumnChange::NullabilityChanged {
                        column: b.name.clone(),
                        nullable: y,
                    });
                }
            }
        }
    }
    for a in after {
        if !before.iter().any(|b| b.name == a.name) {
            out.push(ColumnChange::Added {
                column: a.name.clone(),
                data_type: a.data_type.clone(),
            });
        }
    }
    if out.is_empty() {
        let names = |cols: &[Column]| cols.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        if names(before) != names(after) {
            out.push(ColumnChange::Reordered);
        }
    }
    out
}

fn same_type(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// A digest of the shape of `columns` (names, types, nullability, order),
/// to tell quickly whether anything changed.
pub fn fingerprint(columns: &[Column]) -> String {
    let mut h = Sha256::new();
    for c in columns {
        h.update(c.name.as_bytes());
        h.update([0]);
        h.update(c.data_type.trim().to_ascii_lowercase().as_bytes());
        h.update([0]);
        h.update(match c.nullable {
            None => b"?",
            Some(true) => b"y",
            Some(false) => b"n",
        });
        h.update([1]);
    }
    hex::encode(&h.finalize()[..16])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: &str, nullable: Option<bool>) -> Column {
        Column {
            nullable,
            ..Column::new(name, ty)
        }
    }

    #[test]
    fn changes_are_listed_in_a_stable_order() {
        let before = vec![
            col("id", "INTEGER", Some(false)),
            col("email", "VARCHAR", Some(true)),
            col("score", "INTEGER", Some(true)),
        ];
        let after = vec![
            col("id", "integer", Some(false)),
            col("score", "DOUBLE", Some(false)),
            col("country", "VARCHAR", None),
        ];
        let d = diff(&before, &after);
        let lines: Vec<String> = d.iter().map(ColumnChange::describe).collect();
        assert_eq!(
            lines,
            vec![
                "email removed (was VARCHAR)",
                "score changed from INTEGER to DOUBLE",
                "score no longer allows NULL",
                "country added (VARCHAR)",
            ]
        );
        assert_ne!(fingerprint(&before), fingerprint(&after));
        // Type case is not a change.
        assert!(diff(&before[..1], &after[..1]).is_empty());
        assert_eq!(fingerprint(&before[..1]), fingerprint(&after[..1]));
    }

    #[test]
    fn a_reorder_alone_is_reported_and_unknown_nullability_is_not_a_change() {
        let a = vec![col("a", "INT", None), col("b", "INT", Some(true))];
        let b = vec![col("b", "INT", None), col("a", "INT", Some(false))];
        assert_eq!(diff(&a, &b), vec![ColumnChange::Reordered]);
        assert!(diff(&a, &a).is_empty());
    }
}
