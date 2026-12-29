//! ADR-113 D5's published view for `kb/query.search`: the working search's
//! rules (`mae_kb::text_search`), over each node's in-force revision rather
//! than its working copy, so a reader can search what it may read and
//! nothing else.
//!
//! What a reader must never learn from an answer is whether drafts exist, or
//! what they say. So the scan reads in-force revisions only, by their frozen
//! sources: a draft is never opened, never matched and never counted, and
//! `total` is the published view's size, not the KB's.
//!
//! A draft reader (Amendment 9 D4) is searched over the same revisions, and
//! over the working copies of the KB's unserved nodes besides, ranked
//! together: a served node is matched by its published revision only, and
//! `total` counts the served nodes and the unserved ones.

use std::collections::BTreeSet;

use mae_kb::text_search::{Candidate, Page, Query};
use mae_mcp::protocol::McpError;
use serde_json::{json, Value};

use super::published::{published_gate, revision_summary};
use super::published_anchors::verified;
use super::served::Decided;
use super::storage_fault;
use super::store::{self, Revision};
use crate::doc_store::DocStore;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};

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

/// What a match is of: a served revision, or (for a draft reader) an
/// unserved node's working copy, by its id.
enum Found {
    Revision(Box<Revision>),
    Working(String),
}

/// The results for `page`, in its order: each ranked revision read again from
/// its frozen source (verified, as the scan verified it), each working copy
/// read again from its document, and rendered for its excerpt. A source that
/// fails verification now is left out, never served.
async fn rendered(
    store: &DocStore,
    kb_id: &str,
    page: Vec<Found>,
    q: Query,
) -> Result<Vec<Value>, McpError> {
    let (mut revisions, mut working) = (Vec::new(), Vec::new());
    for (i, f) in page.into_iter().enumerate() {
        match f {
            Found::Revision(r) => revisions.push((i, *r)),
            Found::Working(id) => working.push((i, id)),
        }
    }
    let (kb, pq) = (kb_id.to_string(), q.clone());
    let mut out = store
        .review_read(move |c| {
            let mut out = Vec::new();
            for (i, r) in &revisions {
                let src = store::source(c, &kb, &r.source_sha256)?;
                let Some(node) = verified(&r.source_sha256, &r.version, src.as_deref()) else {
                    continue;
                };
                let page = Page::new(&r.node_id, &node.title, &node.body, &node.tags);
                let Some(hit) = page.hit(&pq, ()) else {
                    continue;
                };
                let mut res = crate::kb_query::search_result(&hit);
                res.insert("version".into(), json!(r.version));
                res.insert("revision".into(), revision_summary(r));
                res.insert("served".into(), json!("published"));
                out.push((*i, Value::Object(res)));
            }
            Ok(out)
        })
        .await
        .map_err(storage_fault)?;
    for (i, id) in working {
        let Some(doc) = working_doc(store, kb_id, &id).await else {
            continue;
        };
        let page = Page::new(&id, &doc.title(), &doc.body(), &doc.tags());
        if let Some(hit) = page.hit(&q, ()) {
            let mut res = crate::kb_query::search_result(&hit);
            res.insert("served".into(), json!("working"));
            out.push((i, Value::Object(res)));
        }
    }
    out.sort_by_key(|(i, _)| *i);
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

/// The working copy of `node_id`, when it can be read.
async fn working_doc(store: &DocStore, kb_id: &str, node_id: &str) -> Option<KbNodeDoc> {
    let name = mae_sync::kb_node_doc_name(kb_id, node_id);
    let (state, _) = store.encode_state_and_sv(&name).await.ok()?;
    KbNodeDoc::from_bytes(&state).ok()
}

/// Where a scan stands between read transactions.
struct Scan {
    query: Query,
    bounds: Bounds,
    after: String,
    total: Option<usize>,
    scanned: usize,
    unavailable: usize,
    /// Matches waiting to be ranked, as their revision records or node ids.
    cands: Vec<Candidate<Found>>,
    exhausted: bool,
    /// The unserved nodes the scan counted, read or not.
    unserved: Vec<String>,
}

impl Scan {
    /// Ranking needs every revision, so only the cap or the end stops it.
    fn wants_more(&self) -> bool {
        !self.exhausted && self.scanned < self.bounds.max_scan_nodes
    }
}

/// `kb/query.search` with the published view. `None` when the published view
/// is the working copy (review off, or an E2E KB), which the caller serves.
/// `drafts`: the caller is a draft reader, also searched over the working
/// copies of the KB's unserved nodes (Amendment 9 D4). A node that entered
/// into force while they were searched has the search run again; should that
/// happen twice, only the published revisions are searched, as
/// `view: "published"`.
pub async fn search(
    store: &DocStore,
    kb_id: &str,
    query: &str,
    bounds: Bounds,
    (principal, drafts): (Option<&str>, bool),
) -> Result<Option<Value>, McpError> {
    let asked = (query, bounds, principal);
    for _ in 0..2 {
        if let Decided::Stands(out) = search_once(store, kb_id, asked, drafts).await? {
            return Ok(out);
        }
    }
    Ok(match search_once(store, kb_id, asked, false).await? {
        Decided::Stands(out) => out,
        Decided::Entered => None,
    })
}

/// One run of [`search`], over the unserved working copies too if `merge`.
async fn search_once(
    store: &DocStore,
    kb_id: &str,
    (query, bounds, principal): (&str, Bounds, Option<&str>),
    merge: bool,
) -> Result<Decided<Option<Value>>, McpError> {
    let Some(g) = published_gate(store, kb_id, principal).await? else {
        return Ok(Decided::Stands(None));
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
        unserved: Vec::new(),
    };
    // The served set before the published revisions, as `kb/query.list` reads
    // them: a node that enters into force in between is counted twice, which
    // the second decision finds, rather than not at all.
    let served = match merge {
        true => super::served::served_set(store, kb_id).await,
        false => None,
    };
    // At least one chunk, so `total` is read even under a scan cap of 0,
    // which then reports `truncated` as the working search does.
    loop {
        scan = chunk(store, kb_id, scan).await?;
        if !scan.wants_more() {
            break;
        }
    }
    #[cfg(test)]
    if merge {
        store.after_published_read().await;
    }
    // Without the served set, the search stays the published view's, and is
    // named so.
    let merged = served.is_some();
    if let Some(served) = served {
        scan = unserved(store, kb_id, (&g.coll, &served), scan).await;
    }
    let total = scan.total.unwrap_or(0);
    // As the working search: the cap ended the scan with revisions unexamined.
    let truncated = !empty && scan.scanned < total;
    // Ranked on the index, holding revision records only; the page asked for
    // is read again from its frozen sources and rendered for its excerpts.
    let ranked = mae_kb::text_search::page(scan.cands, bounds.offset, bounds.limit);
    let results = rendered(store, kb_id, ranked.items, scan.query).await?;
    let counted = scan.unserved;
    if !counted.is_empty() {
        let still = super::served::still_unserved(store, kb_id, counted.iter().cloned()).await;
        if still.len() < counted.len() {
            return Ok(Decided::Entered);
        }
    }
    Ok(Decided::Stands(Some(json!({
        "kb_id": kb_id,
        "view": if merged { "drafts" } else { "published" },
        "results": results,
        "matched": ranked.matched,
        "next_offset": ranked.next_offset,
        "scanned": scan.scanned,
        "total": total,
        "truncated": truncated,
        "unavailable": scan.unavailable,
    }))))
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
    let found = Found::Revision(Box::new(r.clone()));
    scan.cands
        .extend(Candidate::of(&r.node_id, &index, &scan.query, found));
}

/// For a draft reader, after the served revisions: the working copies of the
/// collection's unserved nodes, in node-id order, under the scan's remaining
/// budget, each counted in `total`.
async fn unserved(
    store: &DocStore,
    kb_id: &str,
    (coll, served): (&KbCollectionDoc, &BTreeSet<String>),
    mut scan: Scan,
) -> Scan {
    let mut open: Vec<String> = coll
        .list_nodes()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !served.contains(id))
        .collect();
    open.sort();
    open.dedup();
    scan.total = Some(scan.total.unwrap_or(0) + open.len());
    scan.unserved = open.clone();
    if scan.query.terms.is_empty() {
        return scan;
    }
    for id in open {
        if scan.scanned >= scan.bounds.max_scan_nodes {
            break;
        }
        scan.scanned += 1;
        let Some(doc) = working_doc(store, kb_id, &id).await else {
            continue;
        };
        let (title, body, tags) = (doc.title(), doc.body(), doc.tags());
        let index = crate::search_index::indexed(kb_id, &title, &body, &tags);
        let found = Found::Working(id.clone());
        scan.cands
            .extend(Candidate::of(&id, &index, &scan.query, found));
    }
    scan
}
