//! Reverse engineering: a model from a live database's tables and keys.

use hds_connectors::{
    Connector, ConnectorResult, ConstraintKind, ObjectKind, ObjectPath, TableDetails,
};

use crate::layout::auto_layout;
use crate::model::{
    Cardinality, Column, ColumnPair, DataModel, Dialect, Entity, EntityRole, Point, RefAction,
    Relationship,
};

/// Upper bound on tables read in one import, so a huge catalogue cannot make
/// the UI wait indefinitely; the caller is told when it was reached.
pub const MAX_TABLES: usize = 500;

pub struct ReverseResult {
    pub model: DataModel,
    /// Tables that were skipped because [`MAX_TABLES`] was reached.
    pub truncated: usize,
    /// Foreign keys whose referenced table was not imported.
    pub unresolved_foreign_keys: Vec<String>,
}

/// Read every table of `database`/`schema` (or only `tables` when given) and
/// build a physical model with their columns, keys and foreign keys.
pub fn reverse_engineer(
    conn: &mut dyn Connector,
    database: &str,
    schema: Option<&str>,
    tables: Option<&[String]>,
    model_id: &str,
    model_name: &str,
) -> ConnectorResult<ReverseResult> {
    let mut names: Vec<String> = conn
        .list_objects(database, schema)?
        .into_iter()
        .filter(|o| o.kind == ObjectKind::Table)
        .map(|o| o.name)
        .filter(|n| tables.is_none_or(|t| t.iter().any(|x| x == n)))
        .collect();
    names.sort();
    let truncated = names.len().saturating_sub(MAX_TABLES);
    names.truncate(MAX_TABLES);
    let mut described = Vec::with_capacity(names.len());
    for name in names {
        let path = ObjectPath {
            database: database.into(),
            schema: schema.map(str::to_string),
            name: name.clone(),
        };
        described.push((name, conn.describe(&path)?));
    }
    let dialect = Dialect::from_driver(conn.driver());
    let (model, unresolved) = build_model(model_id, model_name, dialect, schema, &described);
    Ok(ReverseResult {
        model,
        truncated,
        unresolved_foreign_keys: unresolved,
    })
}

