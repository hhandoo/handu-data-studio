//! Reading assets from their sources.
//!
//! - Project files and warehouses are local: reading them touches nothing
//!   outside this computer, so the catalogue reads them whenever it is
//!   refreshed.
//! - A connection is scanned only when a person asks, on a session they
//!   opened, and only up to a limit of objects.

use std::path::Path;

use hds_connectors::{Connector, ObjectKind as DbKind, ObjectPath};
use hds_project::Dataset;
use hds_warehouse::{ObjectKind as WhKind, Warehouse};

use super::inventory::SourceScan;
use super::model::{Asset, AssetKind, Column, keys};
use crate::error::{GovernanceError, GovernanceResult};

/// Assets found in one scan, with what was covered.
#[derive(Debug, Clone, Default)]
pub struct Harvest {
    pub sources: Vec<SourceScan>,
    pub assets: Vec<Asset>,
}

impl Harvest {
    pub fn extend(&mut self, other: Harvest) {
        self.sources.extend(other.sources);
        self.assets.extend(other.assets);
    }

    fn failed(source: String, error: String) -> Self {
        Self {
            sources: vec![SourceScan {
                source,
                complete: false,
                truncated: false,
                error: Some(error),
            }],
            assets: Vec::new(),
        }
    }
}

/// Tables, views and external tables of warehouse `name`, with columns.
/// A warehouse that cannot be read is reported, and its assets are left
/// as they were.
pub fn warehouse(name: &str, wh: &Warehouse) -> Harvest {
    let source = keys::warehouse_source(name);
    match warehouse_assets(name, wh, &source) {
        Ok(assets) => Harvest {
            sources: vec![SourceScan {
                source,
                complete: true,
                truncated: false,
                error: None,
            }],
            assets,
        },
        Err(e) => Harvest::failed(source, e.to_string()),
    }
}

fn warehouse_assets(name: &str, wh: &Warehouse, source: &str) -> GovernanceResult<Vec<Asset>> {
    let err = |e: hds_warehouse::WarehouseError| GovernanceError::Source {
        source_name: format!("warehouse {name}"),
        message: e.to_string(),
    };
    let mut out = Vec::new();
    for o in wh.objects().map_err(err)? {
        let columns = wh
            .columns(&o.schema, &o.name)
            .map_err(err)?
            .into_iter()
            .map(|c| Column {
                nullable: Some(c.nullable),
                ..Column::new(c.name, c.data_type)
            })
            .collect();
        let (kind, detail) = match o.kind {
            WhKind::Table => (AssetKind::WarehouseTable, "table".to_string()),
            WhKind::View => (AssetKind::WarehouseView, "view".to_string()),
            WhKind::External => (
                AssetKind::WarehouseExternal,
                format!(
                    "external {} · {}",
                    o.format.as_deref().unwrap_or("files"),
                    o.location.as_deref().unwrap_or("")
                ),
            ),
        };
        out.push(Asset {
            key: keys::warehouse(name, &o.schema, &o.name),
            kind,
            name: o.name.clone(),
            source: source.to_string(),
            location: format!("warehouse {name} · {}", o.schema),
            detail,
            description: String::new(),
            columns,
            row_estimate: o.estimated_rows,
        });
    }
    Ok(out)
}

