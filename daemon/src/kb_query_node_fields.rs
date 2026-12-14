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
//! - `created_at` and `modified_at`: RFC 3339 UTC, or null when unknown, with
//!   `modified_at_basis` saying where `modified_at` came from and, when the edit
//!   record could not be used, `modified_at_note` saying why. When the basis is
//!   `seed`, `modified_at_source` says where the seed's time came from: `git`
//!   (`git log -1` of the page at the seeded revision) or `received` (git gave
//!   none, so it is the time the plan was made, never the page's date). It is
//!   absent for every other basis.
//!
//! `modified_at` is the later of the seed's git modification time (the seed
//! record) and the latest edit recorded after the seed's own write (the editor
//! record, ADR-113 D3), whose times are the daemon's clock: display only, like
//! every time on that record.

use serde_json::{json, Map, Value};

use crate::doc_editors::EditorsSince;
use crate::doc_store::DocStore;
use crate::rfc3339;
use crate::seed::TimeSource;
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
    m.extend(modified(store, kb_id, node_id).await);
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

/// `modified_at`, `modified_at_basis`, `modified_at_source` (basis `seed`
/// only) and (when a record is not usable) `modified_at_note`.
async fn modified(store: &DocStore, kb_id: &str, node_id: &str) -> Map<String, Value> {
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
    m.insert("modified_at".into(), json!(at.map(rfc3339::utc)));
    m.insert("modified_at_basis".into(), json!(basis));
    let mut source_note = None;
    if let (Some(row), "seed") = (seed.as_ref(), basis) {
        let (source, note) = seed_time_source(&row.modified_source);
        m.insert("modified_at_source".into(), json!(source));
        source_note = note;
    }
    // The file the node was seeded from, relative to the seeded repository
    // (the seed checks it is a normal relative path); null for a node no seed
    // made. Never an absolute host path.
    m.insert(
        "source_path".into(),
        json!(seed.as_ref().map(|r| r.path.clone())),
    );
    if let Some(note) = seed_note.or(source_note).or(edit_note) {
        m.insert("modified_at_note".into(), json!(note));
    }
    m
}

/// Where a seed row's `modified_at` came from, as a reader is told it: `git`
/// only when the row says exactly that, since `git` is the one value a reader
/// shows as the page's date. Anything the seed did not write is reported as
/// `received` (not a page date), with a note naming it.
fn seed_time_source(stored: &str) -> (&'static str, Option<String>) {
    let (git, received) = (TimeSource::Git.as_str(), TimeSource::Received.as_str());
    match stored {
        s if s == git => (git, None),
        s if s == received => (received, None),
        other => (
            received,
            Some(format!(
                "the seed record names an unknown time source {other:?}"
            )),
        ),
    }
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

#[cfg(test)]
mod tests {
    use super::seed_time_source;

    /// Only the seed's own `git` is reported as `git`; a value the seed never
    /// writes is `received` (no page date) with a note. Kills: passing an
    /// unknown stored value through, or defaulting it to `git`.
    #[test]
    fn only_a_git_seed_time_is_reported_as_git() {
        assert_eq!(seed_time_source("git"), ("git", None));
        assert_eq!(seed_time_source("received"), ("received", None));
        for stored in ["git-id", "GIT", "", "git "] {
            let (source, note) = seed_time_source(stored);
            assert_eq!(source, "received", "{stored:?}");
            assert!(note.unwrap().contains(&format!("{stored:?}")));
        }
    }
}
