//! KB health report (Phase F): node/link counts, by-kind and by-rel-type
//! breakdowns, orphan detection, broken-link diagnosis, and hub ranking.
//! Node counts are Datalog over `nodes`; everything about edges is computed
//! from one edge set, read under a [`crate::PropertyEdgeReading`] (ADR-121
//! D1), so the default report and the `all` report are one computation.

use super::util::cozo_err;
use super::*;
use crate::store::{BrokenLinkInfo, BrokenLinkReason};
use std::collections::{HashMap, HashSet};

/// Incoming-link counts: one per distinct `(source, target)` pair, so a
/// source linking to a target under two relations counts once.
pub(crate) fn in_degree(edges: &[Link]) -> HashMap<String, usize> {
    let pairs: HashSet<(&str, &str)> = edges
        .iter()
        .map(|l| (l.dst.as_str(), l.src.as_str()))
        .collect();
    let mut map: HashMap<String, usize> = HashMap::new();
    for (dst, _) in pairs {
        *map.entry(dst.to_string()).or_default() += 1;
    }
    map
}

/// What a health report says about `edges`, given the titled nodes.
struct EdgeHealth {
    total_links: usize,
    by_rel_type: HashMap<String, usize>,
    orphan_ids: Vec<String>,
    broken_links: Vec<BrokenLinkInfo>,
    hub_nodes: Vec<(String, usize)>,
}

/// The edge half of a health report. `titled` is sorted, so orphans come in
/// id order; broken links come sorted by source, target and relation. A link
/// to an id in `anchors` (a place inside a node that one node holds, D10)
/// resolves to that node and is not broken.
fn edge_health(titled: &[String], edges: &[Link], anchors: &HashMap<String, String>) -> EdgeHealth {
    let mut by_rel_type: HashMap<String, usize> = HashMap::new();
    let mut linked: HashSet<&str> = HashSet::new();
    for l in edges {
        *by_rel_type.entry(l.rel_type.clone()).or_default() += 1;
        linked.insert(&l.src);
        linked.insert(&l.dst);
        // A link to an anchor links the node that holds it.
        if let Some(holder) = anchors.get(&l.dst) {
            linked.insert(holder);
        }
    }
    let exists: HashSet<&str> = titled.iter().map(String::as_str).collect();
    let mut broken: Vec<&Link> = edges
        .iter()
        .filter(|l| !exists.contains(l.dst.as_str()) && !anchors.contains_key(&l.dst))
        .collect();
    broken.sort_by(|a, b| (&a.src, &a.dst, &a.rel_type).cmp(&(&b.src, &b.dst, &b.rel_type)));
    EdgeHealth {
        total_links: edges.len(),
        by_rel_type,
        orphan_ids: titled
            .iter()
            .filter(|id| !linked.contains(id.as_str()))
            .cloned()
            .collect(),
        broken_links: broken
            .into_iter()
            .map(|l| BrokenLinkInfo {
                source: l.src.clone(),
                target: l.dst.clone(),
                rel_type: l.rel_type.clone(),
                reason: if l.dst.contains(':') || l.dst.len() > 3 {
                    BrokenLinkReason::TargetNotFound
                } else {
                    BrokenLinkReason::MalformedId
                },
            })
            .collect(),
        hub_nodes: crate::top_hubs(in_degree(edges).into_iter().collect()),
    }
}

impl CozoKbStore {
    /// Full (untruncated) node-id -> incoming-link-count map of `links`.
    /// `health_report`'s hubs are this map's top entries;
    /// `KbQueryLayer::linked_in_degree` returns it whole, because
    /// `FederatedQuery::health_report` sums true cross-instance in-degree
    /// before ranking (issue #474). `pub(crate)` so `CozoQueryLayer` (in
    /// `query.rs`) can call it.
    pub(crate) fn compute_in_degree_map(&self) -> Result<HashMap<String, usize>, KbStoreError> {
        self.in_degree_map(crate::PropertyEdgeReading::Declared)
    }

    /// [`Self::compute_in_degree_map`] under `reading`.
    pub(crate) fn in_degree_map(
        &self,
        reading: crate::PropertyEdgeReading,
    ) -> Result<HashMap<String, usize>, KbStoreError> {
        Ok(in_degree(&self.all_edges(reading)?))
    }

    /// The health report of `links`: what every type-unaware caller reads.
    pub fn health_report(&self) -> Result<HealthReport, KbStoreError> {
        self.health_report_for(crate::PropertyEdgeReading::Declared)
    }

    /// The health report under `reading` (ADR-121 D1): its counts, orphans,
    /// broken links and hubs are those of that reading's edges.
    pub fn health_report_for(
        &self,
        reading: crate::PropertyEdgeReading,
    ) -> Result<HealthReport, KbStoreError> {
        let mut titled: Vec<String> = self
            .run_immut("?[id] := *nodes{id, title}, title != ''")
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|row| row.first().and_then(|v| v.get_str()).map(str::to_string))
            .collect();
        titled.sort();

        // Nodes by kind
        let kind_result = self
            .run_immut("?[kind, id] := *nodes{id, kind, title}, title != ''")
            .map_err(cozo_err)?;
        let mut by_kind: HashMap<String, usize> = HashMap::new();
        for row in &kind_result.rows {
            if let Some(kind) = row.first().and_then(|v| v.get_str()) {
                *by_kind.entry(kind.to_string()).or_default() += 1;
            }
        }

        // Namespace counts (derived from node ID prefixes)
        let mut namespace_counts: HashMap<String, usize> = HashMap::new();
        for id in &titled {
            let ns = id.find(':').map_or("(none)", |colon| &id[..colon]);
            *namespace_counts.entry(ns.to_string()).or_default() += 1;
        }

        let anchors: HashMap<String, String> =
            self.anchor_report()?.resolvable_ids.into_iter().collect();
        let edges = edge_health(&titled, &self.all_edges(reading)?, &anchors);
        Ok(HealthReport {
            total_nodes: titled.len(),
            total_links: edges.total_links,
            namespace_counts,
            by_kind,
            by_rel_type: edges.by_rel_type,
            orphan_ids: edges.orphan_ids,
            broken_links: edges.broken_links,
            hub_nodes: edges.hub_nodes,
            by_instance: HashMap::new(),
        })
    }
}