/// Tables and views of one database of an open connection, with their
/// columns, up to `max_objects`. Past the limit the harvest is marked
/// truncated and nothing of the source is marked missing.
pub fn connection(
    connection_name: &str,
    conn: &mut dyn Connector,
    database: &str,
    max_objects: usize,
) -> Harvest {
    let source = keys::connection_source(connection_name, database);
    let label = format!("connection {connection_name}");
    let fail = |e: hds_connectors::ConnectorError| GovernanceError::Source {
        source_name: label.clone(),
        message: e.to_string(),
    };
    let run = |conn: &mut dyn Connector| -> GovernanceResult<(Vec<Asset>, bool, Vec<String>)> {
        let schemas = conn.list_schemas(database).map_err(fail)?;
        let schemas: Vec<Option<String>> = if schemas.is_empty() {
            vec![None]
        } else {
            schemas.into_iter().map(Some).collect()
        };
        let mut out = Vec::new();
        let mut problems = Vec::new();
        let mut truncated = false;
        'schemas: for schema in schemas {
            let objects = conn
                .list_objects(database, schema.as_deref())
                .map_err(fail)?;
            for o in objects.into_iter().filter(|o| o.kind.is_relation()) {
                if out.len() >= max_objects {
                    truncated = true;
                    break 'schemas;
                }
                let path = ObjectPath {
                    database: database.to_string(),
                    schema: schema.clone(),
                    name: o.name.clone(),
                };
                let columns = match conn.describe(&path) {
                    Ok(d) => d
                        .columns
                        .into_iter()
                        .map(|c| Column {
                            nullable: Some(c.nullable),
                            ..Column::new(c.name, c.data_type)
                        })
                        .collect(),
                    Err(e) => {
                        // Listed but not readable (permissions). Recording
                        // it without columns would look like every column
                        // was dropped, so it is left out, and the source
                        // is not marked complete.
                        problems.push(format!("{}: {e}", o.name));
                        continue;
                    }
                };
                let schema_s = schema.clone().unwrap_or_default();
                let location = if schema_s.is_empty() {
                    format!("{connection_name} · {database}")
                } else {
                    format!("{connection_name} · {database} · {schema_s}")
                };
                out.push(Asset {
                    key: keys::connection(connection_name, database, &schema_s, &o.name),
                    kind: if o.kind == DbKind::Table {
                        AssetKind::DbTable
                    } else {
                        AssetKind::DbView
                    },
                    name: o.name,
                    source: source.clone(),
                    location,
                    detail: match o.kind {
                        DbKind::Table => "table".into(),
                        DbKind::MaterializedView => "materialized view".into(),
                        _ => "view".into(),
                    },
                    description: String::new(),
                    columns,
                    row_estimate: None,
                });
            }
        }
        Ok((out, truncated, problems))
    };
    match run(conn) {
        Ok((assets, truncated, problems)) => Harvest {
            sources: vec![SourceScan {
                source,
                complete: problems.is_empty(),
                truncated,
                error: (!problems.is_empty()).then(|| {
                    format!(
                        "{} object(s) could not be described: {}",
                        problems.len(),
                        problems.join("; ")
                    )
                }),
            }],
            assets,
        },
        Err(e) => Harvest::failed(source, e.to_string()),
    }
}

/// The path of `p` inside the project, with `/`, or the path as given.
pub(crate) fn project_path(root: &Path, p: &Path) -> String {
    match p.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => p.display().to_string().replace('\\', "/"),
    }
}