/// The pure part of [`reverse_engineer`], separated for testing.
pub fn build_model(
    model_id: &str,
    model_name: &str,
    dialect: Dialect,
    schema: Option<&str>,
    tables: &[(String, TableDetails)],
) -> (DataModel, Vec<String>) {
    let mut model = DataModel::new(model_id, model_name, dialect);
    model.description = "Imported from the database".into();
    let keep_schema = dialect != Dialect::Sqlite;
    for (ti, (name, details)) in tables.iter().enumerate() {
        let entity_id = format!("e{}", ti + 1);
        let pk_cols: Vec<&str> = details
            .constraints
            .iter()
            .find(|c| c.kind == ConstraintKind::PrimaryKey)
            .map(|c| c.columns.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let unique_single: Vec<&str> = details
            .constraints
            .iter()
            .filter(|c| c.kind == ConstraintKind::Unique && c.columns.len() == 1)
            .map(|c| c.columns[0].as_str())
            .chain(
                details
                    .indexes
                    .iter()
                    .filter(|i| i.unique && !i.primary && i.columns.len() == 1)
                    .map(|i| i.columns[0].as_str()),
            )
            .collect();
        let columns = details
            .columns
            .iter()
            .enumerate()
            .map(|(ci, c)| Column {
                id: format!("{entity_id}c{}", ci + 1),
                name: c.name.clone(),
                data_type: if c.data_type.trim().is_empty() {
                    "text".into()
                } else {
                    c.data_type.clone()
                },
                nullable: c.nullable,
                primary_key: c.primary_key || pk_cols.contains(&c.name.as_str()),
                unique: unique_single.contains(&c.name.as_str()),
                default_value: c
                    .default_value
                    .clone()
                    .filter(|d| crate::validate::fragment_problem(d).is_none()),
                expression: None,
                description: String::new(),
            })
            .collect();
        model.entities.push(Entity {
            id: entity_id,
            name: name.clone(),
            schema: if keep_schema {
                schema.map(str::to_string)
            } else {
                None
            },
            role: EntityRole::Table,
            description: String::new(),
            columns,
            position: Point::default(),
        });
    }

    let mut unresolved = Vec::new();
    let mut rel_n = 0;
    for (ti, (name, details)) in tables.iter().enumerate() {
        for fk in details
            .constraints
            .iter()
            .filter(|c| c.kind == ConstraintKind::ForeignKey)
        {
            let Some(target) = fk.referenced_table.as_deref() else {
                continue;
            };
            let child = &model.entities[ti];
            let Some(parent) = resolve_table(&model, target) else {
                unresolved.push(format!("{name} → {target}"));
                continue;
            };
            // SQLite omits the referenced columns when the key is the parent's primary key.
            let parent_cols: Vec<String> = if fk.referenced_columns.is_empty() {
                parent
                    .primary_key()
                    .iter()
                    .map(|c| c.name.clone())
                    .collect()
            } else {
                fk.referenced_columns.clone()
            };
            let pairs: Option<Vec<ColumnPair>> = fk
                .columns
                .iter()
                .zip(parent_cols.iter())
                .map(|(c, p)| {
                    Some(ColumnPair {
                        parent: parent.column_by_name(p)?.id.clone(),
                        child: child.column_by_name(c)?.id.clone(),
                    })
                })
                .collect();
            let Some(pairs) = pairs.filter(|p| !p.is_empty() && p.len() == fk.columns.len()) else {
                unresolved.push(format!("{name} → {target}"));
                continue;
            };
            // The foreign key is unique when it is the whole primary key or a unique column.
            let child_pk: Vec<&str> = child.primary_key().iter().map(|c| c.id.as_str()).collect();
            let fk_ids: Vec<&str> = pairs.iter().map(|p| p.child.as_str()).collect();
            let one_to_one = (fk_ids.len() == child_pk.len()
                && fk_ids.iter().all(|id| child_pk.contains(id)))
                || (fk_ids.len() == 1 && child.column(fk_ids[0]).is_some_and(|c| c.unique));
            rel_n += 1;
            let rel = Relationship {
                id: format!("r{rel_n}"),
                name: if fk.name.starts_with("foreign key ") {
                    String::new()
                } else {
                    fk.name.clone()
                },
                parent: parent.id.clone(),
                child: child.id.clone(),
                cardinality: if one_to_one {
                    Cardinality::OneToOne
                } else {
                    Cardinality::OneToMany
                },
                columns: pairs,
                on_delete: on_delete(&fk.definition),
            };
            model.relationships.push(rel);
        }
    }
    auto_layout(&mut model);
    (model, unresolved)
}

fn on_delete(definition: &str) -> RefAction {
    let d = definition.to_ascii_uppercase();
    if d.contains("ON DELETE CASCADE") {
        RefAction::Cascade
    } else if d.contains("ON DELETE SET NULL") {
        RefAction::SetNull
    } else if d.contains("ON DELETE RESTRICT") {
        RefAction::Restrict
    } else {
        RefAction::NoAction
    }
}

/// Engines report referenced tables bare (`customers`) or qualified
/// (`sales.customers`); match on the full name first, then on the last part.
fn resolve_table<'a>(model: &'a DataModel, reference: &str) -> Option<&'a Entity> {
    let reference = reference.trim_matches('"').trim_matches('`');
    if let Some((schema, name)) = reference.rsplit_once('.')
        && let Some(e) = model.entities.iter().find(|e| {
            e.name.eq_ignore_ascii_case(name.trim_matches('"'))
                && e.schema
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(schema.trim_matches('"')))
        })
    {
        return Some(e);
    }
    let last = reference
        .rsplit('.')
        .next()
        .unwrap_or(reference)
        .trim_matches('"');
    model
        .entities
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(last))
}
