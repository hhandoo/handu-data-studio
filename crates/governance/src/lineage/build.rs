//! Building the lineage graph from what the project and this computer
//! hold: pipeline, recipe and model files, warehouses (views, external
//! tables, load history), the pipeline run history, what notebooks were
//! seen to read and write, and what people declared in the catalogue.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use hds_file_engine::sql_refs::{Relation, SqlDialect, SqlRefs, read_refs};
use hds_runtime::store::RunStore;
use hds_runtime::{ActivityKind, Pipeline};
use hds_warehouse::{LoadInput, LoadRecord, ObjectKind, Warehouse};

use super::observed::{Direction, Observation};
use super::{ColumnFlow, Edge, Evidence, LineageGraph, Node};
use crate::catalog::harvest::project_path;
use crate::catalog::{Annotation, AssetKind, Entry, keys};

/// The database engine behind a connection profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    Mysql,
    Sqlite,
    Duckdb,
}

impl Engine {
    pub fn dialect(self) -> SqlDialect {
        match self {
            Engine::Postgres => SqlDialect::Postgres,
            Engine::Mysql => SqlDialect::Mysql,
            Engine::Sqlite => SqlDialect::Sqlite,
            Engine::Duckdb => SqlDialect::Duckdb,
        }
    }
}

/// A saved connection, as lineage needs it. Nothing is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnInfo {
    /// The profile's name, as catalogue keys use it.
    pub name: String,
    pub engine: Engine,
    /// The database the profile opens when an activity names none.
    pub default_database: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewDef {
    pub schema: String,
    pub name: String,
    pub sql: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalDef {
    pub schema: String,
    pub name: String,
    pub location: String,
}

/// What lineage reads from one warehouse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WarehouseFacts {
    pub name: String,
    pub views: Vec<ViewDef>,
    pub externals: Vec<ExternalDef>,
    /// Most recent first.
    pub loads: Vec<LoadRecord>,
    pub error: Option<String>,
}

/// Reads a warehouse's views, external tables and its `max_loads` most
/// recent loads.
pub fn warehouse_facts(name: &str, wh: &Warehouse, max_loads: usize) -> WarehouseFacts {
    let read = || -> Result<WarehouseFacts, hds_warehouse::WarehouseError> {
        let mut f = WarehouseFacts {
            name: name.to_string(),
            ..WarehouseFacts::default()
        };
        for o in wh.objects()? {
            match o.kind {
                ObjectKind::View => {
                    if let Some(sql) = wh.view_sql(&o.schema, &o.name)? {
                        f.views.push(ViewDef {
                            schema: o.schema,
                            name: o.name,
                            sql,
                        });
                    }
                }
                ObjectKind::External => f.externals.push(ExternalDef {
                    location: o.location.unwrap_or_default(),
                    schema: o.schema,
                    name: o.name,
                }),
                ObjectKind::Table => {}
            }
        }
        f.loads = wh.load_history(max_loads)?;
        Ok(f)
    };
    read().unwrap_or_else(|e| WarehouseFacts {
        name: name.to_string(),
        error: Some(e.to_string()),
        ..WarehouseFacts::default()
    })
}

/// The catalogue key of a file: its path in the project when it is inside
/// it, else the path as given.
pub fn file_key(project_root: &Path, path: &str) -> String {
    let p = Path::new(path.trim());
    if p.is_absolute() {
        keys::file(&project_path(project_root, p))
    } else {
        keys::file(path.trim())
    }
}

/// Everything the graph is built from.
pub struct LineageInputs<'a> {
    pub project_root: &'a Path,
    /// This computer's catalogue.
    pub entries: &'a [Entry],
    /// What people said, by asset key.
    pub annotations: &'a BTreeMap<String, Annotation>,
    /// Saved connections by profile id.
    pub connections: &'a HashMap<String, ConnInfo>,
    pub warehouses: &'a [WarehouseFacts],
    /// The run history, if it could be opened.
    pub runs: Option<&'a RunStore>,
    pub observed: &'a [Observation],
    /// Files under this folder are notebook staging files: loads from them
    /// are covered by what the notebook was seen to write.
    pub staging_dir: Option<&'a Path>,
}

/// How many recent runs of a pipeline are looked at for its activities'
/// last success.
const RUNS_PER_PIPELINE: u32 = 20;

struct Builder<'a> {
    inputs: &'a LineageInputs<'a>,
    entries: HashMap<&'a str, &'a Entry>,
    nodes: BTreeMap<String, Node>,
    edges: BTreeMap<(String, String), Edge>,
    columns: BTreeSet<ColumnFlow>,
    notes: Vec<String>,
}

