//! Clusters (ADR-121 Amendment 3, E12).
//!
//! A cluster is a region over its hosts: any kind declaring `:REGION:
//! <relation>`. A placement relation may name a region node, as a VM names
//! the cluster it runs in before anyone knows its host. The node then sits
//! inside the region's hull, listed among its `members`, with no anchor to
//! it, and is no unanchored part.
//!
//! - **A host as well:** when the node also names a host through the same
//!   relation, that host must be one of the region's own members
//!   (`host-not-in-cluster`); the host still anchors it either way.
//! - **Another floor:** a node placed in a region drawn on another floor is
//!   not added to it (`region-on-other-floor`).
//! - **A region not drawn** (no members, or members on two floors) takes no
//!   one: the node is neither anchored nor unanchored, as before.

use std::collections::{BTreeMap, BTreeSet};

use super::inventory::InventoryError;
use super::{is_true, same_rel, FloorModel, KbNodes, MapPart};

/// Add each node placed in a region to the region, and name what cannot
/// stand.
pub(super) fn place(map: &KbNodes<'_>, part: &MapPart, model: &mut FloorModel) {
    let placing: Vec<&str> = map
        .ty
        .relations
        .iter()
        .filter(|rel| is_true(rel.decl.get("PLACEMENT")))
        .map(|rel| rel.decl.name.as_str())
        .collect();
    let here = |kb: &Option<String>| kb.as_deref().is_none_or(|k| k == map.kb);
    // node -> (relation, target) for each placement edge from a model node
    let mut placed: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for e in &part.edges {
        let rel = placing.iter().find(|p| same_rel(p, &e.edge.rel));
        if let (Some(rel), true) = (rel, part.floor_of.contains_key(&e.edge.src) && here(&e.kb)) {
            placed
                .entry(e.edge.src.as_str())
                .or_default()
                .push((rel, e.edge.dst.as_str()));
        }
    }
    let own: BTreeMap<String, BTreeSet<String>> = model
        .regions
        .iter()
        .map(|r| (r.id.clone(), r.members.iter().cloned().collect()))
        .collect();
    let mut errors = Vec::new();
    for (node, targets) in &placed {
        for (rel, region) in targets.iter().filter(|(_, t)| part.region_ids.contains(*t)) {
            let Some(r) = model.regions.iter_mut().find(|r| r.id == *region) else {
                continue;
            };
            if part.floor_of.get(*node) != Some(&r.floor) {
                errors.push(InventoryError::new(
                    node,
                    None,
                    "region-on-other-floor",
                    Some(region),
                ));
                continue;
            }
            let hosts = targets
                .iter()
                .filter(|(r2, t)| r2 == rel && part.floor_of.contains_key(*t));
            for (_, host) in hosts {
                if !own[*region].contains(*host) {
                    errors.push(InventoryError::new(
                        node,
                        None,
                        "host-not-in-cluster",
                        Some(host),
                    ));
                }
            }
            r.members.push(node.to_string());
            r.members.sort();
            r.members.dedup();
        }
    }
    model.inventory_errors.extend(errors);
}
