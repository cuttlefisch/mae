//! The typed fields `kb/query.get` and `kb/query.list` report for an
//! unencrypted node, built in one place so the two cannot disagree.
//!
//! Beyond ADR-093's schema-v2 fields:
//! - `org_header` (`{property_order, has_title_line, has_filetags_line}` or null) and
//!   `property_order` (its array, or null): the shape of the org header a
//!   seeded node came from, so a reader can lay out the drawer in file order.
//!   `properties` keeps its shape (an object, which has no order).
//! - `aliases`: what a reader should show, by the one rule in
//!   `mae_sync::kb::aliases` — in an `org-literal-v1` KB derived from the
//!   `ROAM_ALIASES` property, elsewhere the node's array — plus
//!   `aliases_problems` (strings) when that value could not be read cleanly.
//! - `attachments`: the node's attachments (ADR-115 D4), one
//!   `{name, sha256, size, media_type, url}` per NAME in NAME order, `[]` when
//!   it has none. Only entries the tolerant reader accepts. `url` is the blob's
//!   route on the daemon's HTTPS listener, `/kb/<kb_id>/blobs/<sha256>`, which
//!   authorizes the reader again on every request: holding a URL grants
//!   nothing.
//! - `source_path`: the repo-relative path of the file a seeded node came from
//!   (its seed record, at the seeded commit), or null for a node no seed wrote
//!   (#1119). It names the source; it does not say the node still matches it.
//! - `created_at` and `modified_at`: RFC 3339 UTC, or null when unknown, with
//!   `modified_at_basis` saying where `modified_at` came from and, when the edit
//!   record could not be used, `modified_at_note` saying why.
//!
//! `modified_at` is the later of the seed's git modification time (the seed
//! record) and the latest edit recorded after the seed's own write (the editor
//! record, ADR-113 D3), whose times are the daemon's clock: display only, like
//! every time on that record.

use serde_json::{json, Map, Value};

use crate::doc_editors::EditorsSince;
use crate::doc_store::DocStore;
use crate::rfc3339;
use mae_sync::kb::{KbNodeDoc, MaterializedNode};

/// Every field a reader shows for `doc`, without the body. `body_format` is
/// the KB collection's (`KbCollectionDoc::body_format`).
pub(super) async fn node_fields(
    store: &DocStore,
    kb_id: &str,
    node_id: &str,
    doc: &KbNodeDoc,
    body_format: Option<&str>,
) -> Map<String, Value> {
    let mut m = content_fields(&doc.materialize(), body_format, kb_id);
    m.insert("version".into(), json!(doc.version()));
    m.insert("schema_v".into(), json!(doc.schema_version()));
    m.extend(seed_fields(store, kb_id, node_id).await);
    m
}

/// The fields a reader shows for a node's content, without the body: shared
/// by the live node (`kb/query.get`/`list`) and a version of it
/// (`kb/history.get`, ADR-116), so the two cannot render a node differently.
/// `body_format` is the KB collection's: it decides where aliases come from.
pub(crate) fn content_fields(
    n: &MaterializedNode,
    body_format: Option<&str>,
    kb_id: &str,
) -> Map<String, Value> {
    let aliases = mae_sync::kb::aliases::node_aliases(body_format, &n.aliases, &n.properties);
    let properties: Map<String, Value> = n
        .properties
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    let header = n.org_header.as_ref();
    let mut m = json!({
        "title": n.title,
        "kind": n.kind,
        "todo_state": n.todo_state,
        "priority": n.priority,
        "aliases": aliases.aliases,
        "properties": properties,
        "property_order": header.map(|h| h.property_order.clone()),
        "org_header": header.map(|h| json!({
            "property_order": h.property_order,
            "has_title_line": h.has_title_line,
            "has_filetags_line": h.has_filetags_line,
        })),
        "tags": n.tags,
        "attachments": attachments(n, kb_id),
        "created_at": n.created_at.map(rfc3339::utc),
    });
    let fields = m.as_object_mut().expect("an object literal");
    if !aliases.problems.is_empty() {
        let problems: Vec<String> = aliases.problems.iter().map(|p| p.to_string()).collect();
        fields.insert("aliases_problems".into(), json!(problems));
    }
    std::mem::take(fields)
}

/// The node's attachments as a reader fetches them: each NAME's entry and the
/// URL of its blob, in NAME order (the map's).
fn attachments(n: &MaterializedNode, kb_id: &str) -> Vec<Value> {
    n.attachments
        .iter()
        .map(|(name, a)| {
            json!({
                "name": name,
                "sha256": a.sha256,
                "size": a.size,
                "media_type": a.media_type,
                "url": blob_url(kb_id, &a.sha256),
            })
        })
        .collect()
}

/// The route a blob of KB `kb_id` is read at (`oauth_blobs`).
pub(crate) fn blob_url(kb_id: &str, sha256: &str) -> String {
    format!("/kb/{kb_id}/blobs/{sha256}")
}

/// `source_path`, `modified_at`, `modified_at_basis` and (when the seed or
/// edit record is not usable) `modified_at_note`.
async fn seed_fields(store: &DocStore, kb_id: &str, node_id: &str) -> Map<String, Value> {
    let (seed, seed_note) = match store.seed_node(kb_id, node_id).await {
        Ok(row) => (row, None),
        Err(e) => (None, Some(format!("seed record unreadable: {e}"))),
    };
    let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
    let cutoff = seed.as_ref().and_then(|r| r.seed_wal_id).unwrap_or(0);
    let (edited, edit_note) = latest_edit(store, &doc_name, cutoff).await;
    let seed_at = seed.as_ref().map(|r| r.modified_at);
    let (at, basis) = match (seed_at, edited) {
        (Some(s), Some(e)) if e > s => (Some(e), "edit"),
        (Some(s), _) => (Some(s), "seed"),
        (None, Some(e)) => (Some(e), "edit"),
        (None, None) => (None, "unknown"),
    };
    let mut m = Map::new();
    m.insert(
        "source_path".into(),
        json!(seed.as_ref().map(|r| r.path.as_str())),
    );
    m.insert("modified_at".into(), json!(at.map(rfc3339::utc)));
    m.insert("modified_at_basis".into(), json!(basis));
    if let Some(note) = seed_note.or(edit_note) {
        m.insert("modified_at_note".into(), json!(note));
    }
    m
}

/// The latest edit time (unix seconds) after `cutoff`, or why there is none to
/// use. No edit since the cutoff is `(None, None)`: nothing to report, nothing
/// wrong.
async fn latest_edit(
    store: &DocStore,
    doc_name: &str,
    cutoff: u64,
) -> (Option<i64>, Option<String>) {
    let since = match store.editors_since_wal(doc_name, cutoff).await {
        Ok(EditorsSince::Incomplete {
            recorded_after_wal_id,
        }) if cutoff == 0 => {
            // A node from before the editor record: only edits after its
            // origin are dated, which is all there is to say.
            store
                .editors_since_wal(doc_name, recorded_after_wal_id)
                .await
        }
        other => other,
    };
    match since {
        Ok(EditorsSince::Known(rows)) => (
            rows.iter().map(|r| (r.last_at_ms / 1000) as i64).max(),
            None,
        ),
        Ok(EditorsSince::Incomplete { .. }) => (
            None,
            Some("the edit record does not cover this node's history".into()),
        ),
        Ok(EditorsSince::CutoffAhead { .. }) => (
            None,
            Some("the seed record's write is not in this node's edit record".into()),
        ),
        Err(e) => (None, Some(format!("edit record unreadable: {e}"))),
    }
}