/// What to show for a node the catalogue does not list.
struct Seed {
    kind: &'static str,
    name: String,
    location: String,
}

fn is_process(kind: &str) -> bool {
    matches!(kind, "pipeline" | "notebook" | "recipe")
}

impl<'a> Builder<'a> {
    fn node(&mut self, key: &str, seed: impl FnOnce() -> Seed) {
        if self.nodes.contains_key(key) {
            return;
        }
        let n = match self.entries.get(key) {
            Some(e) => Node {
                key: key.to_string(),
                kind: e.asset.kind.token().to_string(),
                name: e.asset.name.clone(),
                location: e.asset.location.clone(),
                process: is_process(e.asset.kind.token()),
                catalogued: true,
                missing: e.missing_since.is_some(),
                columns: e.asset.columns.iter().map(|c| c.name.clone()).collect(),
                notes: Vec::new(),
            },
            None => {
                let s = seed();
                Node {
                    key: key.to_string(),
                    kind: s.kind.to_string(),
                    name: s.name,
                    location: s.location,
                    process: is_process(s.kind),
                    catalogued: false,
                    missing: false,
                    columns: Vec::new(),
                    notes: Vec::new(),
                }
            }
        };
        self.nodes.insert(key.to_string(), n);
    }

    /// A node for any key, described from the key alone if needed.
    fn node_for_key(&mut self, key: &str) {
        self.node(key, || seed_from_key(key));
    }

    fn edge(
        &mut self,
        from: &str,
        to: &str,
        evidence: Evidence,
        via: String,
        observed_at: Option<&str>,
    ) {
        if from == to {
            return;
        }
        self.node_for_key(from);
        self.node_for_key(to);
        let e = self
            .edges
            .entry((from.to_string(), to.to_string()))
            .or_insert_with(|| Edge {
                from: from.to_string(),
                to: to.to_string(),
                evidence,
                via: Vec::new(),
                observed_at: None,
            });
        e.evidence = e.evidence.max(evidence);
        if !e.via.iter().any(|(_, v)| *v == via) {
            e.via.push((evidence, via));
        }
        if let Some(at) = observed_at
            && e.observed_at.as_deref().is_none_or(|old| old < at)
        {
            e.observed_at = Some(at.to_string());
        }
    }

    fn note(&mut self, key: &str, text: String) {
        self.node_for_key(key);
        if let Some(n) = self.nodes.get_mut(key)
            && !n.notes.contains(&text)
        {
            n.notes.push(text);
        }
    }

    fn known_columns(&self, key: &str) -> Vec<String> {
        self.entries
            .get(key)
            .map(|e| e.asset.columns.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default()
    }

    /// Adds column flows, expanding `*` where the source's columns are
    /// known.
    fn column(&mut self, mut f: ColumnFlow) {
        if f.from == f.to {
            return;
        }
        if f.from_column == "*" {
            let cols = self.known_columns(&f.from);
            if !cols.is_empty() && f.to_column == "*" {
                for c in cols {
                    self.columns.insert(ColumnFlow {
                        from_column: c.clone(),
                        to_column: c,
                        ..f.clone()
                    });
                }
                return;
            }
        }
        f.via.truncate(200);
        self.columns.insert(f);
    }

    fn file_key(&self, path: &str) -> String {
        file_key(self.inputs.project_root, path)
    }

    /// A warehouse key as the catalogue spells it, when only the letter
    /// case differs (DuckDB names are not case-sensitive).
    fn canonical(&self, key: &str) -> String {
        if !key.starts_with("warehouse:") || self.entries.contains_key(key) {
            return key.to_string();
        }
        let lower = key.to_lowercase();
        let found: Vec<&&Entry> = self
            .entries
            .values()
            .filter(|e| e.asset.key.to_lowercase() == lower)
            .collect();
        match found.as_slice() {
            [one] => one.asset.key.clone(),
            _ => key.to_string(),
        }
    }

    // --- resolving names to catalogue keys --------------------------------

    /// Entries of a source prefix whose name matches, case-insensitively.
    fn matches(&self, scheme_prefix: &str, name: &str) -> Vec<&'a Entry> {
        let mut v: Vec<&'a Entry> = self
            .inputs
            .entries
            .iter()
            .filter(|e| e.asset.key.starts_with(scheme_prefix))
            .filter(|e| e.asset.name.eq_ignore_ascii_case(name))
            .collect();
        v.sort_by(|a, b| a.asset.key.cmp(&b.asset.key));
        v
    }

