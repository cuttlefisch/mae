//! ADR-036 Amendment 3 (#727 part 3b): the owner-signed checkpoint on a mesh
//! `kb/join` reply, built by the owner ([`build`]) and checked by the joiner
//! ([`check`]) before it merges anything.
//!
//! The joiner checks every node on a scratch copy holding only the owner's
//! state: a fresh join's full state, or, on a reconnect, its own copy plus the
//! owner's diff when the owner's signed snapshot covers everything it holds. A
//! node it holds unsent changes to is returned to be asked for again, whole
//! ([`Checked::Refetch`]). Nothing unverified is merged, so nothing unverified
//! is relayed onward in this daemon's own sync diffs.
//!
//! The pure layer (digests, the signed message) is `mae_sync::kb::join_checkpoint`.

use std::collections::{BTreeMap, BTreeSet};

use mae_sync::encoding::{base64_to_update, update_to_base64};
use mae_sync::kb::join_checkpoint::{
    collection_digest, list_digest, Entry, JoinCheckpoint, Snapshot,
};
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};
use serde_json::{json, Value};

use crate::doc_store::DocStore;

/// The refusal a joiner gives an owner that sent no checkpoint: an owner older
/// than this rule (Amendment 3 H3). Named, so an operator knows what to do.
pub const MISSING: &str =
    "the owner sent no join checkpoint (ADR-036 Amendment 3): upgrade the owner's daemon";

/// How far ahead of this daemon's clock a checkpoint's `issued_at` may be.
/// The floor only grows (H5), so one far-future checkpoint would refuse every
/// honest one after it until an operator cleared it; a bound turns that into
/// one refused reply. Ten minutes is well past clock skew between hosts that
/// keep time at all, and a mesh needs that already for its TLS certificates.
pub const MAX_CLOCK_AHEAD_SECS: u64 = 600;

/// The owner side: sign a `kb/join` reply to KB `kb_id` holding
/// `collection_state` and `nodes`, for a joiner at `epoch` whose node state
/// vectors are `member_svs`. Each entry is of the state the reply serves: a
/// node sent whole is signed from those exact bytes, and a node sent as a diff
/// is re-read once, signed, and its diff recomputed from that same reading,
/// replacing the one in `nodes`. So a write that lands while the reply is
/// built cannot make the signed state differ from what is sent.
/// `None` when this daemon has no signing key, or a node does not decode (the
/// joiner then refuses the reply: missing).
pub async fn build(
    doc_store: &DocStore,
    kb_id: &str,
    (collection_state, nodes): (&[u8], &mut [Value]),
    member_svs: &std::collections::HashMap<String, Vec<u8>>,
    (epoch, issued_at): (u64, u64),
) -> Option<Value> {
    let signer = doc_store.signer()?;
    let coll = KbCollectionDoc::from_bytes(collection_state).ok()?;
    let list: BTreeMap<String, String> = coll.list_nodes().into_iter().collect();
    let mut entries = Vec::with_capacity(nodes.len());
    for node in nodes.iter_mut() {
        let id = node.get("id")?.as_str()?.to_string();
        let state = match node.get("state").and_then(Value::as_str) {
            Some(b64) => base64_to_update(b64).ok()?,
            None => {
                let name = mae_sync::kb_node_doc_name(kb_id, &id);
                let state = doc_store.encode_state(&name).await.ok()?;
                let sv = member_svs.get(&id)?;
                let diff = mae_sync::kb::join_checkpoint::diff_since(&state, sv).ok()?;
                node["diff"] = json!(update_to_base64(&diff));
                // The node's own state vector, of the same reading.
                let own = mae_sync::text::TextSync::from_state(&state)
                    .ok()?
                    .state_vector();
                node["sv"] = json!(update_to_base64(&own));
                state
            }
        };
        entries.push(Entry::of(&id, &state).ok()?);
    }
    let cp = JoinCheckpoint {
        kb_id: kb_id.to_string(),
        epoch,
        issued_at,
        list_digest: list_digest(&list),
        collection_digest: collection_digest(collection_state),
        entries,
    };
    let sig = cp.sign(&signer.secret_bytes())?;
    Some(to_json(&cp, &sig))
}