/// The project's datasets, pipelines, recipes, notebooks and data-model
/// tables. Files that cannot be read are listed with what is wrong, so
/// the scan stays complete.
pub fn project(root: &Path, datasets: &[Dataset]) -> Harvest {
    let source = keys::PROJECT_SOURCE.to_string();
    let mut assets = Vec::new();
    let mut problems = Vec::new();
    let asset =
        |key: String, kind: AssetKind, name: String, location: String, detail: String| Asset {
            key,
            kind,
            name,
            source: source.clone(),
            location,
            detail,
            description: String::new(),
            columns: Vec::new(),
            row_estimate: None,
        };

    for d in datasets {
        let p = Path::new(&d.source_path);
        let shown = project_path(root, p);
        let mut detail = d.format.clone();
        // The path comes from the project's metadata, which a shared
        // project carries: a network path is not looked up, since on
        // Windows the lookup signs in to that server (HDS-088).
        if hds_file_engine::check_local_path(p).is_err() {
            detail.push_str(" · not on this computer (network share, device or URL): not opened");
        } else if !p.exists() {
            detail.push_str(" · file not found");
        }
        let mut a = asset(
            keys::file(&shown),
            AssetKind::File,
            d.name.clone(),
            shown,
            detail,
        );
        a.description = d.description.clone();
        assets.push(a);
    }

    match hds_runtime::files::list_pipelines(&root.join("pipelines")) {
        Ok(list) => {
            for p in list {
                let path = project_path(root, Path::new(&p.path));
                let detail = match &p.error {
                    Some(e) => format!("cannot be read: {e}"),
                    None => format!(
                        "{} activit{}",
                        p.activities,
                        if p.activities == 1 { "y" } else { "ies" }
                    ),
                };
                assets.push(asset(
                    keys::pipeline(&p.id),
                    AssetKind::Pipeline,
                    p.name,
                    path,
                    detail,
                ));
            }
        }
        Err(e) => problems.push(format!("pipelines: {e}")),
    }

    match hds_prep::list_recipes(&root.join("recipes")) {
        Ok(list) => {
            for r in list {
                let path = project_path(root, Path::new(&r.path));
                let detail = match &r.error {
                    Some(e) => format!("cannot be read: {e}"),
                    None => format!(
                        "from {} · {} step{}",
                        r.input,
                        r.steps,
                        if r.steps == 1 { "" } else { "s" }
                    ),
                };
                assets.push(asset(
                    keys::recipe(&r.id),
                    AssetKind::Recipe,
                    r.name,
                    path,
                    detail,
                ));
            }
        }
        Err(e) => problems.push(format!("recipes: {e}")),
    }

    let nb_dir = root.join("notebooks");
    match std::fs::read_dir(&nb_dir) {
        Ok(entries) => {
            let mut nbs: Vec<_> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ipynb"))
                .collect();
            nbs.sort();
            for p in nbs {
                let rel = project_path(root, &p);
                let name = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                assets.push(asset(
                    keys::notebook(&rel),
                    AssetKind::Notebook,
                    name,
                    rel,
                    "notebook".into(),
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => problems.push(format!("notebooks: {e}")),
    }

    let models_dir = root.join("models");
    match hds_modeler::list_models(&models_dir) {
        Ok(list) => {
            for m in list {
                if m.error.is_some() {
                    problems.push(format!("model {}: cannot be read", m.name));
                    continue;
                }
                let model = match hds_modeler::load_model(Path::new(&m.path)) {
                    Ok(model) => model,
                    Err(e) => {
                        problems.push(format!("model {}: {e}", m.name));
                        continue;
                    }
                };
                for e in &model.entities {
                    let table = match &e.schema {
                        Some(s) if !s.is_empty() => format!("{s}.{}", e.name),
                        _ => e.name.clone(),
                    };
                    let mut a = asset(
                        keys::model_table(&model.id, &table),
                        AssetKind::ModelTable,
                        e.name.clone(),
                        format!("model {}", model.name),
                        format!(
                            "designed table · {} column{}",
                            e.columns.len(),
                            if e.columns.len() == 1 { "" } else { "s" }
                        ),
                    );
                    a.description = e.description.clone();
                    a.columns = e
                        .columns
                        .iter()
                        .map(|c| Column {
                            nullable: Some(c.nullable),
                            description: c.description.clone(),
                            ..Column::new(c.name.clone(), c.data_type.clone())
                        })
                        .collect();
                    assets.push(a);
                }
            }
        }
        Err(e) => problems.push(format!("models: {e}")),
    }

    Harvest {
        sources: vec![SourceScan {
            source,
            // A folder that could not be listed would make its files look
            // missing: then the project is not marked complete.
            complete: problems.iter().all(|p| p.starts_with("model ")),
            truncated: false,
            error: (!problems.is_empty()).then(|| problems.join("; ")),
        }],
        assets,
    }
}

#[cfg(test)]
mod local_path_tests {
    use super::*;

    fn dataset(path: &str) -> Dataset {
        Dataset {
            id: path.into(),
            name: path.into(),
            source_path: path.into(),
            format: "csv".into(),
            description: String::new(),
            added_at: String::new(),
        }
    }

    /// C12: opening the Catalogue harvests the project's datasets. A
    /// dataset path from a shared project that names a network share is
    /// listed without being looked up. `//tmp` exists on Linux (it is
    /// `/tmp`), so a lookup would find it; on Windows the same lookup of
    /// `//host/share` signs in to `host` over SMB.
    #[test]
    fn network_dataset_paths_are_listed_without_a_lookup() {
        let root = tempfile::tempdir().expect("tempdir");
        let h = project(
            root.path(),
            &[
                dataset("//tmp"),
                dataset(r"\\attacker.example\s\orders.csv"),
                dataset(r"\??\UNC\attacker.example\s\orders.csv"),
                dataset("/no/such/dir/orders.csv"),
            ],
        );
        let detail = |name: &str| {
            h.assets
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.detail.clone())
                .expect(name)
        };
        for bad in [
            "//tmp",
            r"\\attacker.example\s\orders.csv",
            r"\??\UNC\attacker.example\s\orders.csv",
        ] {
            assert!(
                detail(bad).contains("not on this computer"),
                "{bad}: {}",
                detail(bad)
            );
        }
        assert!(detail("/no/such/dir/orders.csv").contains("file not found"));
    }
}