    /// The key of a table a connection's SQL names.
    fn connection_key(&self, conn: &ConnInfo, database: &str, rel: &Relation) -> (String, Seed) {
        let db_default = if database.trim().is_empty() {
            conn.default_database.clone()
        } else {
            database.trim().to_string()
        };
        let p = &rel.parts;
        let (db, schema, name): (String, String, String) = match conn.engine {
            Engine::Postgres | Engine::Duckdb => {
                let default_schema = if conn.engine == Engine::Postgres {
                    "public"
                } else {
                    "main"
                };
                match p.len() {
                    3 => (p[0].clone(), p[1].clone(), p[2].clone()),
                    2 => (db_default, p[0].clone(), p[1].clone()),
                    _ => (db_default, default_schema.into(), rel.name().to_string()),
                }
            }
            Engine::Mysql | Engine::Sqlite => {
                let db_default = if conn.engine == Engine::Sqlite && db_default.is_empty() {
                    "main".to_string()
                } else {
                    db_default
                };
                match p.len() {
                    1 => (db_default, String::new(), rel.name().to_string()),
                    _ => (
                        p[p.len() - 2].clone(),
                        String::new(),
                        rel.name().to_string(),
                    ),
                }
            }
        };
        let exact = keys::connection(&conn.name, &db, &schema, &name);
        let seed = Seed {
            kind: "db_table",
            name: name.clone(),
            location: if schema.is_empty() {
                format!("{} · {db}", conn.name)
            } else {
                format!("{} · {db} · {schema}", conn.name)
            },
        };
        if self.entries.contains_key(exact.as_str()) {
            return (exact, seed);
        }
        let prefix = format!("connection:{}/", keys_esc(&conn.name));
        let found = self.matches(&prefix, &name);
        let same_place: Vec<&&Entry> = found
            .iter()
            .filter(|e| {
                keys::split(&e.asset.key).is_some_and(|(_, parts)| {
                    parts.len() == 4
                        && parts[1].eq_ignore_ascii_case(&db)
                        && parts[2].eq_ignore_ascii_case(&schema)
                })
            })
            .collect();
        if let [one] = same_place.as_slice() {
            return (one.asset.key.clone(), seed);
        }
        if p.len() == 1
            && let [one] = found.as_slice()
        {
            return (one.asset.key.clone(), seed);
        }
        (exact, seed)
    }

    /// The key of a warehouse table or view that warehouse SQL names.
    fn warehouse_key(&self, wh: &str, rel: &Relation, default_schema: &str) -> String {
        let p = &rel.parts;
        let (schema, name) = match p.len() {
            1 => (default_schema.to_string(), p[0].clone()),
            n => (p[n - 2].clone(), p[n - 1].clone()),
        };
        let exact = keys::warehouse(wh, &schema, &name);
        if self.entries.contains_key(exact.as_str()) {
            return exact;
        }
        let prefix = format!("warehouse:{}/", keys_esc(wh));
        let found: Vec<&Entry> = self
            .matches(&prefix, &name)
            .into_iter()
            .filter(|e| {
                keys::split(&e.asset.key).is_some_and(|(_, parts)| {
                    parts.len() == 3 && parts[1].eq_ignore_ascii_case(&schema)
                })
            })
            .collect();
        match found.as_slice() {
            [one] => one.asset.key.clone(),
            _ => exact,
        }
    }

    // --- sources of lineage ----------------------------------------------

    fn pipelines(&mut self) {
        let root = self.inputs.project_root;
        let list = match hds_runtime::files::list_pipelines(&root.join("pipelines")) {
            Ok(l) => l,
            Err(e) => {
                self.notes
                    .push(format!("Pipelines could not be listed: {e}"));
                return;
            }
        };
        for summary in list {
            let key = keys::pipeline(&summary.id);
            let path = project_path(root, Path::new(&summary.path));
            self.node(&key, || Seed {
                kind: "pipeline",
                name: summary.name.clone(),
                location: path.clone(),
            });
            let p = match hds_runtime::files::load_pipeline(Path::new(&summary.path)) {
                Ok(p) => p,
                Err(e) => {
                    self.note(&key, format!("The pipeline file cannot be read: {e}"));
                    continue;
                }
            };
            let ran = self.last_successes(&p);
            for a in p.activities.iter().filter(|a| a.enabled) {
                let at = ran
                    .get(&a.id)
                    .filter(|(_, kind)| *kind == a.kind)
                    .map(|(at, _)| at.clone());
                self.activity(&p, &key, a, at.as_deref());
            }
        }
    }

