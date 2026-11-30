//! A hosted KB's anchors: the ids a node's text holds inside it (a seeded
//! file's headline `:ID:`s), so a lookup of one finds the node that holds it
//! (ADR-121 D10, the daemon's side of the anchor index).
//!
//! The editor's store indexes anchors as it writes nodes. The daemon cannot
//! rely on that store: a hub KB has a Cozo projection only when the host's
//! registry has a row for it, and seeding writes none. So the daemon derives
//! claims from the node documents themselves, for every KB it can read:
//!
//! - **Derived by the store's own rule** ([`mae_kb::CozoKbStore::anchors_of`]),
//!   so editor and daemon agree on what an anchor is.
//! - **Incremental**: each node's claims carry the document's WAL high-water
//!   they were derived at ([`RULE`] too). A refresh re-derives exactly the
//!   nodes whose high-water moved, whoever wrote them: this daemon, the seed,
//!   or an older daemon that never touched these tables. The high-water is
//!   read *before* the content, so a write landing in between leaves the
//!   older mark and is re-derived next time.
//! - **Never trusted alone**: a claim keeps the sha256 of the text it was
//!   read from, and a lookup keeps it only while the node's current text has
//!   that sha. A stale claim is a miss, never a wrong node.
//! - **One answer or none**: a node's own id is never an anchor; one fresh
//!   claimant resolves; two or more are a conflict, reported, never picked.
//!
//! @ai-caution: [kb-access] Every function here reads a KB the caller has
//! already been admitted to (`load_gated`) and the collection it loaded. An
//! end-to-end encrypted KB has no anchors here: the daemon cannot read its
//! text. Callers refuse it before calling.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mae_kb::{AnchorLookup, CozoKbStore, Node, NodeKind, NodeSource};
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};
use sha2::{Digest, Sha256};

use crate::doc_store::DocStore;

/// The derivation rule's version: bump it when what counts as a node's
/// anchor changes, and every node is re-derived at its next refresh.
pub const RULE: i64 = 1;

/// What a refresh did, counts only. `failed` nodes could not be read; they
/// keep no mark, so the next refresh tries them again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refreshed {
    pub nodes: usize,
    pub derived: usize,
    pub forgotten: usize,
    pub failed: usize,
}

/// The text a node's claims are read from, hashed: its body and any
/// continuation, as [`CozoKbStore::anchors_of`] reads them.
fn text_sha(node: &Node) -> String {
    let mut h = Sha256::new();
    h.update(node.body.as_bytes());
    h.update([0u8]);
    h.update(node.continuation_text().as_bytes());
    hex::encode(h.finalize())
}

/// A node as its document holds it now.
async fn current(doc_store: &DocStore, kb_id: &str, node_id: &str) -> Result<Node, String> {
    let name = mae_sync::kb_node_doc_name(kb_id, node_id);
    let state = doc_store
        .encode_state(&name)
        .await
        .map_err(|e| format!("{node_id}: {e}"))?;
    let doc = KbNodeDoc::from_bytes(&state).map_err(|e| format!("{node_id}: {e}"))?;
    Ok(Node::from_crdt_doc(
        &doc,
        NodeKind::Note,
        NodeSource::Federation,
    ))
}

