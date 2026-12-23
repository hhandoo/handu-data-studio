//! The pipeline document: activities, the dependencies between them, and
//! their retry and timeout policies. Pipelines are JSON (`format: 1`); a
//! published pipeline is an immutable snapshot of this document
//! ([`crate::store::Snapshot`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The newest pipeline format this build reads.
pub const PIPELINE_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    pub format: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Run variables and their starting values. `set_variable` activities
    /// change them during a run.
    #[serde(default)]
    pub variables: BTreeMap<String, serde_json::Value>,
    /// How many activities may run at once (at least 1).
    #[serde(default = "default_parallelism")]
    pub max_parallel: u32,
    pub activities: Vec<Activity>,
    /// Where the canvas draws each activity, by id. Not part of what runs:
    /// it is left out of the content hash, so moving a box does not make a
    /// new published version.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<String, Position>,
    /// The Git commit this copy was read from, when a schedule pins it to
    /// one (ADR-0049). Empty for a pipeline read from the working folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_commit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

fn default_parallelism() -> u32 {
    4
}

impl Pipeline {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            format: PIPELINE_FORMAT_VERSION,
            id: id.into(),
            name: name.into(),
            description: String::new(),
            variables: BTreeMap::new(),
            max_parallel: default_parallelism(),
            activities: Vec::new(),
            layout: BTreeMap::new(),
            source_commit: String::new(),
        }
    }

    /// Whether the document carries anything only a schedule sets when it
    /// pins its inputs (ADR-0037): an embedded child pipeline, a recipe
    /// digest, a notebook or script fingerprint, or a source commit.
    pub fn has_pins(&self) -> bool {
        !self.source_commit.is_empty()
            || self.activities.iter().any(|a| match &a.kind {
                ActivityKind::RunRecipe { recipe_sha256, .. } => !recipe_sha256.is_empty(),
                ActivityKind::Notebook {
                    notebook_fingerprint,
                    ..
                } => !notebook_fingerprint.is_empty(),
                ActivityKind::Python {
                    script_fingerprint,
                    ..
                }
                | ActivityKind::Spark {
                    script_fingerprint,
                    ..
                } => !script_fingerprint.is_empty(),
                kind => kind.pinned_child().is_some(),
            })
    }

    /// Drop everything only a schedule may set (see [`Pipeline::has_pins`]).
    /// A pipeline read from the working folder, or sent by the editor, is
    /// cleared this way, so a shared file cannot bring an embedded child
    /// that runs in place of the reviewed child file (F4).
    pub fn clear_pins(&mut self) {
        self.source_commit.clear();
        for a in &mut self.activities {
            match &mut a.kind {
                ActivityKind::RunRecipe { recipe_sha256, .. } => recipe_sha256.clear(),
                ActivityKind::Notebook {
                    notebook_fingerprint,
                    ..
                } => notebook_fingerprint.clear(),
                ActivityKind::Python {
                    script_fingerprint,
                    ..
                }
                | ActivityKind::Spark {
                    script_fingerprint,
                    ..
                } => script_fingerprint.clear(),
                kind => {
                    if let Some((_, copy)) = kind.pinned_child_mut() {
                        *copy = None;
                    }
                }
            }
        }
    }

    pub fn activity(&self, id: &str) -> Option<&Activity> {
        self.activities.iter().find(|a| a.id == id)
    }

    /// Parse a pipeline document, refusing formats newer than this build.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let p: Self =
            serde_json::from_str(json).map_err(|e| format!("the pipeline is not valid: {e}"))?;
        if p.format > PIPELINE_FORMAT_VERSION {
            return Err(format!(
                "the pipeline uses format {}, newer than this version reads ({PIPELINE_FORMAT_VERSION})",
                p.format
            ));
        }
        Ok(p)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: ActivityKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<Dependency>,
    #[serde(default, skip_serializing_if = "RetryPolicy::is_none")]
    pub retry: RetryPolicy,
    /// Seconds an attempt may take; none means no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// A disabled activity does not run and counts as succeeded for the
    /// activities that depend on it.
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