    /// The last successful attempt of each activity in the pipeline's
    /// recent runs, with the activity as it ran then.
    fn last_successes(&mut self, p: &Pipeline) -> HashMap<String, (String, ActivityKind)> {
        let mut out = HashMap::new();
        let Some(store) = self.inputs.runs else {
            return out;
        };
        let runs = match store.runs(&p.id, RUNS_PER_PIPELINE) {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("The run history could not be read: {e}");
                if !self.notes.contains(&msg) {
                    self.notes.push(msg);
                }
                return out;
            }
        };
        for run in runs {
            let Ok(snapshot) = store.snapshot(run.snapshot_id) else {
                continue;
            };
            let Ok(attempts) = store.attempts(run.id) else {
                continue;
            };
            for a in attempts.into_iter().filter(|a| a.status == "succeeded") {
                let Some(done) = a.finished_at else { continue };
                if out.contains_key(&a.activity_id) {
                    continue; // newest run first: already the latest
                }
                if let Some(act) = snapshot
                    .pipeline
                    .activities
                    .iter()
                    .find(|x| x.id == a.activity_id)
                {
                    out.insert(
                        a.activity_id.clone(),
                        (
                            done.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            act.kind.clone(),
                        ),
                    );
                }
            }
        }
        out
    }

    fn activity(&mut self, p: &Pipeline, key: &str, a: &hds_runtime::Activity, ran: Option<&str>) {
        let label = |what: &str| format!("{what} activity “{}”", a.name);
        match &a.kind {
            ActivityKind::Sql {
                connection_id,
                database,
                sql,
            } => {
                let via = label("SQL");
                let Some(target) = self.sql_target(p, key, connection_id, database, &via) else {
                    return;
                };
                let refs = read_refs(sql, target.dialect());
                self.statements(key, &target, &refs, &via, ran, None);
            }
            ActivityKind::Copy {
                connection_id,
                database,
                sql,
                dest,
                ..
            } => {
                let via = label("Copy");
                let file = self.file_key(dest);
                let dest_name = Path::new(dest)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dest.clone());
                let shown = project_path(self.inputs.project_root, Path::new(dest));
                self.node(&file, || Seed {
                    kind: "file",
                    name: dest_name,
                    location: shown,
                });
                let (evidence, note) = match ran {
                    Some(_) => (Evidence::Observed, format!("{via} wrote it")),
                    None => (Evidence::Declared, format!("{via} writes it")),
                };
                self.edge(key, &file, evidence, note, ran);
                if let Some(target) = self.sql_target(p, key, connection_id, database, &via) {
                    let refs = read_refs(sql, target.dialect());
                    self.statements(key, &target, &refs, &via, ran, Some(&file));
                }
            }
            ActivityKind::RunRecipe {
                recipe_id, dest, ..
            } => {
                let via = label("Run recipe");
                let recipe = keys::recipe(recipe_id);
                self.edge(
                    &recipe,
                    key,
                    Evidence::Declared,
                    format!("{via} runs it"),
                    ran,
                );
                let file = self.file_key(dest);
                let shown = project_path(self.inputs.project_root, Path::new(dest));
                let dest_name = Path::new(dest)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dest.clone());
                self.node(&file, || Seed {
                    kind: "file",
                    name: dest_name,
                    location: shown,
                });
                let (evidence, note) = match ran {
                    Some(_) => (Evidence::Observed, format!("{via} wrote it")),
                    None => (Evidence::Declared, format!("{via} writes it")),
                };
                self.edge(key, &file, evidence, note, ran);
            }
            // The table it writes is observed from the warehouse's own load
            // record once it has run; the file it reads is declared here.
            ActivityKind::WarehouseLoad { source, .. } => {
                let via = label("Load to warehouse");
                let file = self.file_key(source);
                let name = Path::new(source)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| source.clone());
                let shown = project_path(self.inputs.project_root, Path::new(source));
                self.node(&file, || Seed {
                    kind: "file",
                    name,
                    location: shown,
                });
                self.edge(
                    &file,
                    key,
                    Evidence::Declared,
                    format!("{via} reads it"),
                    ran,
                );
            }
            // What a notebook reads and writes is observed when its cells
            // call the hds SDK, under the notebook's own node.
            ActivityKind::Notebook { notebook, .. } => {
                let via = label("Notebook");
                let nb = keys::notebook(notebook);
                self.edge(&nb, key, Evidence::Declared, format!("{via} runs it"), ran);
            }
            // Quality checks only read: no data moves, so no edge.
            // The child pipeline's own activities draw its links.
            // Python and Spark scripts are not traced (as Python code in general).
            ActivityKind::Python { .. }
            | ActivityKind::Spark { .. }
            | ActivityKind::ExecutePipeline { .. }
            | ActivityKind::ForEach { .. }
            | ActivityKind::Until { .. }
            | ActivityKind::DataQuality { .. }
            | ActivityKind::If { .. }
            | ActivityKind::Wait { .. }
            | ActivityKind::SetVariable { .. }
            | ActivityKind::Fail { .. } => {}
        }
    }

    /// Where an activity's SQL runs.
    fn sql_target(
        &mut self,
        p: &Pipeline,
        key: &str,
        connection_id: &str,
        database: &str,
        via: &str,
    ) -> Option<SqlTarget> {
        if connection_id.is_empty() {
            return Some(SqlTarget::Local {
                pipeline: p.id.clone(),
            });
        }
        match self.inputs.connections.get(connection_id) {
            Some(c) => Some(SqlTarget::Connection {
                conn: c.clone(),
                database: database.to_string(),
            }),
            None => {
                self.note(
                    key,
                    format!("{via} uses a connection that is not saved on this computer: its tables are not shown"),
                );
                None
            }
        }
    }

    fn relation_key(&mut self, target: &SqlTarget, rel: &Relation) -> String {
        match target {
            SqlTarget::Local { pipeline } => {
                let k = keys::run_table(pipeline, rel.name());
                let name = rel.name().to_string();
                self.node(&k, || Seed {
                    kind: "run_table",
                    name,
                    location: "a table of the pipeline run's own DuckDB session".into(),
                });
                k
            }
            SqlTarget::Connection { conn, database } => {
                let (k, seed) = self.connection_key(conn, database, rel);
                self.node(&k, || seed);
                k
            }
        }
    }

    /// Edges and column flows of a script run by process `key`. `result`:
    /// where the rows of a plain query go (a copy activity's file).
    fn statements(
        &mut self,
        key: &str,
        target: &SqlTarget,
        refs: &SqlRefs,
        via: &str,
        ran: Option<&str>,
        result: Option<&str>,
    ) {
        for err in refs.errors() {
            self.note(
                key,
                format!("{via}: {err}. Tables it uses may be missing from the graph"),
            );
        }
        for rel in refs.reads() {
            let k = self.relation_key(target, &rel);
            self.edge(
                &k,
                key,
                Evidence::Inferred,
                format!("{via} reads it (from its SQL)"),
                ran,
            );
        }
        for rel in refs.writes() {
            let k = self.relation_key(target, &rel);
            self.edge(
                key,
                &k,
                Evidence::Inferred,
                format!("{via} writes it (from its SQL)"),
                ran,
            );
        }
        for f in refs.files_read() {
            let k = self.file_key(&f);
            self.edge(
                &k,
                key,
                Evidence::Inferred,
                format!("{via} reads it (from its SQL)"),
                ran,
            );
        }
        for f in refs.files_written() {
            let k = self.file_key(&f);
            self.edge(
                key,
                &k,
                Evidence::Inferred,
                format!("{via} writes it (from its SQL)"),
                ran,
            );
        }
        for s in &refs.statements {
            let to = match (s.kind.as_str(), s.writes.first(), s.files_written.first()) {
                ("create table" | "create view" | "insert", Some(w), _) => {
                    Some(self.relation_key(target, w))
                }
                ("copy", _, Some(f)) => Some(self.file_key(f)),
                ("select", _, _) => result.map(str::to_string),
                _ => None,
            };
            let Some(to) = to else { continue };
            for flow in &s.columns {
                for src in &flow.sources {
                    let from = self.relation_key(target, &src.relation);
                    self.column(ColumnFlow {
                        from,
                        from_column: src.column.clone(),
                        to: to.clone(),
                        to_column: if src.column == "*" && flow.output == "*" {
                            "*".into()
                        } else {
                            flow.output.clone()
                        },
                        direct: flow.direct,
                        evidence: Evidence::Inferred,
                        via: via.to_string(),
                    });
                }
            }
        }
    }

    fn recipes(&mut self) {
        let root = self.inputs.project_root;
        let list = match hds_prep::list_recipes(&root.join("recipes")) {
            Ok(l) => l,
            Err(e) => {
                self.notes.push(format!("Recipes could not be listed: {e}"));
                return;
            }
        };
        for summary in list {
            let key = keys::recipe(&summary.id);
            let path = project_path(root, Path::new(&summary.path));
            self.node(&key, || Seed {
                kind: "recipe",
                name: summary.name.clone(),
                location: path.clone(),
            });
            let r = match hds_prep::load_recipe(Path::new(&summary.path)) {
                Ok(r) => r,
                Err(e) => {
                    self.note(&key, format!("The recipe file cannot be read: {e}"));
                    continue;
                }
            };
            let sources = std::iter::once((&r.input, "the recipe's input")).chain(
                r.sources
                    .iter()
                    .map(|s| (s, "a source the recipe joins or appends")),
            );
            for (src, role) in sources {
                let from = match &src.table {
                    Some(t) => match self.inputs.connections.get(&t.connection_id) {
                        Some(c) => {
                            let mut parts = Vec::new();
                            if let Some(s) = t.schema.as_deref().filter(|s| !s.is_empty()) {
                                parts.push(s.to_string());
                            }
                            parts.push(t.name.clone());
                            let rel = Relation { parts };
                            let (k, seed) = self.connection_key(c, &t.database, &rel);
                            self.node(&k, || seed);
                            k
                        }
                        None => {
                            self.note(
                                &key,
                                format!(
                                    "{} is a table of a connection that is not saved on this computer",
                                    t.name
                                ),
                            );
                            continue;
                        }
                    },
                    None => {
                        let k = self.file_key(&src.path);
                        let name = if src.name.is_empty() {
                            Path::new(&src.path)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        } else {
                            src.name.clone()
                        };
                        let shown = project_path(root, Path::new(&src.path));
                        self.node(&k, || Seed {
                            kind: "file",
                            name,
                            location: shown,
                        });
                        k
                    }
                };
                self.edge(&from, &key, Evidence::Declared, role.to_string(), None);
            }
        }
    }

    fn notebooks(&mut self) {
        for o in self.inputs.observed {
            let from_sql = super::observed::read_from_sql(&o.detail);
            let detail = match (o.times > 1, from_sql) {
                (true, false) => format!("{} in a notebook run ({} times)", o.detail, o.times),
                (false, false) => format!("{} in a notebook run", o.detail),
                (true, true) => format!(
                    "{} in a notebook run ({} times; tables read from its SQL)",
                    o.detail, o.times
                ),
                (false, true) => {
                    format!("{} in a notebook run (tables read from its SQL)", o.detail)
                }
            };
            let evidence = if from_sql {
                Evidence::Inferred
            } else {
                Evidence::Observed
            };
            let asset = self.canonical(&o.asset);
            let (from, to) = match o.direction {
                Direction::Read => (asset.as_str(), o.process.as_str()),
                Direction::Write => (o.process.as_str(), asset.as_str()),
            };
            self.edge(from, to, evidence, detail, Some(&o.last_at));
        }
        // Notebooks with nothing seen or declared: say why.
        let notebooks: Vec<&Entry> = self
            .inputs
            .entries
            .iter()
            .filter(|e| e.asset.kind == AssetKind::Notebook && e.missing_since.is_none())
            .collect();
        for e in notebooks {
            let key = e.asset.key.as_str();
            let linked = self.edges.keys().any(|(f, t)| f == key || t == key);
            let declared = self
                .inputs
                .annotations
                .get(key)
                .is_some_and(|a| !a.upstream.is_empty() || !a.downstream.is_empty());
            if !linked && !declared {
                self.note(
                    key,
                    "Python code is not read for lineage. Reads and writes through the hds module are recorded when the notebook runs; other inputs and outputs can be declared here".into(),
                );
            }
        }
    }

    fn warehouses(&mut self) {
        let staging = self
            .inputs
            .staging_dir
            .map(|d| d.to_string_lossy().into_owned());
        for f in self.inputs.warehouses {
            if let Some(e) = &f.error {
                self.notes
                    .push(format!("Warehouse {} could not be read: {e}", f.name));
                continue;
            }
            for v in &f.views {
                let view = self.warehouse_key(
                    &f.name,
                    &Relation {
                        parts: vec![v.schema.clone(), v.name.clone()],
                    },
                    &v.schema,
                );
                self.node(&view, || Seed {
                    kind: "warehouse_view",
                    name: v.name.clone(),
                    location: format!("warehouse {} · {}", f.name, v.schema),
                });
                let refs = read_refs(&v.sql, SqlDialect::Duckdb);
                for err in refs.errors() {
                    self.note(&view, format!("Its definition could not be read ({err}): the tables it uses are not shown"));
                }
                for rel in refs.reads() {
                    let k = self.warehouse_key(&f.name, &rel, "main");
                    self.edge(
                        &k,
                        &view,
                        Evidence::Inferred,
                        "the view's definition".into(),
                        None,
                    );
                }
                for file in refs.files_read() {
                    let k = self.file_key(&file);
                    self.edge(
                        &k,
                        &view,
                        Evidence::Inferred,
                        "the view's definition".into(),
                        None,
                    );
                }
                for s in &refs.statements {
                    for flow in &s.columns {
                        for src in &flow.sources {
                            let from = self.warehouse_key(&f.name, &src.relation, "main");
                            self.column(ColumnFlow {
                                from,
                                from_column: src.column.clone(),
                                to: view.clone(),
                                to_column: flow.output.clone(),
                                direct: flow.direct,
                                evidence: Evidence::Inferred,
                                via: "the view's definition".into(),
                            });
                        }
                    }
                }
            }
            for x in &f.externals {
                let table = keys::warehouse(&f.name, &x.schema, &x.name);
                let file = self.file_key(&x.location);
                let shown = project_path(self.inputs.project_root, Path::new(&x.location));
                self.node(&file, || Seed {
                    kind: "file",
                    name: Path::new(&x.location)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    location: shown,
                });
                self.edge(
                    &file,
                    &table,
                    Evidence::Declared,
                    "the external table's files".into(),
                    None,
                );
            }
            // Oldest first, so the newest load's time wins per link.
            for load in f.loads.iter().rev() {
                let Some((schema, name)) = load.target_parts() else {
                    continue;
                };
                let table = keys::warehouse(&f.name, &schema, &name);
                let via = format!("{} load", load.operation);
                match load.inputs() {
                    Some(inputs) => {
                        for i in inputs {
                            // A file is named exactly; a query's tables were
                            // read from its SQL when it ran.
                            let (k, evidence, via) = match i {
                                LoadInput::File(path) => {
                                    if staging.as_deref().is_some_and(|s| path.starts_with(s)) {
                                        continue;
                                    }
                                    (self.file_key(&path), Evidence::Observed, via.clone())
                                }
                                LoadInput::Relation(parts) => (
                                    self.warehouse_key(&f.name, &Relation { parts }, "main"),
                                    Evidence::Inferred,
                                    format!("{via} (tables read from its SQL)"),
                                ),
                            };
                            self.edge(&k, &table, evidence, via, Some(&load.at));
                        }
                    }
                    None => self.note(
                        &table,
                        format!(
                            "Loaded from a query on {} whose tables were not recorded",
                            load.at
                        ),
                    ),
                }
            }
        }
    }

    fn models(&mut self) {
        let dir = self.inputs.project_root.join("models");
        let Ok(list) = hds_modeler::list_models(&dir) else {
            return; // the catalogue reports unreadable models
        };
        for m in list.into_iter().filter(|m| m.error.is_none()) {
            let Ok(model) = hds_modeler::load_model(Path::new(&m.path)) else {
                continue;
            };
            if model.kind != hds_modeler::ModelKind::Physical {
                continue;
            }
            let prefixes: Vec<String> = match model.dialect {
                hds_modeler::Dialect::Duckdb => vec!["warehouse:".into(), "connection:".into()],
                _ => vec!["connection:".into()],
            };
            for ent in &model.entities {
                let table = match &ent.schema {
                    Some(s) if !s.is_empty() => format!("{s}.{}", ent.name),
                    _ => ent.name.clone(),
                };
                let mkey = keys::model_table(&model.id, &table);
                let candidates: Vec<String> = self
                    .inputs
                    .entries
                    .iter()
                    .filter(|e| {
                        matches!(e.asset.kind, AssetKind::WarehouseTable | AssetKind::DbTable)
                    })
                    .filter(|e| prefixes.iter().any(|p| e.asset.key.starts_with(p.as_str())))
                    .filter(|e| e.asset.name.eq_ignore_ascii_case(&ent.name))
                    .filter(|e| {
                        if !self.engine_matches(&e.asset.key, model.dialect) {
                            return false;
                        }
                        match ent.schema.as_deref().filter(|s| !s.is_empty()) {
                            None => true,
                            Some(s) => keys::split(&e.asset.key).is_some_and(|(_, parts)| {
                                parts.len() >= 3 && parts[parts.len() - 2].eq_ignore_ascii_case(s)
                            }),
                        }
                    })
                    .map(|e| e.asset.key.clone())
                    .collect();
                for c in candidates {
                    self.edge(
                        &mkey,
                        &c,
                        Evidence::Inferred,
                        format!("designed in model “{}” (same name)", model.name),
                        None,
                    );
                }
            }
        }
    }

    /// A connection table's engine fits the model's dialect.
    fn engine_matches(&self, key: &str, dialect: hds_modeler::Dialect) -> bool {
        if key.starts_with("warehouse:") {
            return dialect == hds_modeler::Dialect::Duckdb;
        }
        let Some((_, parts)) = keys::split(key) else {
            return false;
        };
        let Some(conn) = self
            .inputs
            .connections
            .values()
            .find(|c| parts.first() == Some(&c.name))
        else {
            return false;
        };
        matches!(
            (conn.engine, dialect),
            (Engine::Postgres, hds_modeler::Dialect::Postgres)
                | (Engine::Mysql, hds_modeler::Dialect::Mysql)
                | (Engine::Sqlite, hds_modeler::Dialect::Sqlite)
                | (Engine::Duckdb, hds_modeler::Dialect::Duckdb)
        )
    }

    fn declared(&mut self) {
        let via = "declared in the catalogue";
        for (key, a) in self.inputs.annotations {
            for up in &a.upstream {
                let up = self.canonical(up);
                self.edge(&up, key, Evidence::Declared, via.into(), None);
            }
            for down in &a.downstream {
                let down = self.canonical(down);
                self.edge(key, &down, Evidence::Declared, via.into(), None);
            }
        }
    }

    fn finish(mut self) -> LineageGraph {
        // Columns of nodes the catalogue does not list, as far as flows
        // into them name them.
        for f in &self.columns {
            if let Some(n) = self.nodes.get_mut(&f.to)
                && !n.catalogued
                && f.to_column != "*"
                && !n.columns.contains(&f.to_column)
            {
                n.columns.push(f.to_column.clone());
            }
        }
        LineageGraph {
            nodes: self.nodes.into_values().collect(),
            edges: self.edges.into_values().collect(),
            columns: self.columns.into_iter().collect(),
            notes: self.notes,
        }
    }
}

