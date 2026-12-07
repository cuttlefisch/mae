//! `kb/review.in_force {kb_id, cursor?, limit?}` (ADR-113 C10, Amendment 4):
//! the master list of controlled documents, one row per document with a
//! revision in force.
//!
//! Every reader of the KB may call it: a revision in force is published
//! (Amendment 5), and nothing here is a draft's. `approver` and `publisher`
//! are labels, never principals (ADR-117 D8): a member's label in the KB's
//! collection, else `null`. Rows are in node-id byte order, so a document
//! superseded between two pages is listed once, under its node.

use std::collections::HashMap;

use mae_mcp::protocol::McpError;
use mae_sync::kb::KbCollectionDoc;
use serde_json::{json, Value};

use super::store::{self, Revision};
use super::{gate, optional_str, page_limit, storage_fault, time};
use crate::doc_store::DocStore;
use crate::kb_query::KbQueryLimits;
use crate::oauth_self_issue::ValidatedPrincipal;

/// What one row needs from the review tables, read in one snapshot.
struct Row {
    rev: Revision,
    src: Option<Vec<u8>>,
    /// The principal of the revision's `approved` act, if any.
    approved_by: Option<String>,
    /// The principal who put its set in force, from the chain's event.
    published_by: Option<String>,
    signed_pdf: Option<String>,
    imported: Option<super::import::ImportRecord>,
}

pub(super) async fn in_force(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    let after = cursor(params)?;
    let limit = page_limit(params, limits)?;
    let kb = kb_id.to_string();
    let page = store
        .review_read(move |c| {
            let publishers = store::force_principals(c, &kb)?;
            let mut out = Vec::new();
            for rev in store::in_force_after(c, &kb, &after, limit + 1)? {
                let approved_by = store::acts_of(c, &rev.revision_id)?
                    .into_iter()
                    .find(|(act, _)| act == "approved")
                    .map(|(_, p)| p);
                out.push(Row {
                    src: store::source(c, &kb, &rev.source_sha256)?,
                    published_by: publishers.get(&rev.request_id).cloned(),
                    signed_pdf: super::attach_store::current(c, &rev.revision_id, "signed_pdf")?
                        .map(|a| a.sha256),
                    imported: super::import::record(c, &rev.revision_id)?,
                    approved_by,
                    rev,
                });
            }
            Ok(out)
        })
        .await
        .map_err(storage_fault)?;
    let more = page.len() > limit;
    let labels = Labels::of(&g.coll);
    let rows: Vec<Value> = page.iter().take(limit).map(|r| row(r, &labels)).collect();
    let next = more
        .then(|| page.get(limit - 1).map(|r| hex::encode(&r.rev.node_id)))
        .flatten();
    Ok(json!({ "kb_id": kb_id, "rows": rows, "next_cursor": next }))
}

/// The node id a cursor this method issued names; `""` for the first page.
fn cursor(params: &Value) -> Result<String, McpError> {
    let bad = || McpError::invalid_params("cursor", "cursor is not one this method issued".into());
    match optional_str(params, "cursor").map_err(|_| bad())? {
        None => Ok(String::new()),
        Some(c) => hex::decode(c)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|s| !s.is_empty())
            .ok_or_else(bad),
    }
}

fn row(r: &Row, labels: &Labels) -> Value {
    let node =
        super::published_anchors::verified(&r.rev.source_sha256, &r.rev.version, r.src.as_deref());
    let approver = match &r.imported {
        Some(i) => Some(i.approved_by_name.clone()),
        None => r.approved_by.as_deref().and_then(|p| labels.label(p)),
    };
    json!({
        "code": r.rev.doc_code,
        "title": node.map(|n| n.title),
        "rev": r.rev.rev_no,
        "state": r.rev.state,
        "since": r.rev.in_force_since.map(time),
        "approver": approver,
        "publisher": r.published_by.as_deref().and_then(|p| labels.label(p)),
        "type": r.rev.doc_type,
        // C10's marking is a property the KB names; no KB names one yet.
        "marking": Value::Null,
        "node_id": r.rev.node_id,
        "revision_id": r.rev.revision_id,
        "imported": r.imported.is_some(),
        "approval_record": r.rev.approval_record,
        "signed_pdf_sha256": r.signed_pdf,
    })
}

/// Whether `label` may be shown: not blank, not shaped like a key, and
/// holding no member's principal.
fn shows_no_principal(label: &str, keys: &[String]) -> bool {
    let l = label.trim();
    !l.is_empty()
        && !l.contains("SHA256:")
        && !keys.iter().any(|k| !k.is_empty() && l.contains(k.as_str()))
}

/// Members' labels by fingerprint (ADR-117 D8): what a reader may see of who
/// approved and who published.
pub(super) struct Labels(HashMap<String, String>);

impl Labels {
    pub(super) fn of(coll: &KbCollectionDoc) -> Self {
        let mut m: HashMap<String, String> = coll
            .member_roles()
            .into_iter()
            .map(|x| (x.fingerprint, x.label))
            .collect();
        let owner = coll.owner();
        if !owner.is_empty() {
            m.entry(owner).or_insert_with(|| coll.owner_label());
        }
        // A member added without a label is stored with its fingerprint as
        // the label: never show a principal (or any key) in its place.
        let keys: Vec<String> = m.keys().cloned().collect();
        m.retain(|_, l| shows_no_principal(l, &keys));
        Self(m)
    }

    /// `principal`'s label, `None` for anyone who is not a labelled member.
    pub(super) fn label(&self, principal: &str) -> Option<String> {
        self.0.get(principal).cloned()
    }
}
