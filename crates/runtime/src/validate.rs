//! Checks run before a pipeline is published or run: names, references,
//! cycles and policy bounds. Every problem is reported, not just the first.

use std::collections::{BTreeMap, BTreeSet};

use crate::pipeline::{ActivityKind, Condition, Pipeline};

/// The longest retry count and timeout accepted.
pub const MAX_RETRIES: u32 = 100;
pub const MAX_TIMEOUT_SECS: u64 = 7 * 24 * 3600;
/// The most items of a ForEach activity that may run at once.
pub const MAX_FOR_EACH_PARALLEL: u32 = 8;
/// The most items a ForEach activity goes through.
pub const MAX_FOR_EACH_ITEMS: usize = 1000;
/// The most times an Until activity runs its pipeline.
pub const MAX_UNTIL_ITERATIONS: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// The activity concerned; none for the pipeline as a whole.
    pub activity: Option<String>,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.activity {
            Some(a) => write!(f, "{a}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

pub fn validate(p: &Pipeline) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut pipeline = |message: String| {
        issues.push(Issue {
            activity: None,
            message,
        })
    };
    if p.id.trim().is_empty() {
        pipeline("the pipeline needs an id".into());
    }
    if p.name.trim().is_empty() {
        pipeline("the pipeline needs a name".into());
    }
    if p.max_parallel == 0 {
        pipeline("at least one activity must be allowed to run at a time".into());
    }
    if p.activities.is_empty() {
        pipeline("the pipeline has no activities".into());
    }

    let mut seen = BTreeSet::new();
    for a in &p.activities {
        let mut issue = |message: String| {
            issues.push(Issue {
                activity: Some(a.id.clone()),
                message,
            })
        };
        if a.id.trim().is_empty() {
            issue("an activity needs an id".into());
        } else if !seen.insert(a.id.as_str()) {
            issue("another activity has the same id".into());
        }
        if a.retry.count > MAX_RETRIES {
            issue(format!("at most {MAX_RETRIES} retries are allowed"));
        }
        if !(a.retry.backoff.is_finite() && a.retry.backoff >= 1.0) {
            issue("the retry backoff must be 1 or more".into());
        }
        match a.timeout_secs {
            Some(0) => issue("a timeout must be at least one second".into()),
            Some(t) if t > MAX_TIMEOUT_SECS => issue("a timeout must be at most seven days".into()),
            _ => {}
        }
        let mut deps = BTreeSet::new();
        for d in &a.depends_on {
            if d.activity == a.id {
                issue("an activity cannot depend on itself".into());
            } else if p.activity(&d.activity).is_none() {
                issue(format!(
                    "depends on \"{}\", which does not exist",
                    d.activity
                ));
            } else if !deps.insert(d.activity.as_str()) {
                issue(format!("depends on \"{}\" more than once", d.activity));
            } else if matches!(d.condition, Condition::True | Condition::False)
                && !matches!(
                    p.activity(&d.activity).map(|x| &x.kind),
                    Some(ActivityKind::If { .. })
                )
            {
                issue(format!(
                    "runs when \"{}\" is true or false, but that is not an If activity",
                    d.activity
                ));
            }
        }
        if let Some(e) = a.kind.pinned_mismatch() {
            issue(e);
        }
        match &a.kind {
            ActivityKind::Sql { sql, .. } if sql.trim().is_empty() => {
                issue("the SQL is empty".into())
            }
            ActivityKind::Copy {
                connection_id,
                sql,
                dest,
                format,
                ..
            } => {
                if sql.trim().is_empty() {
                    issue("the query is empty".into());
                }
                if dest.trim().is_empty() {
                    issue("choose a file to write".into());
                }
                if !matches!(format.as_str(), "csv" | "jsonl" | "parquet") {
                    issue(format!(
                        "\"{format}\" is not a file format (csv, jsonl or parquet)"
                    ));
                }
                if format == "parquet" && !connection_id.is_empty() {
                    issue(
                        "Parquet is available for copies on Local DuckDB; choose CSV or JSON Lines for a connection"
                            .into(),
                    );
                }
            }
            ActivityKind::RunRecipe {
                recipe_id,
                dest,
                format,
                ..
            } => {
                if recipe_id.trim().is_empty() {
                    issue("choose a recipe".into());
                }
                if dest.trim().is_empty() {
                    issue("choose a file to write".into());
                }
                if !matches!(format.as_str(), "csv" | "jsonl" | "parquet") {
                    issue(format!(
                        "\"{format}\" is not a file format (csv, jsonl or parquet)"
                    ));
                }
            }
            ActivityKind::WarehouseLoad {
                warehouse,
                schema,
                table,
                source,
                format,
                mode,
                watermark,
                keys,
                ..
            } => {
                if warehouse.trim().is_empty() {
                    issue("choose a warehouse".into());
                }
                if schema.trim().is_empty() || table.trim().is_empty() {
                    issue("name the table to load".into());
                }
                if source.trim().is_empty() {
                    issue("choose a file to load".into());
                }
                if !matches!(format.as_str(), "csv" | "jsonl" | "parquet") {
                    issue(format!(
                        "\"{format}\" is not a file format (csv, jsonl or parquet)"
                    ));
                }
                match mode.as_str() {
                    "replace" | "append" => {}
                    "incremental" if watermark.trim().is_empty() => {
                        issue("an incremental load needs its watermark column".into())
                    }
                    "incremental" => {}
                    "merge" if keys.iter().all(|k| k.trim().is_empty()) => {
                        issue("a merge load needs its key columns".into())
                    }
                    "merge" => {}
                    other => issue(format!(
                        "\"{other}\" is not a load mode (replace, append, incremental or merge)"
                    )),
                }
            }
            ActivityKind::DataQuality {
                asset, rule_ids, ..
            } => {
                if asset != asset.trim() {
                    issue("the table key has spaces around it".into());
                }
                if !asset.is_empty()
                    && !(asset.starts_with("warehouse:") || asset.starts_with("connection:"))
                {
                    issue("rules check warehouse or connection tables; choose one of those".into());
                }
                let mut seen = BTreeSet::new();
                for id in rule_ids {
                    if id.trim().is_empty() {
                        issue("a chosen rule has no id".into());
                    } else if !seen.insert(id.as_str()) {
                        issue(format!("the rule \"{id}\" is chosen more than once"));
                    }
                }
            }
            ActivityKind::Notebook {
                notebook,
                parameters,
                ..
            } => {
                if !notebook_path_ok(notebook) {
                    issue("choose a notebook of the project (notebooks/….ipynb)".into());
                }
                for name in parameters.keys() {
                    if name.trim().is_empty() {
                        issue("a parameter has no name".into());
                    }
                }
            }
            ActivityKind::Python {
                script,
                parameters,
                environment,
                ..
            }
            | ActivityKind::Spark {
                script,
                parameters,
                environment,
                ..
            } => {
                if !script_path_ok(script) {
                    issue("choose a Python script of the project (scripts/….py)".into());
                }
                if parameters.keys().any(|name| name.trim().is_empty()) {
                    issue("a parameter has no name".into());
                }
                if environment != environment.trim() {
                    issue("the environment name has spaces around it".into());
                }
            }
            ActivityKind::ExecutePipeline {
                pipeline_id,
                parameters,
                ..
            } => child_issues(p, pipeline_id, parameters, &mut issue),
            ActivityKind::ForEach {
                items,
                pipeline_id,
                item_variable,
                parameters,
                parallel,
                ..
            } => {
                child_issues(p, pipeline_id, parameters, &mut issue);
                if items.trim().is_empty() {
                    issue("choose the list to go through".into());
                } else {
                    reference_issues(p, &a.id, items, "goes through", &mut issue);
                }
                if item_variable.trim().is_empty() {
                    issue("choose the variable that holds each item".into());
                } else if parameters.contains_key(item_variable) {
                    issue(format!(
                        "\"{item_variable}\" holds the item, so it cannot also be given a value"
                    ));
                }
                if !(1..=MAX_FOR_EACH_PARALLEL).contains(parallel) {
                    issue(format!(
                        "between 1 and {MAX_FOR_EACH_PARALLEL} items may run at once"
                    ));
                }
            }
            ActivityKind::Until {
                pipeline_id,
                parameters,
                reference,
                op,
                value,
                max_iterations,
                delay_secs,
                ..
            } => {
                child_issues(p, pipeline_id, parameters, &mut issue);
                // The reference names the child run, checked when it ends.
                if let Err(e) = crate::condition::parse_reference(reference) {
                    issue(e);
                }
                op_issues(*op, value, &mut issue);
                if !(1..=MAX_UNTIL_ITERATIONS).contains(max_iterations) {
                    issue(format!(
                        "a loop runs between 1 and {MAX_UNTIL_ITERATIONS} times"
                    ));
                }
                if *delay_secs > MAX_TIMEOUT_SECS {
                    issue("the wait between runs must be at most seven days".into());
                }
            }
            ActivityKind::If {
                reference,
                op,
                value,
            } => {
                reference_issues(p, &a.id, reference, "tests", &mut issue);
                op_issues(*op, value, &mut issue);
            }
            ActivityKind::Wait { seconds } if *seconds > MAX_TIMEOUT_SECS => {
                issue("a wait must be at most seven days".into())
            }
            ActivityKind::SetVariable { variable, .. } if !p.variables.contains_key(variable) => {
                issue(format!("there is no variable \"{variable}\""))
            }
            _ => {}
        }
    }

    if let Some(cycle) = find_cycle(p) {
        issues.push(Issue {
            activity: Some(cycle[0].clone()),
            message: format!("the dependencies form a loop: {}", cycle.join(" → ")),
        });
    }
    issues
}

/// The checks shared by activities that run another pipeline.
fn child_issues(
    p: &Pipeline,
    pipeline_id: &str,
    parameters: &serde_json::Map<String, serde_json::Value>,
    issue: &mut impl FnMut(String),
) {
    if pipeline_id.trim().is_empty() {
        issue("choose a pipeline to run".into());
    } else if pipeline_id == p.id {
        issue("a pipeline cannot run itself".into());
    }
    if parameters.keys().any(|name| name.trim().is_empty()) {
        issue("a parameter has no name".into());
    }
}

/// A reference to a value of this run, read by activity `id`.
fn reference_issues(
    p: &Pipeline,
    id: &str,
    reference: &str,
    verb: &str,
    issue: &mut impl FnMut(String),
) {
    match crate::condition::parse_reference(reference) {
        Err(e) => issue(e),
        Ok(crate::condition::Reference::Variable { name, .. }) => {
            if !p.variables.contains_key(name) {
                issue(format!("there is no variable \"{name}\""));
            }
        }
        Ok(crate::condition::Reference::Output { activity, .. }) => {
            if !upstream(p, id).contains(activity) {
                issue(format!(
                    "{verb} the output of \"{activity}\", which this activity does not depend on"
                ));
            }
        }
    }
}

fn op_issues(
    op: crate::condition::CompareOp,
    value: &serde_json::Value,
    issue: &mut impl FnMut(String),
) {
    use crate::condition::CompareOp as Op;
    if matches!(op, Op::Empty | Op::NotEmpty) && !value.is_null() {
        issue("\"is empty\" and \"is not empty\" take no value".into());
    }
}

/// The activities `id` depends on, directly or through others.
fn upstream<'a>(p: &'a Pipeline, id: &str) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut todo: Vec<&str> = p
        .activity(id)
        .map(|a| a.depends_on.iter().map(|d| d.activity.as_str()).collect())
        .unwrap_or_default();
    while let Some(next) = todo.pop() {
        if let Some(a) = p.activities.iter().find(|a| a.id == next)
            && seen.insert(a.id.as_str())
        {
            todo.extend(a.depends_on.iter().map(|d| d.activity.as_str()));
        }
    }
    seen
}

