//! Relationship suggestions from naming and type heuristics, and resolution
//! of many-to-many relationships into bridge tables.
//!
//! Suggestions are only proposals: the app shows them as such and adds one
//! only when the user accepts it.

use serde::{Deserialize, Serialize};

use crate::layout::{CARD_WIDTH, GAP_X};
use crate::model::{
    Cardinality, Column, ColumnPair, DataModel, Entity, EntityRole, Point, Relationship,
};
use crate::types;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub parent: String,
    pub child: String,
    pub parent_column: String,
    pub child_column: String,
    pub cardinality: Cardinality,
    /// Why this was proposed, for the user.
    pub reason: String,
}

fn singular(name: &str) -> String {
    let n = name.to_lowercase();
    if let Some(stem) = n.strip_suffix("ies") {
        format!("{stem}y")
    } else if n.ends_with("sses")
        || n.ends_with("xes")
        || n.ends_with("ches")
        || n.ends_with("shes")
    {
        n[..n.len() - 2].to_string()
    } else if let Some(stem) = n
        .strip_suffix('s')
        .filter(|s| !s.ends_with('s') && !s.ends_with('u'))
    {
        stem.to_string()
    } else {
        n
    }
}

/// The table a column name points at: `customer_id`, `customerId` and
/// `customerid` all name `customer`.
fn referenced_stem(column: &str) -> Option<String> {
    let lower = column.to_lowercase();
    let stem = lower
        .strip_suffix("_id")
        .or_else(|| column.strip_suffix("Id").map(|_| &lower[..lower.len() - 2]))
        .or_else(|| lower.strip_suffix("id").filter(|s| s.len() >= 3))?;
    let stem = stem.trim_end_matches('_');
    (!stem.is_empty()).then(|| stem.to_string())
}

/// Whether the column already is a foreign key of some relationship.
fn already_related(model: &DataModel, child: &Entity, child_col: &Column) -> bool {
    model
        .relationships
        .iter()
        .any(|r| r.child == child.id && r.columns.iter().any(|p| p.child == child_col.id))
}

pub fn suggest_relationships(model: &DataModel) -> Vec<Suggestion> {
    let mut out = Vec::new();
    for parent in &model.entities {
        let pk = parent.primary_key();
        let [key] = pk.as_slice() else { continue };
        let parent_name = singular(&parent.name);
        for child in &model.entities {
            if child.id == parent.id {
                continue;
            }
            for col in &child.columns {
                if col.expression.is_some() || already_related(model, child, col) {
                    continue;
                }
                let by_stem = referenced_stem(&col.name)
                    .is_some_and(|s| s == parent_name || s == parent.name.to_lowercase());
                let by_key_name = col.name.eq_ignore_ascii_case(&key.name)
                    && !key.name.eq_ignore_ascii_case("id");
                if !(by_stem || by_key_name) || !types::compatible(&col.data_type, &key.data_type) {
                    continue;
                }
                let child_pk: Vec<&Column> = child.primary_key();
                let one_to_one = (child_pk.len() == 1 && child_pk[0].id == col.id) || col.unique;
                out.push(Suggestion {
                    parent: parent.id.clone(),
                    child: child.id.clone(),
                    parent_column: key.id.clone(),
                    child_column: col.id.clone(),
                    cardinality: if one_to_one {
                        Cardinality::OneToOne
                    } else {
                        Cardinality::OneToMany
                    },
                    reason: if by_stem {
                        format!(
                            "{}.{} looks like a reference to {}",
                            child.name, col.name, parent.name
                        )
                    } else {
                        format!(
                            "{}.{} has the same name as the key of {}",
                            child.name, col.name, parent.name
                        )
                    },
                });
            }
        }
    }
    out
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BridgeError {
    #[error("the relationship does not exist or is not many-to-many")]
    NotManyToMany,
    #[error("{0} has no primary key, so a bridge table cannot reference it")]
    NoPrimaryKey(String),
}

/// Replace many-to-many relationship `rel_id` with a bridge table holding the
/// keys of both sides and two one-to-many relationships into it.
pub fn resolve_many_to_many(model: &mut DataModel, rel_id: &str) -> Result<String, BridgeError> {
    let rel = model
        .relationships
        .iter()
        .find(|r| r.id == rel_id && r.cardinality == Cardinality::ManyToMany)
        .cloned()
        .ok_or(BridgeError::NotManyToMany)?;
    let a = model
        .entity(&rel.parent)
        .cloned()
        .ok_or(BridgeError::NotManyToMany)?;
    let b = model
        .entity(&rel.child)
        .cloned()
        .ok_or(BridgeError::NotManyToMany)?;
    for e in [&a, &b] {
        if e.primary_key().is_empty() {
            return Err(BridgeError::NoPrimaryKey(e.name.clone()));
        }
    }
    let bridge_id = model.fresh_id("e");
    let mut bridge = Entity {
        id: bridge_id.clone(),
        name: unique_name(model, &format!("{}_{}", a.name, b.name)),
        schema: a.schema.clone(),
        role: EntityRole::Bridge,
        description: format!("Bridge between {} and {}", a.name, b.name),
        columns: Vec::new(),
        position: Point {
            x: (a.position.x + b.position.x) / 2.0,
            y: a.position.y.max(b.position.y) + CARD_WIDTH / 2.0 + GAP_X,
        },
    };
    let mut rels = Vec::new();
    for side in [&a, &b] {
        let mut pairs = Vec::new();
        for key in side.primary_key() {
            let id = format!("{bridge_id}c{}", bridge.columns.len() + 1);
            let mut name = format!("{}_{}", singular(&side.name), key.name);
            if bridge
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&name))
            {
                name = format!("{}_{}", side.name, key.name);
            }
            bridge.columns.push(Column {
                primary_key: true,
                nullable: false,
                ..Column::new(id.clone(), name, key.data_type.clone())
            });
            pairs.push(ColumnPair {
                parent: key.id.clone(),
                child: id,
            });
        }
        rels.push(Relationship {
            id: String::new(),
            name: String::new(),
            parent: side.id.clone(),
            child: bridge_id.clone(),
            cardinality: Cardinality::OneToMany,
            columns: pairs,
            on_delete: crate::model::RefAction::Cascade,
        });
    }
    model.relationships.retain(|r| r.id != rel_id);
    model.entities.push(bridge);
    for mut r in rels {
        r.id = model.fresh_id("r");
        model.relationships.push(r);
    }
    Ok(bridge_id)
}

