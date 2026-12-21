//! The part of the graph around one asset: what it comes from, up to a
//! number of steps, and what it feeds.

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{ColumnFlow, Edge, LineageGraph, Node};

type Links<'a> = BTreeMap<&'a str, Vec<&'a str>>;

/// A node and its distance from the focus: negative upstream, positive
/// downstream, 0 for the focus itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedNode {
    pub node: Node,
    pub depth: i32,
    /// Links of this node that lead past the shown depth.
    pub more_upstream: bool,
    pub more_downstream: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedGraph {
    pub focus: String,
    pub nodes: Vec<FocusedNode>,
    pub edges: Vec<Edge>,
    pub columns: Vec<ColumnFlow>,
    /// More nodes were reachable than `max_nodes`.
    pub truncated: bool,
    pub notes: Vec<String>,
}

/// The graph around `focus`, `up` steps upstream and `down` steps
/// downstream, with at most `max_nodes` nodes (nearest first). `None` if
/// the focus is not in the graph.
pub fn around(
    graph: &LineageGraph,
    focus: &str,
    up: u32,
    down: u32,
    max_nodes: usize,
) -> Option<FocusedGraph> {
    let by_key: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.key.as_str(), n)).collect();
    let focus_node = *by_key.get(focus)?;
    let mut ups: Links = BTreeMap::new();
    let mut downs: Links = BTreeMap::new();
    for e in &graph.edges {
        downs
            .entry(e.from.as_str())
            .or_default()
            .push(e.to.as_str());
        ups.entry(e.to.as_str()).or_default().push(e.from.as_str());
    }

    let mut depth: BTreeMap<&str, i32> = BTreeMap::new();
    depth.insert(focus_node.key.as_str(), 0);
    let mut truncated = false;
    // Breadth first in both directions at once, so the nearest nodes are
    // kept when there are too many.
    let mut queue: VecDeque<(&str, i32)> = VecDeque::from([(focus, 0)]);
    while let Some((k, d)) = queue.pop_front() {
        let steps: [(&Links, i32, bool); 2] = [
            (&ups, -1, d <= 0 && d.unsigned_abs() < up),
            (&downs, 1, d >= 0 && d.unsigned_abs() < down),
        ];
        for (map, dir, go) in steps {
            if !go {
                continue;
            }
            for next in map.get(k).into_iter().flatten() {
                if depth.contains_key(next) {
                    continue;
                }
                if depth.len() >= max_nodes {
                    truncated = true;
                    continue;
                }
                depth.insert(next, d + dir);
                queue.push_back((next, d + dir));
            }
        }
    }

    let edges: Vec<Edge> = graph
        .edges
        .iter()
        .filter(|e| depth.contains_key(e.from.as_str()) && depth.contains_key(e.to.as_str()))
        .cloned()
        .collect();
    let nodes = depth
        .iter()
        .filter_map(|(k, d)| {
            let n = by_key.get(k)?;
            let more_upstream = ups
                .get(k)
                .is_some_and(|v| v.iter().any(|u| !depth.contains_key(u)));
            let more_downstream = downs
                .get(k)
                .is_some_and(|v| v.iter().any(|u| !depth.contains_key(u)));
            Some(FocusedNode {
                node: (*n).clone(),
                depth: *d,
                more_upstream,
                more_downstream,
            })
        })
        .collect();
    let columns = graph
        .columns
        .iter()
        .filter(|c| depth.contains_key(c.from.as_str()) && depth.contains_key(c.to.as_str()))
        .cloned()
        .collect();
    Some(FocusedGraph {
        focus: focus.to_string(),
        nodes,
        edges,
        columns,
        truncated,
        notes: graph.notes.clone(),
    })
}
