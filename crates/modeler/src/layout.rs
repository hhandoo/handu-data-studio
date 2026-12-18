//! Automatic layout: parents in the left columns, children to their right
//! (a longest-path layering of the foreign-key graph), each column stacked
//! top to bottom. Card sizes mirror the canvas in the desktop app.

use std::collections::HashMap;

use crate::model::{Cardinality, DataModel, Point};

pub const CARD_WIDTH: f64 = 240.0;
pub const CARD_HEADER: f64 = 36.0;
pub const CARD_ROW: f64 = 24.0;
pub const CARD_PADDING: f64 = 8.0;
pub const GAP_X: f64 = 120.0;
pub const GAP_Y: f64 = 48.0;
pub const GRID: f64 = 16.0;

pub fn card_height(columns: usize) -> f64 {
    CARD_HEADER + CARD_ROW * columns.max(1) as f64 + CARD_PADDING
}

fn snap(v: f64) -> f64 {
    (v / GRID).round() * GRID
}

pub fn auto_layout(model: &mut DataModel) {
    let n = model.entities.len();
    let index: HashMap<String, usize> = model
        .entities
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let edges: Vec<(usize, usize)> = model
        .relationships
        .iter()
        .filter(|r| r.cardinality != Cardinality::ManyToMany)
        .filter_map(|r| Some((*index.get(&r.parent)?, *index.get(&r.child)?)))
        .filter(|(p, c)| p != c)
        .collect();
    // Longest path from a root, bounded by n iterations so cycles terminate.
    let mut layer = vec![0usize; n];
    for _ in 0..n {
        let mut changed = false;
        for &(p, c) in &edges {
            if layer[c] < layer[p] + 1 && layer[p] + 1 < n.max(1) {
                layer[c] = layer[p] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut columns: Vec<Vec<usize>> = Vec::new();
    for i in 0..n {
        if columns.len() <= layer[i] {
            columns.resize(layer[i] + 1, Vec::new());
        }
        columns[layer[i]].push(i);
    }
    // Order each column by the average row of its parents to reduce crossings.
    let mut row_of = vec![0.0f64; n];
    for (ci, col) in columns.iter_mut().enumerate() {
        if ci > 0 {
            let key = |i: &usize| {
                let parents: Vec<f64> = edges
                    .iter()
                    .filter(|(_, c)| c == i)
                    .map(|(p, _)| row_of[*p])
                    .collect();
                if parents.is_empty() {
                    f64::MAX
                } else {
                    parents.iter().sum::<f64>() / parents.len() as f64
                }
            };
            col.sort_by(|a, b| key(a).total_cmp(&key(b)).then(a.cmp(b)));
        }
        for (ri, &i) in col.iter().enumerate() {
            row_of[i] = ri as f64;
        }
    }
    for (ci, col) in columns.iter().enumerate() {
        let mut y = 0.0;
        for &i in col {
            let e = &mut model.entities[i];
            e.position = Point {
                x: snap(ci as f64 * (CARD_WIDTH + GAP_X)),
                y: snap(y),
            };
            y += card_height(e.columns.len()) + GAP_Y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_support::shop;

    #[test]
    fn parents_are_left_of_children_and_cards_do_not_overlap() {
        let mut m = shop();
        m.entities.reverse();
        auto_layout(&mut m);
        let c = m.entity("e1").expect("customers").position;
        let o = m.entity("e2").expect("orders").position;
        assert!(c.x < o.x);
        assert_eq!(c.x % GRID, 0.0);

        // Unrelated tables stack in one column without overlapping.
        m.relationships.clear();
        auto_layout(&mut m);
        let a = &m.entities[0];
        let b = &m.entities[1];
        assert_eq!(a.position.x, b.position.x);
        assert!(b.position.y >= a.position.y + card_height(a.columns.len()));
    }

    #[test]
    fn cycles_terminate() {
        let mut m = shop();
        let mut back = m.relationships[0].clone();
        back.id = "r9".into();
        std::mem::swap(&mut back.parent, &mut back.child);
        m.relationships.push(back);
        auto_layout(&mut m);
    }
}