fn to_json(cp: &JoinCheckpoint, sig: &[u8; 64]) -> Value {
    let entries: Vec<Value> = cp
        .entries
        .iter()
        .map(|e| {
            json!({
                "id": e.node_id,
                "node": hex::encode(e.node_digest),
                "opset": hex::encode(e.opset_digest),
                "snapshot": update_to_base64(&e.snapshot.encode()),
            })
        })
        .collect();
    json!({
        "kb_id": cp.kb_id, "epoch": cp.epoch, "issued_at": cp.issued_at,
        "list": hex::encode(cp.list_digest), "collection": hex::encode(cp.collection_digest),
        "entries": entries,
        "sig": update_to_base64(sig),
    })
}

fn from_json(v: &Value) -> Option<(JoinCheckpoint, Vec<u8>)> {
    let hex32 = |v: &Value| -> Option<[u8; 32]> { hex::decode(v.as_str()?).ok()?.try_into().ok() };
    let mut entries = Vec::new();
    for e in v.get("entries")?.as_array()? {
        let snapshot = Snapshot::decode(&base64_to_update(e.get("snapshot")?.as_str()?).ok()?)?;
        entries.push(Entry {
            node_id: e.get("id")?.as_str()?.to_string(),
            node_digest: hex32(e.get("node")?)?,
            opset_digest: hex32(e.get("opset")?)?,
            snapshot,
        });
    }
    let cp = JoinCheckpoint {
        kb_id: v.get("kb_id")?.as_str()?.to_string(),
        epoch: v.get("epoch")?.as_u64()?,
        issued_at: v.get("issued_at")?.as_u64()?,
        list_digest: hex32(v.get("list")?)?,
        collection_digest: hex32(v.get("collection")?)?,
        entries,
    };
    let sig = base64_to_update(v.get("sig")?.as_str()?).ok()?;
    Some((cp, sig))
}

/// What the joiner may do with a reply it checked.
#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    /// Every node verified: merge it all, then record `issued_at`.
    Verified { issued_at: u64 },
    /// These nodes hold changes this joiner has not sent the owner; ask for
    /// each again whole (an empty state vector) and check that reply.
    Refetch(BTreeSet<String>),
}

/// The joiner side: check `result`, a `kb/join` reply for KB `kb_id`, against
/// the KB's anchor, before merging anything. `me` is this daemon's principal
/// in the KB (its epoch is read from its own collection). `Err` is a refusal:
/// the session ends, terminally (Amendment 3 H3).
pub async fn check(
    doc_store: &DocStore,
    kb_id: &str,
    me: &str,
    result: &Value,
) -> Result<Checked, String> {
    let raw = result.get("checkpoint").ok_or(MISSING)?;
    let (cp, sig) = from_json(raw).ok_or("a malformed join checkpoint")?;
    let anchor = doc_store
        .kb_anchor(kb_id)
        .await
        .ok_or("no anchor for this KB to check its join checkpoint against")?;
    if cp.kb_id != kb_id || !cp.verify(&sig, &anchor) {
        return Err("the join checkpoint is not the KB anchor's signature over this KB".into());
    }
    let coll_bytes = result
        .get("collection_state")
        .and_then(Value::as_str)
        .and_then(|b| base64_to_update(b).ok())
        .ok_or("the reply's collection does not decode")?;
    // The whole collection as served, so its node list too.
    if collection_digest(&coll_bytes) != cp.collection_digest {
        return Err("the reply's collection is not the one the owner signed".into());
    }
    fresh(doc_store, kb_id, me, &cp).await?;
    check_nodes(doc_store, kb_id, result, &cp).await
}

