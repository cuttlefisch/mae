//! ADR-113 D5's published view for `kb/query.search`: the working search's
//! rules (`mae_kb::text_search`), over each node's in-force revision rather
//! than its working copy, so a reader can search what it may read and
//! nothing else.
//!
//! What a reader must never learn from an answer is whether drafts exist, or
//! what they say. So the scan reads in-force revisions only, by their frozen
//! sources: a draft is never opened, never matched and never counted, and
//! `total` is the published view's size, not the KB's.

use mae_kb::text_search::{Candidate, Page, Query};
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

/// How far one search may go: the page of hits wanted, and nodes examined.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub limit: usize,
    pub offset: usize,
    pub max_scan_nodes: usize,
}

/// The results for `page`, ranked revisions, each read again from its
/// frozen source (verified, as the scan verified it) and rendered for its
/// excerpt. A source that fails verification now is left out, never served.
async fn rendered(
    store: &DocStore,
    kb_id: &str,
    page: Vec<Revision>,
    q: Query,
) -> Result<Vec<Value>, McpError> {
    let kb = kb_id.to_string();
    store
        .review_read(move |c| {
            let mut out = Vec::new();
            for r in &page {
                let src = store::source(c, &kb, &r.source_sha256)?;
                let Some(node) = verified(&r.source_sha256, &r.version, src.as_deref()) else {
                    continue;
                };
                let page = Page::new(&r.node_id, &node.title, &node.body, &node.tags);
                let Some(hit) = page.hit(&q, ()) else {
                    continue;
                };
                let mut res = crate::kb_query::search_result(&hit);
                res.insert("version".into(), json!(r.version));
                res.insert("revision".into(), revision_summary(r));
                out.push(Value::Object(res));
            }
            Ok(out)
        })
        .await
        .map_err(storage_fault)
}

/// Where a scan stands between read transactions.
struct Scan {
    query: Query,
    bounds: Bounds,
    after: String,
    total: Option<usize>,
    scanned: usize,
    unavailable: usize,
    /// Matches waiting to be ranked, as their revision records only.
    cands: Vec<Candidate<Revision>>,
    exhausted: bool,
}

impl Scan {
    /// Ranking needs every revision, so only the cap or the end stops it.
    fn wants_more(&self) -> bool {
        !self.exhausted && self.scanned < self.bounds.max_scan_nodes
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
    let Some(g) = published_gate(store, kb_id, principal).await? else {
        return Ok(None);
    };
    let query = Query::parse(query);
    let empty = query.terms.is_empty();
    let mut scan = Scan {
        query,
        bounds,
        after: String::new(),
        total: None,
        scanned: 0,
        unavailable: 0,
        cands: Vec::new(),
        // A query with no terms examines nothing, as the working search.
        exhausted: empty,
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
    // As the working search: the cap ended the scan with revisions unexamined.
    let truncated = !empty && scan.scanned < total;
    // Ranked on the index, holding revision records only; the page asked for
    // is read again from its frozen sources and rendered for its excerpts.
    // A private note is no hit (`Gated::hides`).
    scan.cands.retain(|c| !g.hides(&c.item.node_id));
    let ranked = mae_kb::text_search::page(scan.cands, bounds.offset, bounds.limit);
    let results = rendered(store, kb_id, ranked.items, scan.query).await?;
    Ok(Some(json!({
        "kb_id": kb_id,
        "view": "published",
        "results": results,
        "matched": ranked.matched,
        "next_offset": ranked.next_offset,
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
            if scan.exhausted {
                return Ok(scan);
            }
            let want = CHUNK.min(scan.bounds.max_scan_nodes - scan.scanned);
            let page = store::in_force_after(c, &kb, &scan.after, want)?;
            scan.exhausted = page.len() < want;
            for r in page {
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
    let index = crate::search_index::indexed(&r.kb_id, &node.title, &node.body, &node.tags);
    scan.cands
        .extend(Candidate::of(&r.node_id, &index, &scan.query, r.clone()));
}