enum SqlTarget {
    /// The pipeline run's own DuckDB session.
    Local {
        pipeline: String,
    },
    Connection {
        conn: ConnInfo,
        database: String,
    },
}

impl SqlTarget {
    fn dialect(&self) -> SqlDialect {
        match self {
            SqlTarget::Local { .. } => SqlDialect::Duckdb,
            SqlTarget::Connection { conn, .. } => conn.engine.dialect(),
        }
    }
}

fn keys_esc(s: &str) -> String {
    s.replace('%', "%25").replace('/', "%2F")
}

/// A node described from its key alone.
fn seed_from_key(key: &str) -> Seed {
    let (scheme, parts) = keys::split(key).unwrap_or(("", vec![key.to_string()]));
    let last = parts.last().cloned().unwrap_or_default();
    let (kind, name, location) = match scheme {
        "warehouse" => (
            "warehouse_table",
            last,
            format!(
                "warehouse {} · {}",
                parts.first().cloned().unwrap_or_default(),
                parts.get(1).cloned().unwrap_or_default()
            ),
        ),
        "connection" => (
            "db_table",
            last,
            parts[..parts.len().saturating_sub(1)].join(" · "),
        ),
        "file" => (
            "file",
            Path::new(&last)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| last.clone()),
            last,
        ),
        "pipeline" => ("pipeline", last, "pipeline".into()),
        "recipe" => ("recipe", last, "recipe".into()),
        "notebook" => (
            "notebook",
            Path::new(&last)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| last.clone()),
            last,
        ),
        "model" => (
            "model_table",
            last,
            format!("model {}", parts.first().cloned().unwrap_or_default()),
        ),
        "run" => (
            "run_table",
            last,
            "a table of a pipeline run's own DuckDB session".into(),
        ),
        _ => ("file", key.to_string(), String::new()),
    };
    Seed {
        kind,
        name,
        location,
    }
}

/// The whole lineage of the project, as this computer can tell it.
pub fn build(inputs: &LineageInputs<'_>) -> LineageGraph {
    let mut b = Builder {
        inputs,
        entries: inputs
            .entries
            .iter()
            .map(|e| (e.asset.key.as_str(), e))
            .collect(),
        nodes: BTreeMap::new(),
        edges: BTreeMap::new(),
        columns: BTreeSet::new(),
        notes: Vec::new(),
    };
    b.pipelines();
    b.recipes();
    b.warehouses();
    b.models();
    b.declared();
    b.notebooks();
    b.finish()
}