impl Activity {
    pub fn new(id: impl Into<String>, kind: ActivityKind) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind,
            depends_on: Vec::new(),
            retry: RetryPolicy::default(),
            timeout_secs: None,
            enabled: true,
        }
    }

    pub fn after(mut self, activity: &str, condition: Condition) -> Self {
        self.depends_on.push(Dependency {
            activity: activity.into(),
            condition,
        });
        self
    }
}

/// What an activity does. `sql`, `copy`, `run_recipe`, `warehouse_load`,
/// `data_quality`, `notebook` and `python` are carried out by the host ([`crate::exec::ActivityHost`]), which owns
/// connections, sessions and warehouses; `if`, `execute_pipeline`, `for_each`, `until`, `wait`, `set_variable` and `fail` are carried out by the
/// executor itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActivityKind {
    /// Run a script on a connection profile (or on Local DuckDB when
    /// `connection_id` is empty).
    Sql {
        #[serde(default)]
        connection_id: String,
        #[serde(default)]
        database: String,
        sql: String,
    },
    /// Write the result of one query to a file (CSV or JSON Lines; Parquet
    /// for Local DuckDB). An existing file is replaced only with `overwrite`.
    Copy {
        #[serde(default)]
        connection_id: String,
        #[serde(default)]
        database: String,
        sql: String,
        dest: String,
        format: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Run a Data Preparation recipe of the project to a file.
    RunRecipe {
        recipe_id: String,
        dest: String,
        format: String,
        #[serde(default)]
        overwrite: bool,
        /// SHA-256 of the recipe file when a schedule pinned this pipeline:
        /// the run refuses a recipe that changed since (for example by a
        /// Git pull), so an unattended run never does what nobody saved.
        /// Empty when the pipeline runs from the editor.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        recipe_sha256: String,
    },
    /// Load a local file into a table of a warehouse, as the Warehouse
    /// view's Load does: replace, append, incremental (by a watermark
    /// column) or merge (by key columns).
    WarehouseLoad {
        warehouse: String,
        #[serde(default = "main_schema")]
        schema: String,
        table: String,
        /// A local file or glob (CSV, JSON Lines or Parquet).
        source: String,
        format: String,
        /// `replace`, `append`, `incremental` or `merge`.
        #[serde(default = "replace_mode")]
        mode: String,
        /// Incremental loads: the column that only grows.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        watermark: String,
        /// Merge loads: the columns that identify a row.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<String>,
        /// Merge loads: delete rows whose key is not in the file.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        delete_missing: bool,
    },
    /// Check the project's data-quality rules and record the results, as
    /// the Quality view does. Fails when a rule fails (or warns, with
    /// `fail_on: warning`), cannot be checked, or was skipped.
    DataQuality {
        /// The catalogue key of one table; empty for every table with rules.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        asset: String,
        /// Only these rules; empty for every enabled rule (of `asset`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rule_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "FailOn::is_default")]
        fail_on: FailOn,
    },
    /// Run every code cell of a trusted project notebook, top to bottom,
    /// in a fresh kernel that is stopped afterwards. The run fails at the
    /// first cell that raises; outputs are not written back to the file.
    Notebook {
        /// The notebook's project-relative path (`notebooks/….ipynb`).
        notebook: String,
        /// Values that replace the notebook's own parameters
        /// (`hds.params()`) for this run.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        /// The notebook's code fingerprint when a schedule pinned this
        /// pipeline: the run refuses a notebook that changed since. Empty
        /// when the pipeline runs from the editor.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        notebook_fingerprint: String,
    },
    /// Run a trusted Python script of the project in a fresh kernel that
    /// is stopped afterwards, with the `hds` SDK as in a notebook.
    Python {
        /// The script's project-relative path (`scripts/….py`).
        script: String,
        /// What `hds.params()` returns.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        /// The warehouse `hds.table`, `hds.sql` and `hds.write` use by default.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        warehouse: String,
        /// The Python environment; empty for the base Python.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        environment: String,
        /// The script's fingerprint when a schedule pinned this pipeline.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        script_fingerprint: String,
    },
    /// Run a trusted Python script of the project with a local Spark
    /// session (ADR-0053): like [`ActivityKind::Python`], but `hds.spark()`
    /// is started with `cores` worker threads before the script runs. It
    /// fails when this build has no bundled Spark, or Python is cut off from
    /// the network.
    Spark {
        /// The script's project-relative path (`scripts/….py`).
        script: String,
        /// Spark's worker threads; 0 for one per processor.
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        cores: u32,
        /// What `hds.params()` returns.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        /// The warehouse `hds.spark_table` and `hds.write` use by default.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        warehouse: String,
        /// The Python environment; empty for the base Python.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        environment: String,
        /// The script's fingerprint when a schedule pinned this pipeline.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        script_fingerprint: String,
    },
    /// Run another pipeline of the project to the end, as part of this
    /// run. It fails when the child run fails or is cancelled.
    ExecutePipeline {
        pipeline_id: String,
        /// Starting values for the child's variables (each must exist there).
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        /// The child as it was when a schedule was saved (itself pinned):
        /// a scheduled run executes this copy, never a later file. Empty
        /// when the pipeline runs from the editor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<Box<Pipeline>>,
    },
    /// Run another pipeline once for each item of a list of the run, with
    /// one of its variables set to the item. Up to `parallel` runs at once;
    /// after one fails no further item starts, and the activity fails.
    ForEach {
        /// `variables.<name>[.path]` or `activities.<id>.output[.path]`,
        /// naming a JSON list (as for an If activity).
        items: String,
        pipeline_id: String,
        /// The child variable that holds the item.
        item_variable: String,
        /// Starting values for the child's other variables.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        #[serde(default = "one_u32", skip_serializing_if = "is_one")]
        parallel: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<Box<Pipeline>>,
    },
    /// Run another pipeline again and again until a test of how it ended
    /// holds, at most `max_iterations` times. Each run starts with the
    /// variables the one before ended with.
    Until {
        pipeline_id: String,
        /// Starting values for the first run's variables.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        parameters: serde_json::Map<String, serde_json::Value>,
        /// `variables.<name>[.path]` or `activities.<id>.output[.path]` of
        /// the child run that just ended.
        reference: String,
        #[serde(default)]
        op: crate::condition::CompareOp,
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        value: serde_json::Value,
        #[serde(default = "ten")]
        max_iterations: u32,
        /// Seconds to wait between runs.
        #[serde(default, skip_serializing_if = "is_zero")]
        delay_secs: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<Box<Pipeline>>,
    },
    /// Test one value of the run against a constant. It succeeds with
    /// output `{"result": true|false}`; activities that depend on it
    /// `when true` or `when false` run on one branch and are skipped on
    /// the other. A reference that cannot be compared fails it.
    If {
        /// `variables.<name>[.path]` or `activities.<id>.output[.path]`;
        /// the activity must be one this one depends on, directly or not.
        reference: String,
        #[serde(default)]
        op: crate::condition::CompareOp,
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        value: serde_json::Value,
    },
    /// Wait for a number of seconds (stops early when the run is cancelled).
    Wait { seconds: u64 },
    /// Set a run variable.
    SetVariable {
        variable: String,
        value: serde_json::Value,
    },
    /// Fail with a message (for error branches).
    Fail { message: String },
}