fn unique_name(model: &DataModel, base: &str) -> String {
    let mut name = base.to_string();
    let mut n = 2;
    while model
        .entities
        .iter()
        .any(|e| e.name.eq_ignore_ascii_case(&name))
    {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::tests_support::shop;

    #[test]
    fn suggests_references_by_name_and_skips_existing_ones() {
        let mut m = shop();
        assert!(suggest_relationships(&m).is_empty(), "already related");
        m.relationships.clear();
        let s = suggest_relationships(&m);
        assert_eq!(s.len(), 1);
        assert_eq!(
            (s[0].parent.as_str(), s[0].child_column.as_str()),
            ("e1", "c4")
        );
        assert_eq!(s[0].cardinality, Cardinality::OneToMany);

        // Type mismatches are not proposed.
        m.entities[1].columns[1].data_type = "text".into();
        assert!(suggest_relationships(&m).is_empty());
    }

    #[test]
    fn stems() {
        assert_eq!(referenced_stem("customer_id").as_deref(), Some("customer"));
        assert_eq!(referenced_stem("customerId").as_deref(), Some("customer"));
        assert_eq!(referenced_stem("id"), None);
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("addresses"), "address");
        assert_eq!(singular("status"), "status");
    }

    #[test]
    fn many_to_many_becomes_a_bridge_with_a_composite_key() {
        let mut m = shop();
        m.relationships[0].cardinality = Cardinality::ManyToMany;
        m.relationships[0].columns.clear();
        let id = resolve_many_to_many(&mut m, "r1").expect("bridge");
        let bridge = m.entity(&id).expect("bridge entity");
        assert_eq!(bridge.name, "customers_orders");
        assert_eq!(bridge.role, EntityRole::Bridge);
        let names: Vec<_> = bridge.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["customer_id", "order_id"]);
        assert!(bridge.columns.iter().all(|c| c.primary_key && !c.nullable));
        assert_eq!(m.relationships.len(), 2);
        assert!(
            m.relationships
                .iter()
                .all(|r| r.child == id && r.cardinality == Cardinality::OneToMany)
        );
        assert!(
            crate::validate::validate(&m).is_empty(),
            "{:?}",
            crate::validate::validate(&m)
        );
        assert!(crate::ddl::generate(&m).is_ok());

        assert_eq!(
            resolve_many_to_many(&mut m, "r1"),
            Err(BridgeError::NotManyToMany)
        );
    }
}
