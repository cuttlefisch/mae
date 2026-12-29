//! ADR-113 D5's `view` on `kb/query.get` and `kb/query.list`: `"working"`
//! (the default, unchanged) or `"published"`, which serves each node's
//! in-force revision from its frozen source. A reader builds what it shows
//! from published revisions alone: a node with none (never approved, or
//! derogated) is not in this view.
//!
//! With review off, and on an end-to-end encrypted KB (which review never
//! serves), the published view is the working copy: these functions answer
//! `None` and `kb/query` serves the working view.

use std::collections::BTreeSet;

use mae_mcp::protocol::McpError;
use serde_json::{json, Map, Value};

use super::reads::revision_reply;
use super::store::{self, Revision};
use super::{gate, storage_fault, time, Gated};
use crate::doc_store::DocStore;

/// Whether `params` asks for the published view. `view` is `"working"`
/// (the default) or `"published"`; anything else is refused.
pub fn wants_published(params: &Value) -> Result<bool, McpError> {
    match params.get("view") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(v)) if v == "working" => Ok(false),
        Some(Value::String(v)) if v == "published" => Ok(true),
        Some(_) => Err(McpError::invalid_params(
            "view",
            "view is \"working\" or \"published\"".into(),
        )),
    }
}

/// The gate, for the published view: `None` when the view is the working
/// copy (review off, or an E2E KB, which review never serves).
pub(super) async fn published_gate(
    store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
) -> Result<Option<Gated>, McpError> {
    let g = match gate(store, kb_id, principal, false).await {
        Ok(g) => g,
        Err(e) if kind_of(&e) == "e2e_unsupported" => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(g.policy.review_enabled.then_some(g))
}

fn kind_of(e: &McpError) -> &str {
    e.data
        .as_deref()
        .and_then(|d| d["kind"].as_str())
        .unwrap_or("")
}

/// `kb/query.get` with `view: "published"`: the node's in-force revision, as
/// a revision read returns it. A node with none is `node_not_in_kb`.
pub async fn get(
    store: &DocStore,
    kb_id: &str,
    node_id: &str,
    principal: Option<&str>,
    max_body_bytes: usize,
) -> Result<Option<Value>, McpError> {
    let Some(g) = published_gate(store, kb_id, principal).await? else {
        return Ok(None);
    };
    let (kb, node) = (kb_id.to_string(), node_id.to_string());
    let in_force = store
        .review_read(move |c| store::node_revisions_in(c, &kb, &node, super::SERVED_STATES))
        .await
        .map_err(storage_fault)?;
    if let Some(r) = in_force.last() {
        let reply = revision_reply(store, &g, kb_id, &r.revision_id, None, max_body_bytes).await?;
        return Ok(Some(reply));
    }
    // #1148: no published node of that id; a headline id inside one may be.
    let Some((_, revision)) = super::published_anchors::locate(store, kb_id, node_id).await? else {
        return Err(McpError::node_not_in_kb(format!(
            "node '{node_id}' has no published revision in KB '{kb_id}'"
        )));
    };
    let mut reply = revision_reply(store, &g, kb_id, &revision, None, max_body_bytes).await?;
    // As the working view answers it: present only when the id named a place
    // inside the node.
    if let Value::Object(o) = &mut reply {
        o.insert("anchor".into(), json!(node_id));
    }
    Ok(Some(reply))
}

/// `kb/query.list` with `view: "published"`: the nodes with an in-force
/// revision, in node-id byte order after `after`, `limit` at a time, each with
/// the working view's summary fields taken from that revision, its `version`
/// and a revision summary. A frozen source that no longer matches its record
/// is listed `unavailable`, never left out.
pub async fn list(
    store: &DocStore,
    kb_id: &str,
    after: Option<&str>,
    limit: usize,
    principal: Option<&str>,
) -> Result<Option<Value>, McpError> {
    let Some(g) = published_gate(store, kb_id, principal).await? else {
        return Ok(None);
    };
    let (kb, from) = (kb_id.to_string(), after.unwrap_or("").to_string());
    let page = store
        .review_read(move |c| {
            let mut out = Vec::new();
            for r in store::in_force_after(c, &kb, &from, limit + 1)? {
                let src = store::source(c, &kb, &r.source_sha256)?;
                out.push((r, src));
            }
            Ok(out)
        })
        .await
        .map_err(storage_fault)?;
    let more = page.len() > limit;
    let format = g.coll.body_format();
    let nodes: Vec<Value> = page
        .into_iter()
        .take(limit)
        .map(|(r, src)| entry(&r, src.as_deref(), format.as_deref()))
        .collect();
    let next_after = more
        .then(|| {
            nodes
                .last()
                .and_then(|n| n["id"].as_str())
                .map(str::to_string)
        })
        .flatten();
    Ok(Some(json!({
        "kb_id": kb_id,
        "encryption": "none",
        "view": "published",
        "nodes": nodes,
        "next_after": next_after,
    })))
}

/// One node of the published list, from its in-force revision `r`.
fn entry(r: &Revision, src: Option<&[u8]>, body_format: Option<&str>) -> Value {
    let Some(node) = super::published_anchors::verified(&r.source_sha256, &r.version, src) else {
        return json!({"id": r.node_id, "unavailable": true});
    };
    let mut m: Map<String, Value> = crate::kb_query::content_fields(&node, body_format, &r.kb_id);
    m.insert("id".into(), json!(r.node_id));
    m.insert("version".into(), json!(r.version));
    m.insert("revision".into(), revision_summary(r));
    m.insert("served".into(), json!("published"));
    Value::Object(m)
}

/// A published revision as the published list and search summarise it.
pub(super) fn revision_summary(r: &Revision) -> Value {
    json!({
        "revision_id": r.revision_id,
        "doc_code": r.doc_code,
        "rev": r.rev_no,
        "state": r.state,
        "approved_at": r.approved_at.map(time),
        "in_force_at": r.in_force_since.map(time),
    })
}

/// Whether `caller` may download blob `sha` of `kb_id`: always, unless it is
/// a reader of the KB (ADR-113 Amendment 5), who may download only a blob a
/// published revision references, and a draft reader also one that an
/// unserved node's working copy, revisions or versions reference (Amendment 9
/// D4). A read that fails refuses: fail closed.
pub async fn reader_may_fetch_blob(
    store: &DocStore,
    kb_id: &str,
    caller: crate::collab_handler::Caller<'_>,
    sha: &str,
) -> bool {
    use crate::collab_handler::published_view::{reader, Reader};
    let Some(kind) = reader(store, kb_id, caller, mae_sync::kb::Transport::Hub).await else {
        return true;
    };
    let published = published_blob_set(store, kb_id).await;
    if published.is_some_and(|set| set.contains(sha)) {
        return true;
    }
    kind == Reader::Drafts && unserved_holds(store, kb_id, sha).await
}

/// Whether an unserved node of `kb_id` references blob `sha`: in its working
/// copy (by the map a reader is shown), in any of its revisions, or in a
/// version of its history, cheapest first, each decided again after its reads.
/// Reads every unserved node's working copy, and the rest when none holds it:
/// a draft reader's download of a blob no published revision references is the
/// only caller.
async fn unserved_holds(store: &DocStore, kb_id: &str, sha: &str) -> bool {
    let Some(served) = super::served::served_set(store, kb_id).await else {
        return false;
    };
    let working = working_blob_holders(store, kb_id, sha, &served).await;
    if any_stays_unserved(store, kb_id, working).await {
        return true;
    }
    let (kb, want, skip) = (kb_id.to_string(), sha.to_string(), served.clone());
    let revisions = store
        .review_read(move |c| store::revision_blob_holders(c, &kb, &want, &skip))
        .await;
    let Ok(revisions) = revisions else {
        return false;
    };
    if any_stays_unserved(store, kb_id, revisions).await {
        return true;
    }
    let versions = version_blob_holders(store, kb_id, sha, &served).await;
    any_stays_unserved(store, kb_id, versions).await
}

/// Whether any of `holders`, read as unserved, is unserved still.
async fn any_stays_unserved(
    store: &DocStore,
    kb_id: &str,
    holders: impl IntoIterator<Item = String>,
) -> bool {
    let holders: Vec<String> = holders.into_iter().collect();
    !holders.is_empty()
        && !super::served::still_unserved(store, kb_id, holders)
            .await
            .is_empty()
}

/// The unserved nodes of the collection whose working copy references `sha`.
async fn working_blob_holders(
    store: &DocStore,
    kb_id: &str,
    sha: &str,
    served: &BTreeSet<String>,
) -> Vec<String> {
    let Ok(coll) = crate::collab_handler::load_collection(store, kb_id).await else {
        return Vec::new();
    };
    let mut holders = Vec::new();
    for (id, _) in coll.list_nodes() {
        if served.contains(&id) {
            continue;
        }
        let name = mae_sync::kb_node_doc_name(kb_id, &id);
        let Ok(state) = store.encode_state(&name).await else {
            continue;
        };
        let Ok(doc) = mae_sync::kb::KbNodeDoc::from_bytes(&state) else {
            continue;
        };
        if doc.attachments().values().any(|a| a.sha256 == sha) {
            holders.push(id);
        }
    }
    holders
}

/// The unserved nodes with a history version that references `sha`. A history
/// that cannot be read holds nothing.
async fn version_blob_holders(
    store: &DocStore,
    kb_id: &str,
    sha: &str,
    served: &BTreeSet<String>,
) -> Vec<String> {
    let Ok(nodes) = store.history_nodes(kb_id).await else {
        return Vec::new();
    };
    let mut holders = Vec::new();
    for node in nodes {
        if served.contains(&node) {
            continue;
        }
        let Ok(versions) = store.history_list(kb_id, &node).await else {
            continue;
        };
        let holds = versions.iter().any(|v| {
            v.node()
                .and_then(Result::ok)
                .is_some_and(|n| n.attachments.values().any(|a| a.sha256 == sha))
        });
        if holds {
            holders.push(node);
        }
    }
    holders
}

/// The blobs `kb_id`'s published revisions reference, from the cache while
/// no review event has been appended since it was computed. `None` when a
/// read fails: the caller refuses.
async fn published_blob_set(
    store: &DocStore,
    kb_id: &str,
) -> Option<std::sync::Arc<std::collections::BTreeSet<String>>> {
    let kb = kb_id.to_string();
    let head = store
        .review_read(move |c| Ok(store::last_event(c, &kb)?.map_or(0, |e| e.seq)))
        .await
        .ok()?;
    let cached = store
        .published_blobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(kb_id)
        .cloned();
    if let Some((_, set)) = cached.filter(|(seq, _)| *seq == head) {
        return Some(set);
    }
    let kb = kb_id.to_string();
    let set = std::sync::Arc::new(
        store
            .review_read(move |c| store::published_blobs(c, &kb))
            .await
            .ok()?,
    );
    let mut cache = store
        .published_blobs
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.insert(kb_id.to_string(), (head, std::sync::Arc::clone(&set)));
    Some(set)
}
