//! Reading a KB's store as the projection's input (ADR-123 D10), shared by
//! every surface that projects a store: the editor's `kb_verify` and the
//! daemon's periodic checks (D11). Behind the `kb` feature, so the rest of
//! the crate stays pure and free of the store.
//!
//! The read is whole or says why not: a node the bulk load skipped is
//! fetched alone, and one that does not read marks the input incomplete,
//! which drops every closure claim.

use std::collections::{BTreeMap, BTreeSet};

use mae_kb::{CozoKbStore, KbStore, Node};

use crate::project::{KbLink, KbNode, KbNodes, NODES_FORMAT};

/// Project `store` through `mapping` at `instant`, as
/// [`crate::api::project_json`] does over nodes a caller supplies. `incomplete`
/// names what the caller already knows makes the read less than whole (an
/// attached KB's files, say); the read adds its own reasons.
pub fn project_store(
    store: &dyn KbStore,
    mapping: &str,
    instant: i64,
    incomplete: Vec<String>,
) -> Result<String, String> {
    let (nodes, mut why) = read_whole(store)?;
    why.extend(incomplete);
    let input = serde_json::to_string(&kb_nodes(&nodes, why)).map_err(|e| e.to_string())?;
    crate::api::project_json(&input, mapping, instant)
}

/// Every node of `store`, and why the read was not whole if it was not.
/// The bulk load skips rows it cannot read without saying so; every id it
/// missed is fetched alone, and one that does not read marks the input
/// incomplete, which drops every closure claim (ADR-123 D10).
pub fn read_whole(store: &dyn KbStore) -> Result<(Vec<Node>, Vec<String>), String> {
    let nodes = store.load_all().map_err(|e| format!("kb_verify: {e}"))?;
    // Every row, not `list_ids`: both it and the bulk load skip a node whose
    // title is empty, which `get_node` still returns.
    let (ids, mut incomplete) = match store.raw_query("?[id] := *nodes{id}") {
        Ok((_, rows)) => (
            rows.into_iter()
                .filter_map(|r| r.into_iter().next())
                .map(|id| id.trim_matches('"').to_string())
                .collect(),
            Vec::new(),
        ),
        Err(e) => (
            store
                .list_ids(None)
                .map_err(|e| format!("kb_verify: {e}"))?,
            vec![format!("the store's rows could not be listed: {e}")],
        ),
    };
    let (nodes, missing) = reconcile(nodes, &ids, |id| {
        store.get_node(id).map_err(|e| e.to_string())
    });
    incomplete.extend(missing);
    Ok((nodes, incomplete))
}

/// `nodes` plus every id in `ids` they lack, fetched by `get`: one that is
/// gone was deleted meanwhile; one that fails makes the read incomplete.
fn reconcile(
    mut nodes: Vec<Node>,
    ids: &[String],
    get: impl Fn(&str) -> Result<Option<Node>, String>,
) -> (Vec<Node>, Vec<String>) {
    let loaded: BTreeSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut incomplete = Vec::new();
    for id in ids.iter().filter(|id| !loaded.contains(*id)) {
        match get(id) {
            Ok(Some(n)) => nodes.push(n),
            Ok(None) => {}
            Err(e) => incomplete.push(format!("node {id:?} could not be read: {e}")),
        }
    }
    (nodes, incomplete)
}

/// The projection's view of the nodes: ids, tags, properties, and every
/// edge derived from each node's own text, by the store's own derivation
/// rather than its cached link rows (which a stale or unparseable row can
/// silently shorten).
pub fn kb_nodes(nodes: &[Node], incomplete: Vec<String>) -> KbNodes {
    let nodes = nodes
        .iter()
        .map(|n| {
            let mut links: BTreeSet<(String, String)> = CozoKbStore::derived_links(n)
                .into_iter()
                .map(|(dst, rel, _, _)| (dst, rel))
                .collect();
            links.extend(
                CozoKbStore::derived_prop_links(n)
                    .edges
                    .into_iter()
                    .map(|e| (e.dst, e.rel_type)),
            );
            KbNode {
                id: n.id.clone(),
                kind: written_kind(n),
                tags: n.tags.clone(),
                properties: n.properties.clone().into_iter().collect::<BTreeMap<_, _>>(),
                links: links
                    .into_iter()
                    .map(|(dst, rel)| KbLink { dst, rel })
                    .collect(),
            }
        })
        .collect();
    KbNodes {
        format: NODES_FORMAT.into(),
        nodes,
        incomplete,
    }
}

/// The node's kind as written, only when it is known and still names the
/// stored kind (as [`Node::kind_str`] trusts it); never the enum's spelling,
/// which reads a domain kind back as `note` (ADR-114 D1, ADR-123 D10).
fn written_kind(n: &Node) -> Option<String> {
    n.kind_written
        .as_ref()
        .filter(|w| mae_kb::NodeKind::from_str_lossy(w) == n.kind)
        .cloned()
}

#[cfg(test)]
#[path = "kb_tests.rs"]
mod tests;
