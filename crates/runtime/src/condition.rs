//! The test of an If activity: one comparison between a value of the run
//! (a variable, or part of an earlier activity's output) and a constant.
//! There is no expression language and nothing is executed: a reference
//! is a dotted path, and the operators are fixed.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How the referenced value is compared with `value`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    #[default]
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    /// A text contains the text `value`, or a list contains `value`.
    Contains,
    /// Missing, null, "", [] or {}. `value` is not used.
    Empty,
    NotEmpty,
}

impl CompareOp {
    pub fn token(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::Gt => "gt",
            Self::Ge => "ge",
            Self::Lt => "lt",
            Self::Le => "le",
            Self::Contains => "contains",
            Self::Empty => "empty",
            Self::NotEmpty => "not_empty",
        }
    }
}

/// What a reference names, once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference<'a> {
    /// `variables.<name>[.<path>…]`
    Variable { name: &'a str, path: Vec<&'a str> },
    /// `activities.<id>.output[.<path>…]`
    Output {
        activity: &'a str,
        path: Vec<&'a str>,
    },
}

/// Parse a reference, or say what is wrong with it.
pub fn parse_reference(text: &str) -> Result<Reference<'_>, String> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.iter().any(|p| p.is_empty() || p.trim() != *p) {
        return Err(format!(
            "\"{text}\" is not a reference: use variables.<name> or activities.<id>.output"
        ));
    }
    match parts.as_slice() {
        ["variables", name, rest @ ..] => Ok(Reference::Variable {
            name,
            path: rest.to_vec(),
        }),
        ["activities", id, "output", rest @ ..] => Ok(Reference::Output {
            activity: id,
            path: rest.to_vec(),
        }),
        _ => Err(format!(
            "\"{text}\" is not a reference: use variables.<name> or activities.<id>.output"
        )),
    }
}

fn walk<'v>(mut v: &'v Value, path: &[&str]) -> Option<&'v Value> {
    for p in path {
        v = match v {
            Value::Object(m) => m.get(*p)?,
            Value::Array(a) => a.get(p.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(v)
}

/// The referenced value; `None` when the path leads nowhere.
pub fn resolve<'v>(
    reference: &Reference<'_>,
    variables: &'v BTreeMap<String, Value>,
    outputs: &'v BTreeMap<String, Value>,
) -> Option<&'v Value> {
    match reference {
        Reference::Variable { name, path } => walk(variables.get(*name)?, path),
        Reference::Output { activity, path } => walk(outputs.get(*activity)?, path),
    }
}

fn is_empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Object(m)) => m.is_empty(),
        Some(_) => false,
    }
}

fn order(a: &Value, b: &Value) -> Result<Ordering, String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            );
            x.partial_cmp(&y)
                .ok_or_else(|| "the numbers cannot be compared".to_string())
        }
        (Value::String(x), Value::String(y)) => Ok(x.cmp(y)),
        _ => Err(format!(
            "{} and {} cannot be ordered: compare two numbers or two texts",
            kind_of(a),
            kind_of(b)
        )),
    }
}

/// What kind of value `v` is, in words.
pub fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "nothing",
        Value::Bool(_) => "true/false",
        Value::Number(_) => "a number",
        Value::String(_) => "a text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// Compare. `left` is `None` when the reference leads nowhere: only Empty,
/// NotEmpty and Ne are then decided; the others are an error, so a typo
/// fails the run instead of silently taking a branch.
pub fn compare(left: Option<&Value>, op: CompareOp, right: &Value) -> Result<bool, String> {
    match op {
        CompareOp::Empty => return Ok(is_empty(left)),
        CompareOp::NotEmpty => return Ok(!is_empty(left)),
        _ => {}
    }
    let Some(left) = left else {
        return match op {
            CompareOp::Ne => Ok(true),
            _ => Err("the reference has no value in this run".into()),
        };
    };
    Ok(match op {
        CompareOp::Eq => equal(left, right),
        CompareOp::Ne => !equal(left, right),
        CompareOp::Gt => order(left, right)? == Ordering::Greater,
        CompareOp::Ge => order(left, right)? != Ordering::Less,
        CompareOp::Lt => order(left, right)? == Ordering::Less,
        CompareOp::Le => order(left, right)? != Ordering::Greater,
        CompareOp::Contains => match (left, right) {
            (Value::String(s), Value::String(t)) => s.contains(t.as_str()),
            (Value::Array(items), v) => items.iter().any(|i| equal(i, v)),
            _ => {
                return Err(format!(
                    "{} cannot contain {}: use a text and a text, or a list",
                    kind_of(left),
                    kind_of(right)
                ));
            }
        },
        CompareOp::Empty => is_empty(Some(left)),
        CompareOp::NotEmpty => !is_empty(Some(left)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn references_are_dotted_paths_of_two_kinds() {
        assert_eq!(
            parse_reference("variables.day").expect("ok"),
            Reference::Variable {
                name: "day",
                path: vec![]
            }
        );
        assert_eq!(
            parse_reference("activities.copy.output.rows").expect("ok"),
            Reference::Output {
                activity: "copy",
                path: vec!["rows"]
            }
        );
        for bad in [
            "",
            "day",
            "variables",
            "variables..x",
            "activities.copy",
            "activities.copy.result",
            "variables. day",
            "env.HOME",
        ] {
            assert!(parse_reference(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn comparisons() {
        let vars = BTreeMap::from([("n".to_string(), json!(3))]);
        let outs = BTreeMap::from([(
            "copy".to_string(),
            json!({"rows": 12, "path": "/out/a.csv", "tags": ["x", "y"], "list": [{"v": 1}]}),
        )]);
        let get = |r: &str| resolve(&parse_reference(r).expect("ref"), &vars, &outs).cloned();
        let t = |r: &str, op, v: Value| compare(get(r).as_ref(), op, &v);
        assert_eq!(t("variables.n", CompareOp::Eq, json!(3.0)), Ok(true));
        assert_eq!(t("variables.n", CompareOp::Gt, json!(2)), Ok(true));
        assert_eq!(t("variables.n", CompareOp::Le, json!(2)), Ok(false));
        assert_eq!(
            t("activities.copy.output.rows", CompareOp::Ge, json!(12)),
            Ok(true)
        );
        assert_eq!(
            t(
                "activities.copy.output.path",
                CompareOp::Contains,
                json!(".csv")
            ),
            Ok(true)
        );
        assert_eq!(
            t(
                "activities.copy.output.tags",
                CompareOp::Contains,
                json!("y")
            ),
            Ok(true)
        );
        assert_eq!(
            t("activities.copy.output.list.0.v", CompareOp::Eq, json!(1)),
            Ok(true)
        );
        assert_eq!(
            t(
                "activities.copy.output.missing",
                CompareOp::Empty,
                Value::Null
            ),
            Ok(true)
        );
        assert_eq!(
            t(
                "activities.copy.output.tags",
                CompareOp::NotEmpty,
                Value::Null
            ),
            Ok(true)
        );
        assert_eq!(
            t("activities.other.output", CompareOp::Ne, json!(1)),
            Ok(true)
        );
        assert!(t("activities.other.output", CompareOp::Eq, json!(1)).is_err());
        assert!(t("variables.n", CompareOp::Gt, json!("2")).is_err());
        assert!(t("variables.n", CompareOp::Contains, json!(3)).is_err());
    }
}
