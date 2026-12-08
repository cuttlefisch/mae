//! ADR-113 D5's published view for `kb/query.search`: the working search's
//! matching rules, over each node's in-force revision rather than its working
//! copy, so a reader can search what it may read and nothing else.
//!
//! What a reader must never learn from an answer is whether drafts exist, or
//! what they say. So the scan reads in-force revisions only, by their frozen
//! sources: a draft is never opened, never matched and never counted, and
//! `total` is the published view's size, not the KB's.

use mae_mcp::protocol::McpError;
use serde_json::{json, Value};

use super::published::{published_gate, revision_summary};
use super::published_anchors::verified;
use super::storage_fault;
use super::store::{self, Revision};
use crate::doc_store::DocStore;

/// In-force revisions examined per read transaction, so a scan never holds
/// the review connection for a whole KB. Two under test, so three nodes cross
/// a chunk boundary.
const CHUNK: usize = if cfg!(test) { 2 } else { 64 };

/// How far one search may go: hits wanted, and revisions examined.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub limit: usize,
    pub max_scan_nodes: usize,
}

/// Where a scan stands between read transactions.
struct Scan {
    needle: String,
    bounds: Bounds,
    after: String,
    total: Option<usize>,
    scanned: usize,
    unavailable: usize,
    results: Vec<Value>,
    exhausted: bool,
}

impl Scan {
    fn wants_more(&self) -> bool {
        !self.exhausted
            && self.results.len() < self.bounds.limit
            && self.scanned < self.bounds.max_scan_nodes
    }
}

/// `kb/query.search` with the published view. `None` when the published view
/// is the working copy (review off, or an E2E KB), which the caller serves.
pub async fn search(
    store: &DocStore,
    kb_id: &str,
    query: &str,
    bounds: Bounds,
    principal: Option<&str>,
) -> Result<Option<Value>, McpError> {
    if published_gate(store, kb_id, principal).await?.is_none() {
        return Ok(None);
    }
    let mut scan = Scan {
        // The working search's key: canonical caseless, accents count.
        needle: mae_sync::portable_name::fold_key(query),
        bounds,
        after: String::new(),
        total: None,
        scanned: 0,
        unavailable: 0,
        results: Vec::new(),
        exhausted: false,
    };
    // At least one chunk, so `total` is read even under a scan cap of 0,
    // which then reports `truncated` as the working search does.
    loop {
        scan = chunk(store, kb_id, scan).await?;
        if !scan.wants_more() {
            break;
        }
    }
    let total = scan.total.unwrap_or(0);
    // As the working search: the cap, not `limit`, ended the scan early.
    let truncated = scan.results.len() < bounds.limit && scan.scanned < total;
    Ok(Some(json!({
        "kb_id": kb_id,
        "view": "published",
        "results": scan.results,
        "scanned": scan.scanned,
        "total": total,
        "truncated": truncated,
        "unavailable": scan.unavailable,
    })))
}

/// The next `CHUNK` in-force revisions after `scan.after`, in node-id order.
async fn chunk(store: &DocStore, kb_id: &str, mut scan: Scan) -> Result<Scan, McpError> {
    let kb = kb_id.to_string();
    store
        .review_read(move |c| {
            if scan.total.is_none() {
                scan.total = Some(store::in_force_count(c, &kb)?);
            }
            let want = CHUNK.min(scan.bounds.max_scan_nodes - scan.scanned);
            let page = store::in_force_after(c, &kb, &scan.after, want)?;
            scan.exhausted = page.len() < want;
            for r in page {
                if scan.results.len() >= scan.bounds.limit {
                    break;
                }
                scan.scanned += 1;
                scan.after.clone_from(&r.node_id);
                let src = store::source(c, &kb, &r.source_sha256)?;
                examine(&mut scan, &r, src.as_deref());
            }
            Ok(scan)
        })
        .await
        .map_err(storage_fault)
}

/// Match one in-force revision. A frozen source that no longer matches its
/// record is counted `unavailable`, never matched: a daemon fault, logged.
fn examine(scan: &mut Scan, r: &Revision, src: Option<&[u8]>) {
    let Some(node) = verified(&r.source_sha256, &r.version, src) else {
        scan.unavailable += 1;
        tracing::warn!(
            kb_id = %r.kb_id,
            revision_id = %r.revision_id,
            "published search: a frozen source does not match its record"
        );
        return;
    };
    let fold = mae_sync::portable_name::fold_key;
    if !(fold(&node.title).contains(&scan.needle) || fold(&node.body).contains(&scan.needle)) {
        return;
    }
    let excerpt: String = node.body.chars().take(200).collect();
    scan.results.push(json!({
        "id": r.node_id,
        "title": node.title,
        "excerpt": excerpt,
        "version": r.version,
        "revision": revision_summary(r),
    }));
}