/// A project-relative notebook path: `notebooks/…/name.ipynb`, plain
/// names only (no `..`, roots or drive prefixes), outside the history folder.
pub fn notebook_path_ok(rel: &str) -> bool {
    let p = std::path::Path::new(rel);
    p.extension().is_some_and(|e| e == "ipynb")
        && p.components().next() == Some(std::path::Component::Normal("notebooks".as_ref()))
        && p.components().count() > 1
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        && !p.components().any(|c| c.as_os_str() == ".history")
        && !rel.contains('\\')
}

/// A project-relative Python script path: `scripts/…/name.py`, plain
/// names only (no `..`, roots or drive prefixes).
pub fn script_path_ok(rel: &str) -> bool {
    let p = std::path::Path::new(rel);
    p.extension().is_some_and(|e| e == "py")
        && p.components().next() == Some(std::path::Component::Normal("scripts".as_ref()))
        && p.components().count() > 1
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        && !rel.contains('\\')
}

/// A dependency loop, as the activity ids along it (first repeated last).
fn find_cycle(p: &Pipeline) -> Option<Vec<String>> {
    let deps: BTreeMap<&str, Vec<&str>> = p
        .activities
        .iter()
        .map(|a| {
            (
                a.id.as_str(),
                a.depends_on
                    .iter()
                    .map(|d| d.activity.as_str())
                    // Self-dependencies are reported on their own.
                    .filter(|d| *d != a.id && p.activity(d).is_some())
                    .collect(),
            )
        })
        .collect();
    // 0: unvisited, 1: on the current path, 2: done.
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut path: Vec<&str> = Vec::new();
    fn visit<'a>(
        n: &'a str,
        deps: &BTreeMap<&'a str, Vec<&'a str>>,
        state: &mut BTreeMap<&'a str, u8>,
        path: &mut Vec<&'a str>,
    ) -> Option<Vec<String>> {
        match state.get(n).copied().unwrap_or(0) {
            2 => return None,
            1 => {
                let start = path.iter().position(|x| *x == n).unwrap_or(0);
                let mut cycle: Vec<String> =
                    path[start..].iter().map(|s| (*s).to_string()).collect();
                cycle.push(n.to_string());
                return Some(cycle);
            }
            _ => {}
        }
        state.insert(n, 1);
        path.push(n);
        for d in deps.get(n).map(Vec::as_slice).unwrap_or_default() {
            if let Some(c) = visit(d, deps, state, path) {
                return Some(c);
            }
        }
        path.pop();
        state.insert(n, 2);
        None
    }
    for n in deps.keys() {
        if let Some(c) = visit(n, &deps, &mut state, &mut path) {
            return Some(c);
        }
    }
    None
}