impl ActivityKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Sql { .. } => "sql",
            Self::Copy { .. } => "copy",
            Self::RunRecipe { .. } => "run_recipe",
            Self::DataQuality { .. } => "data_quality",
            Self::WarehouseLoad { .. } => "warehouse_load",
            Self::Notebook { .. } => "notebook",
            Self::Python { .. } => "python",
            Self::Spark { .. } => "spark",
            Self::If { .. } => "if",
            Self::ExecutePipeline { .. } => "execute_pipeline",
            Self::ForEach { .. } => "for_each",
            Self::Until { .. } => "until",
            Self::Wait { .. } => "wait",
            Self::SetVariable { .. } => "set_variable",
            Self::Fail { .. } => "fail",
        }
    }
}

fn main_schema() -> String {
    "main".into()
}

fn replace_mode() -> String {
    "replace".into()
}

fn one_u32() -> u32 {
    1
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn ten() -> u32 {
    10
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl ActivityKind {
    /// The pipeline an Execute pipeline, ForEach or Until activity runs.
    pub fn child_pipeline(&self) -> Option<&str> {
        match self {
            Self::ExecutePipeline { pipeline_id, .. }
            | Self::ForEach { pipeline_id, .. }
            | Self::Until { pipeline_id, .. } => Some(pipeline_id),
            _ => None,
        }
    }

    /// Where such an activity keeps the pinned copy of its child.
    pub fn pinned_child_mut(&mut self) -> Option<(&str, &mut Option<Box<Pipeline>>)> {
        match self {
            Self::ExecutePipeline {
                pipeline_id,
                pinned,
                ..
            }
            | Self::ForEach {
                pipeline_id,
                pinned,
                ..
            }
            | Self::Until {
                pipeline_id,
                pinned,
                ..
            } => Some((pipeline_id.as_str(), pinned)),
            _ => None,
        }
    }

    fn pinned_child(&self) -> Option<&Pipeline> {
        match self {
            Self::ExecutePipeline { pinned, .. }
            | Self::ForEach { pinned, .. }
            | Self::Until { pinned, .. } => pinned.as_deref(),
            _ => None,
        }
    }

    /// The pinned copy, if any, checked against the chosen pipeline id.
    pub fn pinned_mismatch(&self) -> Option<String> {
        let (id, child) = (self.child_pipeline()?, self.pinned_child()?);
        (child.id != id).then(|| format!("the pinned copy is of pipeline {}, not {id}", child.id))
    }
}

/// What makes a data-quality activity fail, besides rules that could not
/// be checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailOn {
    /// A rule of severity failure that does not hold.
    #[default]
    Failure,
    /// Any rule that does not hold, warnings included.
    Warning,
}

impl FailOn {
    fn is_default(&self) -> bool {
        *self == Self::Failure
    }

    pub fn token(self) -> &'static str {
        match self {
            Self::Failure => "failure",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub activity: String,
    #[serde(default)]
    pub condition: Condition,
}

/// When an activity runs, given how one of its dependencies ended. An
/// activity runs only when every dependency's condition holds; once one
/// cannot hold any more, it is skipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// The dependency succeeded (or is disabled, or was reused from the run
    /// being resumed).
    #[default]
    Succeeded,
    /// The dependency failed or timed out.
    Failed,
    /// The dependency succeeded or failed.
    Completed,
    /// The dependency was skipped.
    Skipped,
    /// The dependency is an If activity that found its test true.
    True,
    /// The dependency is an If activity that found its test false.
    False,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetryPolicy {
    /// Further attempts after the first fails.
    #[serde(default)]
    pub count: u32,
    /// Seconds before the first retry.
    #[serde(default)]
    pub interval_secs: u64,
    /// Each later wait is the previous one times this (1 or more).
    #[serde(default = "one")]
    pub backoff: f64,
    /// The longest wait, in seconds (0: no cap).
    #[serde(default)]
    pub max_interval_secs: u64,
}

fn one() -> f64 {
    1.0
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            count: 0,
            interval_secs: 0,
            backoff: 1.0,
            max_interval_secs: 0,
        }
    }
}

impl RetryPolicy {
    fn is_none(&self) -> bool {
        self.count == 0
    }

    /// The wait before attempt `attempt` (2 for the first retry).
    pub fn delay_before(&self, attempt: u32) -> std::time::Duration {
        if attempt < 2 {
            return std::time::Duration::ZERO;
        }
        let factor = self
            .backoff
            .max(1.0)
            .powi(i32::try_from(attempt - 2).unwrap_or(i32::MAX));
        let mut secs = self.interval_secs as f64 * factor;
        if self.max_interval_secs > 0 {
            secs = secs.min(self.max_interval_secs as f64);
        }
        std::time::Duration::from_secs_f64(secs.clamp(0.0, 7.0 * 24.0 * 3600.0))
    }
}
