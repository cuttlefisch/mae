//! `kb/review.by_code {kb_id, code, rev?}` (ADR-113 D2): open a document by
//! its code.
//!
//! The code names its node (a code is never freed, so an old code of a
//! renumbered node still does), and the node resolves to:
//! - its revision in force (`view: "in_force"`), for every caller;
//! - else, for a caller who may read this node's drafts (anyone but a reader,
//!   a performer, or a draft reader of an unserved node), its working copy
//!   (`view: "draft"`, with its open revision if it has one);
//! - else its last derogated revision (`view: "derogated"`), which is
//!   published;
//! - else nothing: `unknown_code`, the very answer a code that names nothing
//!   gets, so a reader cannot learn that a draft holds a code.
//!
//! With `rev`, the node's revision of that number (`view: "revision"`;
//! approval numbers a revision, so one in review has none); a reader is
//! given published revisions only, and any other number is
//! `unknown_revision`; a code whose node has nothing published is
//! `unknown_code` to a reader, with or without `rev`. Read access is `kb/review.in_force`'s. It records
//! nothing.

use mae_mcp::protocol::McpError;
use mae_sync::kb::KbNodeDoc;
use serde_json::{json, Value};

use super::served::Decided;
use super::store::{self, Revision};
use super::{gate, required_str, storage_fault, time, Gated, PUBLISHED_STATES};
use crate::collab_handler::published_view::Caller;
use crate::doc_store::DocStore;
use crate::oauth_self_issue::ValidatedPrincipal;

/// A revision waiting on an act, or approved and waiting to enter into force.
const OPEN_STATES: &[&str] = &["in_review", "approved"];

fn unknown_code() -> McpError {
    McpError::unknown_code("no such document code in this KB".into())
}

fn unknown_revision() -> McpError {
    McpError::unknown_revision("no such revision in this KB".into())
}

/// What the lookup reads, in one snapshot of the review tables.
struct Found {
    node_id: String,
    current_code: Option<String>,
    revs: Vec<Revision>,
}

/// One revision as the result shows it, with what its source and
/// attachments say.
struct Shown {
    rev: Revision,
    title: Option<String>,
    signed: Option<String>,
    rendered: Option<String>,
}

pub(super) async fn by_code(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    let code = required_str(params, "code")?.to_string();
    let (prefix, number) = super::methods::parse_code(&code).ok_or_else(|| {
        McpError::invalid_params(
            "code",
            "code is a KB prefix, a dash and a number (PRO-1)".into(),
        )
    })?;
    let rev = rev_param(params)?;
    let asked = Asked {
        code: code.clone(),
        prefix: prefix.to_string(),
        number,
        rev,
    };
    let caller = Caller::signed_in(who);
    if let Decided::Stands(v) = lookup(store, kb_id, &g, caller, &asked, false).await? {
        return Ok(v);
    }
    // The node entered into force while its draft was read: as served.
    match lookup(store, kb_id, &g, caller, &asked, true).await? {
        Decided::Stands(v) => Ok(v),
        Decided::Entered => Err(unknown_code()),
    }
}

/// What a `by_code` asks for.
struct Asked {
    code: String,
    prefix: String,
    number: i64,
    rev: Option<i64>,
}

