//! ADR-113 Amendment 9: `kb/query` for a reader, deciding per node what a
//! draft reader reads, and the `served` mark (D3) every node-content reply
//! carries.
//!
//! A draft reader reads a served node exactly as a reader does (its
//! published revision, or the refusal), and an unserved node's working copy,
//! read-only. Its list and search are the published view's, with the
//! unserved nodes' working copies merged in.
//!
//! @ai-caution: [authz] A working copy goes to a draft reader only through
//! [`working_if_unserved`] and [`list`], which decide on the node's own id
//! (never through a headline anchor, which reads other nodes' working
//! copies) and decide again after the read (`review::served`).

use super::*;
use crate::collab_handler::published_view::{refusal, Reader};
use crate::review::served::{self, Decided};

/// `served` for a published revision: in force, or once in force.
pub(crate) const PUBLISHED: &str = "published";
/// `served` for a working copy, or a revision never in force.
pub(crate) const WORKING: &str = "working";

/// Mark a node-content reply with the copy it carries (D3). A refusal or a
/// non-object is left alone.
pub(crate) fn mark(v: &mut Value, served: &str) {
    if let Value::Object(o) = v {
        o.insert("served".into(), json!(served));
    }
}

/// [`mark`] every entry of the array `key` holds.
pub(super) fn mark_each(v: &mut Value, key: &str, served: &str) {
    if let Some(items) = v.get_mut(key).and_then(Value::as_array_mut) {
        items.iter_mut().for_each(|i| mark(i, served));
    }
}

/// The `view` a reader's get asked for: none, `"published"` or `"working"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Any,
    Published,
    Working,
}

impl Asked {
    /// The `view` of `params`, refusing anything but the two names.
    pub(super) fn of(params: &Value) -> Result<Asked, McpError> {
        if crate::review::published::wants_published(params)? {
            return Ok(Asked::Published);
        }
        let working = params.get("view").and_then(Value::as_str) == Some("working");
        Ok(if working { Asked::Working } else { Asked::Any })
    }
}

/// `kb/query.get` for a reader of kind `kind`, as `kb/node_fetch` shares it:
/// a draft reader's unserved node as it stands, unless it asked for the
/// published view; otherwise the published revision, or the refusal. Asked
/// for the working view (which only a draft reader reaches), a served node is
/// refused and a node no KB holds answers as a missing one.
pub(crate) async fn reader_get(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    principal: Option<&str>,
    max_body_bytes: usize,
    (kind, asked, reading): (Reader, Asked, mae_kb::PropertyEdgeReading),
) -> Result<Value, McpError> {
    let working = asked == Asked::Working;
    if kind == Reader::Drafts && asked != Asked::Published {
        let read = (max_body_bytes, reading);
        if let Some(v) = working_if_unserved(doc_store, kb_id, node_id, principal, read).await? {
            return Ok(v);
        }
    }
    let get = crate::review::published::get;
    match get(doc_store, kb_id, node_id, principal, max_body_bytes).await? {
        // A served node has no working view for a reader.
        Some(_) if working => Err(refusal(kb_id)),
        Some(mut v) => {
            mark(&mut v, PUBLISHED);
            Ok(v)
        }
        None => Err(refusal(kb_id)),
    }
}

/// The working copy of `node_id`, when it is a node of the KB's collection
/// that is unserved once it has been read (decided after the read, so a node
/// that entered into force meanwhile is never handed over). `None`
/// otherwise: the caller answers as for any reader.
async fn working_if_unserved(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    principal: Option<&str>,
    (max_body_bytes, reading): (usize, mae_kb::PropertyEdgeReading),
) -> Result<Option<Value>, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    if !coll.has_node(node_id) {
        return Ok(None);
    }
    let loaded = (coll, encryption);
    let read = get_loaded(doc_store, kb_id, node_id, loaded, max_body_bytes, reading).await;
    if !served::stays_unserved(doc_store, kb_id, node_id).await {
        return Ok(None);
    }
    let mut v = read?;
    mark(&mut v, WORKING);
    Ok(Some(v))
}

/// `kb/query.list` for a draft reader: the published view's entries and the
/// collection's unserved nodes' working entries, in one node-id byte order
/// after `after`, `limit` at a time. `None` when the published view is the
/// working copy, which a reader never reaches. A node that entered into force
/// while the page was built has the page built again; should that happen
/// twice, the published view's page alone is answered, as `view: "published"`.
pub(super) async fn list(
    doc_store: &DocStore,
    kb_id: &str,
    after: Option<&str>,
    limit: usize,
    principal: Option<&str>,
) -> Result<Option<Value>, McpError> {
    let at = (after, limit, principal);
    for _ in 0..2 {
        if let Decided::Stands(out) = list_once(doc_store, kb_id, at, true).await? {
            return Ok(out);
        }
    }
    Ok(match list_once(doc_store, kb_id, at, false).await? {
        Decided::Stands(out) => out,
        Decided::Entered => None,
    })
}

/// One build of [`list`]'s page, with the unserved working entries if `merge`.
async fn list_once(
    doc_store: &DocStore,
    kb_id: &str,
    (after, limit, principal): (Option<&str>, usize, Option<&str>),
    merge: bool,
) -> Result<Decided<Option<Value>>, McpError> {
    // The served set first: a node that enters into force after it is then in
    // the published page and among the unserved, which the second decision
    // finds. Read the other way round, it would be in neither.
    let served = match merge {
        true => served::served_set(doc_store, kb_id).await,
        false => None,
    };
    let published = crate::review::published::list(doc_store, kb_id, after, limit, principal);
    let Some(mut out) = published.await? else {
        return Ok(Decided::Stands(None));
    };
    #[cfg(test)]
    doc_store.after_published_read().await;
    // Without the served set, the published view's page alone, and named so.
    let Some(served) = served else {
        return Ok(Decided::Stands(Some(out)));
    };
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let mut open: Vec<String> = coll
        .list_nodes()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !served.contains(id) && after.is_none_or(|a| id.as_str() > a))
        .collect();
    open.sort();
    open.dedup();
    open.truncate(limit.saturating_add(1));
    let published_more = !out["next_after"].is_null();
    let mut page: Vec<(String, Option<Value>)> = out["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| {
            (
                n["id"].as_str().unwrap_or_default().to_string(),
                Some(n.clone()),
            )
        })
        .chain(open.into_iter().map(|id| (id, None)))
        .collect();
    page.sort_by(|a, b| a.0.cmp(&b.0));
    let more = published_more || page.len() > limit;
    page.truncate(limit);
    let next_after = more
        .then(|| page.last().map(|(id, _)| id.clone()))
        .flatten();
    let format = coll.body_format();
    let mut nodes = Vec::with_capacity(page.len());
    for (id, entry) in page {
        nodes.push(match entry {
            Some(e) => (id, e, false),
            None => {
                let shape = (encryption, format.as_deref());
                (
                    id.clone(),
                    working_entry(doc_store, kb_id, &id, shape).await,
                    true,
                )
            }
        });
    }
    let read: Vec<String> = nodes.iter().filter(|n| n.2).map(|n| n.0.clone()).collect();
    let still = served::still_unserved(doc_store, kb_id, read.iter().cloned()).await;
    if still.len() < read.len() {
        return Ok(Decided::Entered);
    }
    let nodes: Vec<Value> = nodes.into_iter().map(|(_, v, _)| v).collect();
    out["nodes"] = json!(nodes);
    out["next_after"] = json!(next_after);
    out["view"] = json!("drafts");
    Ok(Decided::Stands(Some(out)))
}
