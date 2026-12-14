//! `targets` on `kb/query.get`: where each node the page links to is, for
//! this caller, across every KB of the daemon (B1: interlinked KBs whose pages
//! keep their IDs).
//!
//! One entry per id in the response's `links`, in its order (by id):
//! - `{id, kb_id, readable: true, title}`: exactly one KB the caller can read
//!   holds the node, the page's own KB included. `title` is what the caller's
//!   own `kb/query.get` of that node returns (the published revision when the
//!   caller reads that KB's published view); it is left out when that answer
//!   carries none (an end-to-end encrypted KB).
//! - `{id, readable: false}`: no KB the caller can read holds it. Whether some
//!   other KB holds it, or none does, is not said: no `kb_id`, no `title`, so
//!   a link tells a reader nothing about a KB it cannot read, not even that
//!   the page exists (invariant 4).
//! - `{id, readable: true, ambiguous: [kb_id, …]}`: two or more KBs the
//!   caller can read hold it. Only readable KBs are counted, so this says
//!   nothing about the others.
//!
//! Readability is decided by `kb/query.get` itself, called with the caller,
//! never by a separate check: whatever gates `get` (membership, directory
//! grants, the reader's published view, a withdrawn KB) gates a target.
//!
//! A link to a headline inside a node (its `:ID:`) is that node's, as
//! `get` answers it: `title` is the node's.
//!
//! At most [`MAX_TARGETS`] ids (or the scan cap, if lower) are resolved;
//! `targets_truncated` says when more were linked.
//!
//! @ai-caution: [security] Nothing about a KB the caller cannot read may enter
//! an entry: build each one from the caller's own `get` answer, and keep the
//! unreadable entry to `{id, readable: false}`.

use serde_json::{json, Map, Value};

use crate::collab_handler;
use crate::doc_store::DocStore;

/// `targets` and `targets_truncated` for a `get` answer `got` of a node of
/// `kb_id`. `get_one(kb, id)` is the caller's own `kb/query.get` of a node.
pub(super) async fn resolve<F, Fut>(
    doc_store: &DocStore,
    got: &Value,
    limit: usize,
    get_one: F,
) -> Map<String, Value>
where
    F: Fn(String, String) -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let mut ids: Vec<String> = Vec::new();
    for id in got["links"].as_array().into_iter().flatten() {
        if let Some(id) = id.as_str() {
            if !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
    }
    let limit = limit.min(MAX_TARGETS);
    let truncated = ids.len() > limit;
    ids.truncate(limit);
    // No link, no KB read: a plain page costs nothing more.
    let holders = match ids.is_empty() {
        true => Vec::new(),
        false => holders(doc_store).await,
    };
    let mut targets = Vec::with_capacity(ids.len());
    for id in ids {
        let mut readable: Vec<(String, Value)> = Vec::new();
        for (kb, coll) in &holders {
            if !holds(doc_store, kb, coll, &id).await {
                continue;
            }
            if let Some(v) = get_one(kb.clone(), id.clone()).await {
                readable.push((kb.clone(), v));
            }
        }
        targets.push(entry(&id, readable));
    }
    let mut out = Map::new();
    out.insert("targets".into(), Value::Array(targets));
    out.insert("targets_truncated".into(), json!(truncated));
    out
}

/// Most ids one `get` resolves, whatever the scan cap: each costs a nested
/// `get` per KB holding it, and every KB's manifest is read once per request.
/// A reader showing a page needs no more (the web client stops at 200 too).
pub const MAX_TARGETS: usize = 200;

/// Whether `kb` holds `id`, as a node or as a headline inside one: `get`
/// answers an anchor id with the node holding it, so a link to a headline
/// is that node's. Only a hint: the caller's own `get` decides.
async fn holds(
    doc_store: &DocStore,
    kb: &str,
    coll: &mae_sync::kb::KbCollectionDoc,
    id: &str,
) -> bool {
    use mae_kb::AnchorLookup;
    if coll.has_node(id) {
        return true;
    }
    matches!(
        crate::node_anchors::locate(doc_store, kb, coll, id).await,
        Ok(AnchorLookup::Node(_))
    )
}

/// One `targets` entry from the KBs whose `get` answered the caller.
fn entry(id: &str, mut readable: Vec<(String, Value)>) -> Value {
    match readable.len() {
        0 => json!({"id": id, "readable": false}),
        1 => {
            let (kb, got) = readable.remove(0);
            let mut e = json!({"id": id, "kb_id": kb, "readable": true});
            if let Some(title) = got.get("title").and_then(Value::as_str) {
                e["title"] = json!(title);
            }
            e
        }
        _ => {
            let mut kbs: Vec<String> = readable.into_iter().map(|(kb, _)| kb).collect();
            kbs.sort_unstable();
            json!({"id": id, "readable": true, "ambiguous": kbs})
        }
    }
}

/// Every KB of the daemon with its manifest, read once per request. A KB
/// whose collection cannot be read holds nothing here.
async fn holders(doc_store: &DocStore) -> Vec<(String, mae_sync::kb::KbCollectionDoc)> {
    let mut out = Vec::new();
    for kb in doc_store.list_collection_ids().await {
        match collab_handler::load_collection(doc_store, &kb).await {
            Ok(coll) => out.push((kb, coll)),
            Err(e) => tracing::warn!(kb_id = kb, error = %e, "targets: collection unreadable"),
        }
    }
    out
}

/// Whether a `get` call should gain `targets`: a node read, not a revision.
pub(super) fn wanted(method: &str, params: &Value) -> bool {
    method == "kb/query.get" && params.get("revision").is_none_or(Value::is_null)
}
