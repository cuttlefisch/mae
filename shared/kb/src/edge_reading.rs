//! The in-memory KB's edges under a [`PropertyEdgeReading`] (ADR-121 D1).
//!
//! The in-memory KB keeps one reverse index, `links_in`, of body links. A
//! property edge is derived on demand from the node, by the same functions a
//! store writes its rows with, so the two cannot disagree: no second index is
//! kept in step through every write path. Only the opt-in `all` reading pays
//! for that derivation.

use crate::{node_edges, KnowledgeBase, Link, Node, PropertyEdgeReading};
use std::collections::{HashMap, HashSet};

impl KnowledgeBase {
    /// `id`'s outgoing edges under `reading`: what a store holding this KB
    /// returns from `edges_from`.
    pub fn edges_from(&self, id: &str, reading: PropertyEdgeReading) -> Vec<Link> {
        self.nodes
            .get(id)
            .map(|n| node_edges(n, reading))
            .unwrap_or_default()
    }

    /// `id`'s incoming edges under `reading`, sorted by source and relation.
    /// The `all` reading scans every node: no index holds property edges.
    pub fn edges_to(&self, id: &str, reading: PropertyEdgeReading) -> Vec<Link> {
        let sources: Vec<&Node> = match reading {
            PropertyEdgeReading::Declared => self
                .links_in
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|s| self.nodes.get(s))
                .collect(),
            PropertyEdgeReading::All => self.nodes.values().collect(),
        };
        let mut out: Vec<Link> = sources
            .into_iter()
            .flat_map(|n| node_edges(n, reading))
            .filter(|l| l.dst == id)
            .collect();
        out.sort_by(|a, b| (&a.src, &a.rel_type).cmp(&(&b.src, &b.rel_type)));
        out
    }

    /// Every edge under `reading`, by source id.
    pub fn all_edges(&self, reading: PropertyEdgeReading) -> Vec<Link> {
        let mut ids: Vec<&String> = self.nodes.keys().collect();
        ids.sort();
        ids.into_iter()
            .flat_map(|id| node_edges(&self.nodes[id], reading))
            .collect()
    }

    /// The graph view's adjacency under `reading`.
    pub(crate) fn adjacency(&self, reading: PropertyEdgeReading) -> Adjacency<'_> {
        let extra = match reading {
            PropertyEdgeReading::Declared => None,
            PropertyEdgeReading::All => Some(self.property_adjacency()),
        };
        Adjacency { kb: self, extra }
    }

    /// The property-edge targets no body link of the same node reaches, and
    /// their reverse.
    fn property_adjacency(&self) -> Extra {
        let mut extra = Extra::default();
        let mut ids: Vec<&String> = self.nodes.keys().collect();
        ids.sort();
        for id in ids {
            let node = &self.nodes[id];
            let mut seen: HashSet<String> = node.links().into_iter().collect();
            for e in crate::CozoKbStore::derived_prop_links(node).edges {
                if seen.insert(e.dst.clone()) {
                    extra.inc.entry(e.dst.clone()).or_default().push(id.clone());
                    extra
                        .out
                        .entry(id.clone())
                        .or_default()
                        .push((e.dst, e.rel_type, e.weight));
                }
            }
        }
        extra
    }
}

#[derive(Default)]
struct Extra {
    out: HashMap<String, Vec<(String, String, f64)>>,
    inc: HashMap<String, Vec<String>>,
}

/// The graph view's adjacency: one edge per `(source, target)`, the body's
/// first (as `Node::links_typed`), then, under the `all` reading, each
/// property edge to a target the body does not link. Under `declared` it is
/// exactly `Node::links_typed`, `Node::links` and `links_in`.
pub(crate) struct Adjacency<'a> {
    kb: &'a KnowledgeBase,
    extra: Option<Extra>,
}

impl Adjacency<'_> {
    /// `node`'s outgoing `(target, rel_type, weight)`.
    pub(crate) fn out_typed(&self, node: &Node) -> Vec<(String, String, f64)> {
        let mut out = node.links_typed();
        if let Some(more) = self.extra.as_ref().and_then(|x| x.out.get(&node.id)) {
            out.extend(more.iter().cloned());
        }
        out
    }

    /// `node`'s outgoing targets.
    pub(crate) fn out_ids(&self, node: &Node) -> Vec<String> {
        let mut out = node.links();
        if let Some(more) = self.extra.as_ref().and_then(|x| x.out.get(&node.id)) {
            out.extend(more.iter().map(|(dst, _, _)| dst.clone()));
        }
        out
    }

    /// The sources linking to `id`.
    pub(crate) fn in_ids(&self, id: &str) -> Vec<String> {
        let mut out = self.kb.links_in.get(id).cloned().unwrap_or_default();
        if let Some(more) = self.extra.as_ref().and_then(|x| x.inc.get(id)) {
            out.extend(more.iter().cloned());
        }
        out
    }

    /// Outgoing plus incoming edges of `id`.
    pub(crate) fn degree(&self, id: &str) -> usize {
        let out = self.kb.nodes.get(id).map_or(0, |n| self.out_ids(n).len());
        out + self.in_ids(id).len()
    }
}