/// H5: not below this daemon's epoch, and not older than the last checkpoint
/// it verified for the KB (a replay). A first join has neither (H4).
async fn fresh(
    doc_store: &DocStore,
    kb_id: &str,
    me: &str,
    cp: &JoinCheckpoint,
) -> Result<(), String> {
    // Never `encode_state` a document that is not there: it would be created
    // (ADR-105: a KB is not brought into existence by asking about it).
    let coll_doc = format!("kbc:{kb_id}");
    // A local read that fails is a refusal, never a skipped check.
    if doc_store.has_durable_doc(&coll_doc).await {
        let state = doc_store
            .encode_state(&coll_doc)
            .await
            .map_err(|e| format!("could not read this daemon's collection: {e}"))?;
        let local = KbCollectionDoc::from_bytes(&state)
            .map_err(|e| format!("could not read this daemon's collection: {e}"))?;
        let mine = local.epoch_of(me);
        if cp.epoch < mine {
            return Err(format!(
                "the join checkpoint is for epoch {}, below this daemon's {mine}",
                cp.epoch
            ));
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if cp.issued_at > now.saturating_add(MAX_CLOCK_AHEAD_SECS) {
        return Err(format!(
            "the join checkpoint is issued at {}, more than {MAX_CLOCK_AHEAD_SECS} s ahead of this daemon's clock",
            cp.issued_at
        ));
    }
    let last = doc_store
        .last_join_checkpoint(kb_id)
        .await
        .map_err(|e| format!("could not read the last join checkpoint: {e}"))?;
    match last {
        Some(last) if cp.issued_at < last => Err(format!(
            "a replayed join checkpoint: issued at {}, older than the {last} already verified",
            cp.issued_at
        )),
        _ => Ok(()),
    }
}

/// Every node in the reply is in the checkpoint and the reverse, and each
/// verifies on its scratch copy.
async fn check_nodes(
    doc_store: &DocStore,
    kb_id: &str,
    result: &Value,
    cp: &JoinCheckpoint,
) -> Result<Checked, String> {
    let signed: BTreeMap<&str, &Entry> =
        cp.entries.iter().map(|e| (e.node_id.as_str(), e)).collect();
    let nodes = result
        .get("nodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let ids: BTreeSet<&str> = nodes.iter().filter_map(|n| n.get("id")?.as_str()).collect();
    if ids.len() != nodes.len() || ids != signed.keys().copied().collect() {
        return Err("the reply's nodes are not the ones the checkpoint signed".into());
    }
    let mut refetch = BTreeSet::new();
    for n in &nodes {
        let id = n.get("id").and_then(Value::as_str).unwrap_or_default();
        let entry = signed[id];
        let scratch = match scratch_copy(doc_store, kb_id, id, n, entry).await? {
            Some(s) => s,
            None => {
                refetch.insert(id.to_string());
                continue;
            }
        };
        verify_node(id, &scratch, entry)?;
    }
    Ok(match refetch.is_empty() {
        true => Checked::Verified {
            issued_at: cp.issued_at,
        },
        false => Checked::Refetch(refetch),
    })
}

/// The owner's state of node `id`: the reply's whole state, or this daemon's
/// copy plus the reply's diff when the owner's signed snapshot covers that
/// copy. `None` when it does not: this daemon holds a change the owner has
/// not seen, so its copy cannot serve as the base.
async fn scratch_copy(
    doc_store: &DocStore,
    kb_id: &str,
    id: &str,
    node: &Value,
    entry: &Entry,
) -> Result<Option<Vec<u8>>, String> {
    let payload = |k: &str| {
        node.get(k)
            .and_then(Value::as_str)
            .map(|b| base64_to_update(b).map_err(|e| format!("node {id}: {e}")))
    };
    if let Some(state) = payload("state") {
        return state.map(Some);
    }
    let diff =
        payload("diff").ok_or_else(|| format!("node {id}: neither a state nor a diff"))??;
    let name = mae_sync::kb_node_doc_name(kb_id, id);
    let local = match doc_store.has_durable_doc(&name).await {
        true => doc_store
            .encode_state(&name)
            .await
            .map_err(|e| format!("node {id}: this daemon's copy: {e}"))?,
        false => Vec::new(),
    };
    let held = Snapshot::of(&local).map_err(|e| format!("node {id}: {e}"))?;
    if !entry.snapshot.covers(&held) {
        return Ok(None);
    }
    let mut doc = mae_sync::text::TextSync::empty_relay();
    for u in [&local[..], &diff[..]] {
        if !u.is_empty() {
            doc.apply_update(u).map_err(|e| format!("node {id}: {e}"))?;
        }
    }
    Ok(Some(doc.encode_state()))
}

/// The scratch copy is what the owner signed, and holds nothing neither
/// reading reads (H2's closure).
fn verify_node(id: &str, scratch: &[u8], entry: &Entry) -> Result<(), String> {
    let got = Entry::of(id, scratch).map_err(|e| format!("node {id}: {e}"))?;
    if got != *entry {
        return Err(format!(
            "node {id}: its state is not the one the owner signed"
        ));
    }
    let unread = KbNodeDoc::from_bytes(scratch)
        .map_err(|e| format!("node {id}: {e}"))?
        .unread_content();
    if !unread.is_empty() {
        let names: Vec<&str> = unread.iter().map(String::as_str).collect();
        return Err(format!(
            "node {id}: holds content no checkpoint reads ({})",
            names.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "join_checkpoint_tests.rs"]
mod tests;