/// Bring `kb_id`'s claims up to date with its node documents: re-derive the
/// nodes written since their mark, and forget the nodes it no longer holds.
/// A node that cannot be read is counted, not fatal; the KB is recorded as
/// current only when every node was.
pub async fn refresh(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Result<Refreshed, String> {
    // Read before anything else: a write after this is seen by the next one.
    let gen = doc_store.kb_generation(kb_id);
    let ids: BTreeSet<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    let marks: HashMap<String, (u64, i64)> = doc_store
        .node_anchors_derived(kb_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(n, wal, rule)| (n, (wal, rule)))
        .collect();
    // One read for every node's high-water, before any content is read.
    let prefix = mae_sync::kb_node_doc_name(kb_id, "");
    let waters: HashMap<String, u64> = doc_store
        .wal_high_waters(&prefix)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let mut out = Refreshed {
        nodes: ids.len(),
        ..Refreshed::default()
    };
    for id in &ids {
        let wal = waters.get(&format!("{prefix}{id}")).copied().unwrap_or(0);
        if marks.get(id) == Some(&(wal, RULE)) {
            continue;
        }
        let Ok(node) = current(doc_store, kb_id, id).await else {
            out.failed += 1;
            continue;
        };
        let anchors = CozoKbStore::anchors_of(&node);
        doc_store
            .node_anchors_replace(kb_id, id, &anchors, &text_sha(&node), wal, RULE)
            .await
            .map_err(|e| e.to_string())?;
        out.derived += 1;
    }
    let gone: Vec<String> = marks.into_keys().filter(|n| !ids.contains(n)).collect();
    if !gone.is_empty() {
        doc_store
            .node_anchors_forget(kb_id, &gone)
            .await
            .map_err(|e| e.to_string())?;
        out.forgotten = gone.len();
    }
    if out.failed == 0 {
        doc_store.set_anchors_current(kb_id, gen);
    }
    Ok(out)
}

/// Refresh `kb_id` unless nothing has been written since it was last fully
/// refreshed. `Err` when some node could not be read: an answer that might
/// miss its claim is a fault, never an absence.
async fn ensure_current(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Result<(), String> {
    if doc_store.anchors_current(kb_id) {
        return Ok(());
    }
    let r = refresh(doc_store, kb_id, coll).await?;
    if r.failed > 0 {
        return Err(format!(
            "{} node(s) of KB '{kb_id}' could not be read for anchors",
            r.failed
        ));
    }
    Ok(())
}

/// Of `claims` as `(anchor, node, sha)`, those whose node `coll` holds and
/// whose current text still has that sha, and how many nodes were read to
/// check them (each once).
async fn fresh(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    claims: Vec<(String, String, String)>,
) -> Result<(Vec<(String, String)>, usize), String> {
    let mut shas: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::new();
    for (anchor, node, sha) in claims {
        if !coll.has_node(&node) {
            continue;
        }
        if !shas.contains_key(&node) {
            let now = text_sha(&current(doc_store, kb_id, &node).await?);
            shas.insert(node.clone(), now);
        }
        if shas[&node] == sha {
            out.push((anchor, node));
        }
    }
    Ok((out, shas.len()))
}

/// What `id` names in `kb_id`: a node of its own (`NotAnchor`), the one node
/// that holds it, two or more that claim it, or nothing.
pub async fn locate(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    id: &str,
) -> Result<AnchorLookup, String> {
    if coll.has_node(id) {
        return Ok(AnchorLookup::NotAnchor);
    }
    ensure_current(doc_store, kb_id, coll).await?;
    let claims = doc_store
        .node_anchor_claims(kb_id, Some(id))
        .await
        .map_err(|e| e.to_string())?;
    let mut holders: Vec<String> = fresh(doc_store, kb_id, coll, claims)
        .await?
        .0
        .into_iter()
        .map(|(_, node)| node)
        .collect();
    holders.sort();
    holders.dedup();
    Ok(match holders.len() {
        0 => AnchorLookup::None,
        1 => AnchorLookup::Node(holders.remove(0)),
        _ => AnchorLookup::Ambiguous(holders),
    })
}

/// Every fresh claim in `kb_id`, as `(anchor, node)`, and how many node
/// documents were read to check them: one per node that claims an anchor,
/// the same whatever the cache holds, so a caller can charge it to a node
/// budget. Deriving claims for nodes written since the last refresh is not
/// counted: it is bounded by what was written, not by the caller, and
/// counting it would make one request's answer depend on the cache.
pub async fn claims(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Result<(Vec<(String, String)>, usize), String> {
    ensure_current(doc_store, kb_id, coll).await?;
    let all = doc_store
        .node_anchor_claims(kb_id, None)
        .await
        .map_err(|e| e.to_string())?;
    fresh(doc_store, kb_id, coll, all).await
}

/// Refresh every KB this daemon hosts whose text it can read (not end-to-end
/// encrypted), so a seeded KB has its claims before anyone asks. Counts only:
/// `(kbs refreshed, kbs skipped as encrypted, kbs failed, totals)`. A KB that
/// fails is counted and left: its lookups refresh again, and fail there as a
/// fault, never as absence.
pub async fn refresh_all(doc_store: &DocStore) -> (usize, usize, usize, Refreshed) {
    let (mut done, mut e2e, mut failed) = (0, 0, 0);
    let mut total = Refreshed::default();
    for kb_id in doc_store.list_collection_ids().await {
        let Ok(coll) = crate::collab_handler::load_collection(doc_store, &kb_id).await else {
            failed += 1;
            continue;
        };
        if crate::kb_query::trusted_encryption(doc_store, &kb_id, &coll).await
            != mae_sync::kb::Encryption::None
        {
            e2e += 1;
            continue;
        }
        match refresh(doc_store, &kb_id, &coll).await {
            Ok(r) => {
                done += 1;
                total.nodes += r.nodes;
                total.derived += r.derived;
                total.forgotten += r.forgotten;
                total.failed += r.failed;
            }
            Err(e) => {
                failed += 1;
                tracing::warn!(kb_id, error = %e, "node anchors: refresh failed");
            }
        }
    }
    (done, e2e, failed, total)
}