/// One answer to [`by_code`]; `as_served` treats the node as served.
async fn lookup(
    store: &DocStore,
    kb_id: &str,
    g: &Gated,
    caller: Caller<'_>,
    asked: &Asked,
    as_served: bool,
) -> Result<Decided<Value>, McpError> {
    let Asked {
        code,
        prefix,
        number,
        rev,
    } = asked;
    let (number, rev) = (*number, *rev);
    let (kb, prefix) = (kb_id.to_string(), prefix.clone());
    let found = store
        .review_read(move |c| {
            let Some(node_id) = store::code_holder(c, &kb, &prefix, number)? else {
                return Ok(None);
            };
            Ok(Some(Found {
                current_code: store::node_code(c, &kb, &node_id)?,
                revs: store::node_revisions(c, &kb, &node_id)?,
                node_id,
            }))
        })
        .await
        .map_err(storage_fault)?;
    let f = found.ok_or_else(unknown_code)?;
    // Per node (ADR-113 Amendment 9 D4): a draft reader reads an unserved
    // node's drafts, and a served node's published revisions only.
    let served = as_served
        || f.revs
            .iter()
            .any(|r| super::SERVED_STATES.contains(&r.state.as_str()));
    let drafts = g.reads_drafts_of(caller, served) || g.lists_performer(caller);
    let published = |r: &&Revision| PUBLISHED_STATES.contains(&r.state.as_str());
    let (view, pick) = match rev {
        Some(n) => {
            // A node with nothing published is a draft a reader may not
            // know of: its code answers as one that names nothing, whatever
            // the number.
            if !drafts && !f.revs.iter().any(|r| published(&r)) {
                return Err(unknown_code());
            }
            let r = f.revs.iter().find(|r| r.rev_no == Some(n));
            let r = r
                .filter(|r| drafts || published(r))
                .ok_or_else(unknown_revision)?;
            ("revision", Some(r))
        }
        None => match f
            .revs
            .iter()
            .find(|r| super::SERVED_STATES.contains(&r.state.as_str()))
        {
            Some(r) => ("in_force", Some(r)),
            None if drafts && g.coll.has_node(&f.node_id) => {
                let open = f
                    .revs
                    .iter()
                    .rev()
                    .find(|r| OPEN_STATES.contains(&r.state.as_str()));
                ("draft", open)
            }
            None => {
                let last = f.revs.iter().rev().find(|r| r.state == "derogated");
                ("derogated", Some(last.ok_or_else(unknown_code)?))
            }
        },
    };
    let shown = match pick {
        Some(r) => Some(shown(store, kb_id, r.clone()).await?),
        None => None,
    };
    let title = if view == "draft" {
        working_title(store, kb_id, &f.node_id).await
    } else {
        shown.as_ref().and_then(|s| s.title.clone())
    };
    // A draft reader's answer that rested on the node being unserved is
    // decided again, after the last read of its working content.
    let by_grant = !served && g.draft_reader(caller) && !g.lists_performer(caller);
    if by_grant && !super::served::stays_unserved(store, kb_id, &f.node_id).await {
        return Ok(Decided::Entered);
    }
    Ok(Decided::Stands(json!({
        "kb_id": kb_id,
        "code": code,
        "current_code": f.current_code,
        "node_id": f.node_id,
        "view": view,
        "title": title,
        "revision": shown.as_ref().map(revision_json),
    })))
}

/// `rev`, a revision number: absent, or a non-negative integer.
fn rev_param(params: &Value) -> Result<Option<i64>, McpError> {
    match params.get("rev") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| i64::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| {
                McpError::invalid_params("rev", "rev is a revision number (0, 1, …)".into())
            }),
    }
}

async fn shown(store: &DocStore, kb_id: &str, rev: Revision) -> Result<Shown, McpError> {
    let kb = kb_id.to_string();
    store
        .review_read(move |c| {
            let src = store::source(c, &kb, &rev.source_sha256)?;
            let node = super::published_anchors::verified(
                &rev.source_sha256,
                &rev.version,
                src.as_deref(),
            );
            let att = |kind: &str| {
                super::attach_store::current(c, &rev.revision_id, kind).map(|a| a.map(|a| a.sha256))
            };
            Ok(Shown {
                title: node.map(|n| n.title),
                signed: att("signed_pdf")?,
                rendered: att("rendered_pdf")?,
                rev,
            })
        })
        .await
        .map_err(storage_fault)
}

fn revision_json(s: &Shown) -> Value {
    json!({
        "revision_id": s.rev.revision_id,
        "rev": s.rev.rev_no,
        "state": s.rev.state,
        "since": s.rev.in_force_since.map(time),
        "title": s.title,
        "approval_record": s.rev.approval_record,
        "signed_pdf_sha256": s.signed,
        "rendered_pdf_sha256": s.rendered,
    })
}

/// The working copy's title, `None` when the node has no readable content.
async fn working_title(store: &DocStore, kb_id: &str, node_id: &str) -> Option<String> {
    let name = mae_sync::kb_node_doc_name(kb_id, node_id);
    if !store.has_durable_doc(&name).await {
        return None;
    }
    let state = store.encode_state(&name).await.ok()?;
    KbNodeDoc::from_bytes(&state).ok().map(|d| d.title())
}
