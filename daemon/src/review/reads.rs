//! The reads PR-4 builds: `kb/review.status`, `.pending` and `.events`, and
//! `kb/query.revisions` and `kb/query.get` with `revision`. Each answers from
//! one read snapshot of the review tables.
//!
//! No principal of anyone but the caller is ever returned by `status` or
//! `pending`: they are readable by every reader of the KB, and who is a member
//! is not (ADR-117 D1). `requested_by` carries the requester's label as a
//! member of the KB (ADR-117 D8), `null` for anyone else; the chain itself, which names principals, is `events`, owner only.

use crate::collab_handler::published_view::Caller;
use mae_mcp::protocol::McpError;
use mae_sync::kb::history::decode_content;
use mae_sync::kb::{KbNodeDoc, Role as SyncRole};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::chain::{self, ZERO_HASH};
use super::served::Decided;
use super::store::{self, Policy, Request, Revision};
use super::{
    cursor_position, gate, optional_str, owner_or_auditor_gate, page_limit, required_str,
    storage_fault, time,
};
use crate::doc_store::DocStore;
use crate::kb_query::KbQueryLimits;
use crate::oauth_self_issue::ValidatedPrincipal;

fn node_not_in_kb() -> McpError {
    McpError::node_not_in_kb("no such node in this KB".into())
}

fn t(ms: Option<i64>) -> Value {
    ms.map_or(Value::Null, |m| json!(time(m)))
}

/// What a revision still waits for (D8): the capacities its KB's
/// `required_acts` name, with a lowering's `extra` acts (Amendment 7, K4),
/// that no one has performed yet (`done`), each with the list that may
/// perform it. `performer` is the list's first entry (what a one-entry list,
/// the common case, shows) and `performers` the whole list.
fn waiting_for(
    p: &Policy,
    extra: &[String],
    revision_id: Option<&str>,
    done: &[String],
) -> Vec<Value> {
    super::classification::needed(&p.required_acts, extra)
        .iter()
        .filter(|a| !done.contains(a))
        .map(|a| {
            let (capacity, list) = if a == "reviewed" {
                ("review", &p.reviewers)
            } else {
                ("approve", &p.approvers)
            };
            let all: Vec<Value> = list.iter().map(store::Performer::to_json).collect();
            let mut w = json!({
                "capacity": capacity,
                "performer": all.first().cloned(),
                "performers": all,
            });
            if let Some(id) = revision_id {
                w["revision_id"] = json!(id);
            }
            w
        })
        .collect()
}

use store::EndNotes;

/// One revision as `status` and `kb/query.revisions` list it (E9).
fn revision_entry(
    r: &Revision,
    all: &[Revision],
    req: Option<&Request>,
    notes: &EndNotes,
    (signed, imports): (
        &std::collections::HashMap<String, String>,
        &std::collections::HashMap<String, super::import::ImportRecord>,
    ),
) -> Value {
    let (reason, with) = notes.get(&r.revision_id).cloned().unwrap_or_default();
    let superseded_by = all
        .iter()
        .find(|o| o.replaces.as_deref() == Some(&r.revision_id) && o.state != "in_review")
        .filter(|_| r.state == "superseded")
        .map(|o| o.revision_id.clone());
    json!({
        "revision_id": r.revision_id,
        "rev": r.rev_no,
        "state": r.state,
        "request_id": r.request_id,
        "set_name": req.and_then(|q| q.set_name.clone()),
        "source_sha256": r.source_sha256,
        "version": r.version,
        "created_at": time(r.created_at),
        "approved_at": t(r.approved_at),
        "in_force_since": t(r.in_force_since),
        "ended_at": t(r.ended_at),
        "reason": reason,
        "rejected_with": with,
        "replaces": r.replaces,
        "superseded_by": superseded_by,
        "imported": imports.get(&r.revision_id).map(|i| json!({
            "approved_by_name": i.approved_by_name,
            "approved_on": i.approved_on,
            "event_id": store::event_id(i.event_seq),
        })),
        "signed_pdf_sha256": signed.get(&r.revision_id),
        "approval_record": r.approval_record,
    })
}

/// A node's review record, from one snapshot.
struct NodeRecord {
    revs: Vec<Revision>,
    reqs: Vec<Request>,
    code: Option<String>,
    notes: EndNotes,
    /// The acts already done on each revision still in review.
    done: std::collections::HashMap<String, Vec<String>>,
    /// Each request's members, for the approved revision's `waiting_for`.
    members: std::collections::HashMap<String, Vec<Revision>>,
    /// The current signed PDF of each revision above that holds one (B1).
    signed: std::collections::HashMap<String, String>,
    /// The attested approval of each imported revision (E4).
    imports: std::collections::HashMap<String, super::import::ImportRecord>,
}

async fn node_record(store: &DocStore, kb_id: &str, node_id: &str) -> Result<NodeRecord, McpError> {
    let (kb, n) = (kb_id.to_string(), node_id.to_string());
    store
        .review_read(move |c| {
            let revs = store::node_revisions(c, &kb, &n)?;
            let mut reqs = Vec::new();
            let (mut done, mut members) = (Default::default(), Default::default());
            for r in &revs {
                if !reqs.iter().any(|q: &Request| q.request_id == r.request_id) {
                    reqs.extend(store::request(c, &kb, &r.request_id)?);
                }
                if r.state == "in_review" {
                    let acts = store::acts_of(c, &r.revision_id)?
                        .into_iter()
                        .map(|(a, _)| a)
                        .collect();
                    let d: &mut std::collections::HashMap<String, Vec<String>> = &mut done;
                    d.insert(r.revision_id.clone(), acts);
                }
                if r.state == "approved" {
                    let m: &mut std::collections::HashMap<String, Vec<Revision>> = &mut members;
                    m.insert(
                        r.request_id.clone(),
                        store::request_revisions(c, &r.request_id)?,
                    );
                }
            }
            let mut signed = std::collections::HashMap::new();
            let all = revs.iter().chain(members.values().flatten());
            for r in all {
                if let Some(a) = super::attach_store::current(c, &r.revision_id, "signed_pdf")? {
                    signed.insert(r.revision_id.clone(), a.sha256);
                }
            }
            let mut imports = std::collections::HashMap::new();
            for r in &revs {
                if let Some(i) = super::import::record(c, &r.revision_id)? {
                    imports.insert(r.revision_id.clone(), i);
                }
            }
            Ok(NodeRecord {
                imports,
                signed,
                code: store::node_code(c, &kb, &n)?,
                notes: store::end_notes(c, &kb, &n)?,
                revs,
                reqs,
                done,
                members,
            })
        })
        .await
        .map_err(storage_fault)
}

/// What an approved revision waits for (E9): the rest of its set, its signed
/// PDF (E3, O19), or an entry into force.
fn approved_waits_for(
    members: &[Revision],
    signed: &std::collections::HashMap<String, String>,
) -> &'static str {
    if members.iter().any(|m| m.state != "approved") {
        "set"
    } else if members
        .iter()
        .any(|m| m.approval_record == "signed_pdf" && !signed.contains_key(&m.revision_id))
    {
        "signed_pdf"
    } else {
        "enter_into_force"
    }
}

fn request_of<'a>(reqs: &'a [Request], r: &Revision) -> Option<&'a Request> {
    reqs.iter().find(|q| q.request_id == r.request_id)
}

/// The working copy's `version`, `None` when the node has no readable content.
async fn working_version(store: &DocStore, kb_id: &str, node_id: &str) -> Option<String> {
    let name = mae_sync::kb_node_doc_name(kb_id, node_id);
    if !store.has_durable_doc(&name).await {
        return None;
    }
    let state = store.encode_state(&name).await.ok()?;
    KbNodeDoc::from_bytes(&state).ok().map(|d| d.version())
}

/// `kb/review.status {kb_id, node_id}` (D8, E9): where one document is in
/// the flow. `draft` is exactly "the working copy's version differs from the
/// latest revision's frozen version"; a node never requested is a draft.
pub(super) async fn status(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
) -> Result<Value, McpError> {
    let (g, seen) = reader_gate(store, kb_id, who).await?;
    let node_id = required_str(params, "node_id")?;
    let read = (g, seen);
    if let Decided::Stands(v) = status_of(store, kb_id, &read, node_id, false).await? {
        return Ok(v);
    }
    // The node entered into force while its draft was read: as served.
    match status_of(store, kb_id, &read, node_id, true).await? {
        Decided::Stands(v) => Ok(v),
        Decided::Entered => Err(crate::collab_handler::published_view::refusal(kb_id)),
    }
}

/// One answer to [`status`]; `as_served` treats the node as served.
async fn status_of(
    store: &DocStore,
    kb_id: &str,
    (g, seen): &(super::Gated, Seen),
    node_id: &str,
    as_served: bool,
) -> Result<Decided<Value>, McpError> {
    let seen = *seen;
    let NodeRecord {
        revs,
        reqs,
        code,
        notes,
        done,
        members,
        signed,
        imports,
    } = node_record(store, kb_id, node_id).await?;
    let is_served = as_served || served(&revs);
    // Amendment 9 D4: a draft reader reads an unserved node's whole status; a
    // performer, any node's without the working copy's fields; any other
    // reader nothing. `Some(performer)`: the status is served, in that form.
    let shown = match seen {
        Seen::Full => Some(false),
        Seen::Reader { drafts: true, .. } if !is_served => Some(false),
        Seen::Reader {
            performer: true, ..
        } => Some(true),
        Seen::Reader { .. } => None,
    };
    let Some(performer) = shown else {
        return Err(crate::collab_handler::published_view::refusal(kb_id));
    };
    if !g.coll.has_node(node_id) && revs.is_empty() {
        return Err(node_not_in_kb());
    }
    let working = working_version(store, kb_id, node_id).await;
    // A draft reader's status that rests on the node being unserved is
    // decided again, after the read of its working copy.
    let by_grant = !is_served && matches!(seen, Seen::Reader { drafts: true, .. });
    if by_grant && !super::served::stays_unserved(store, kb_id, node_id).await {
        return Ok(Decided::Entered);
    }
    let draft = revs
        .last()
        .is_none_or(|r| Some(&r.version) != working.as_ref());
    let latest_in = |state: &str| revs.iter().rev().find(|r| r.state == state);
    let lowering = match latest_in("in_review") {
        Some(r) => super::acts::lowering_acts_of(store, r).await?,
        None => Vec::new(),
    };
    let in_review = latest_in("in_review").map(|r| {
        json!({
            "request_id": r.request_id,
            "revision_id": r.revision_id,
            "set_name": request_of(&reqs, r).and_then(|q| q.set_name.clone()),
            "waiting_for": waiting_for(&g.policy, &lowering, None, done.get(&r.revision_id).map_or(&[], |v| v)),
        })
    });
    let approved = latest_in("approved").map(|r| {
        json!({
            "request_id": r.request_id,
            "revision_id": r.revision_id,
            "rev": r.rev_no,
            "approved_at": t(r.approved_at),
            "waiting_for": approved_waits_for(
                members.get(&r.request_id).map_or(&[], |v| v),
                &signed,
            ),
        })
    });
    let in_force = latest_in("in_force").map(|r| {
        json!({
            "revision_id": r.revision_id,
            "rev": r.rev_no,
            "since": t(r.in_force_since),
            "approval_record": r.approval_record,
            "signed_pdf_sha256": signed.get(&r.revision_id),
        })
    });
    let entries: Vec<Value> = revs
        .iter()
        .map(|r| revision_entry(r, &revs, request_of(&reqs, r), &notes, (&signed, &imports)))
        .collect();
    let mut out = json!({
        "kb_id": kb_id,
        "node_id": node_id,
        "doc_code": code,
        "approval_record": g.policy.approval_record,
        "draft": draft,
        "working_version": working,
        "in_review": in_review,
        "approved": approved,
        "in_force": in_force,
        "revisions": entries,
    });
    if performer {
        // The working copy's fields are absent, not null: a client reads an
        // absent `draft` as unknown.
        let m = out.as_object_mut().expect("an object");
        m.remove("draft");
        m.remove("working_version");
    }
    Ok(Decided::Stands(out))
}

/// How `status` and `pending` serve a caller [`reader_gate`] let through: not
/// a reader (everything), or a reader who reviews or approves (`performer`:
/// the status without the working copy's fields, and every request), reads
/// drafts (`drafts`, Amendment 9 D4: an unserved node's whole status, and the
/// requests whose every member is unserved), or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Full,
    Reader { performer: bool, drafts: bool },
}

/// Whether `revs`, a node's revisions, make it served (Amendment 9 D1).
fn served(revs: &[Revision]) -> bool {
    revs.iter()
        .any(|r| super::SERVED_STATES.contains(&r.state.as_str()))
}

/// The gate of `status` and `pending`, with ADR-113 Amendment 5's rule: both
/// carry drafts (the `draft` flag, the open requests), so a reader is refused
/// them unless it reviews or approves on this KB, or reads drafts (Amendment
/// 9), and then sees what [`Seen`] says.
async fn reader_gate(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
) -> Result<(super::Gated, Seen), McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    let caller = Caller::signed_in(who);
    if !g.reader(caller) {
        return Ok((g, Seen::Full));
    }
    let (performer, drafts) = (performs(&g, who), g.draft_reader(caller));
    if !performer && !drafts {
        return Err(crate::collab_handler::published_view::refusal(kb_id));
    }
    Ok((g, Seen::Reader { performer, drafts }))
}

/// A reader who is a reviewer or approver of the KB (by member or group).
fn performs(g: &super::Gated, who: &ValidatedPrincipal) -> bool {
    super::acts::listed(&g.policy.reviewers, who) || super::acts::listed(&g.policy.approvers, who)
}

/// `kb/review.pending {kb_id, cursor?, limit?}` (D8, E9): the KB's open
/// requests, oldest first, paged by an opaque cursor.
pub(super) async fn pending(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let (g, seen) = reader_gate(store, kb_id, who).await?;
    let labels = super::in_force::Labels::of(&g.coll);
    let after = cursor_position(params)?;
    let limit = page_limit(params, limits)?;
    let kb = kb_id.to_string();
    let page = store
        .review_read(move |c| {
            if let Some(a) = after {
                if !store::request_ord_exists(c, &kb, a)? {
                    return Ok(None);
                }
            }
            let reqs = store::open_requests(c, &kb, after.unwrap_or(0), limit + 1)?;
            // A reader who reads drafts and acts on nothing.
            let drafts_only = seen
                == Seen::Reader {
                    performer: false,
                    drafts: true,
                };
            let served = match drafts_only {
                true => store::served_nodes(c, &kb)?,
                false => Default::default(),
            };
            let mut out = Vec::with_capacity(reqs.len());
            for q in reqs {
                let members = store::request_revisions(c, &q.request_id)?;
                let mut lowering = Vec::with_capacity(members.len());
                for m in &members {
                    lowering.push(if m.state == "in_review" {
                        super::classification::lowering_acts(c, m)?
                    } else {
                        Vec::new()
                    });
                }
                // A draft reader: only a request whose every member is unserved
                // (the request still moves the page, so paging is unchanged).
                let shown = !drafts_only || members.iter().all(|m| !served.contains(&m.node_id));
                out.push((q, members, lowering, shown));
            }
            Ok(Some(out))
        })
        .await
        .map_err(storage_fault)?
        .ok_or_else(|| {
            McpError::invalid_params("cursor", "cursor is not one this method issued".into())
        })?;
    let more = page.len() > limit;
    let page = &page[..page.len().min(limit)];
    let requests: Vec<Value> = page
        .iter()
        .filter(|(_, _, _, shown)| *shown)
        .map(|(q, members, lowering, _)| {
            let waiting: Vec<Value> = members
                .iter()
                .zip(lowering)
                .filter(|(r, _)| r.state == "in_review")
                .flat_map(|(r, extra)| waiting_for(&g.policy, extra, Some(&r.revision_id), &[]))
                .collect();
            let state = if members.iter().all(|r| r.state == "approved") {
                "approved"
            } else {
                "in_review"
            };
            json!({
                "request_id": q.request_id,
                "set_name": q.set_name,
                "state": state,
                "requested_by": { "label": labels.label(&q.requester) },
                "requested_at": time(q.created_at),
                "reason": q.reason,
                "in_force_on_approval": q.in_force_on_approval,
                "revisions": members.iter().map(|r| json!({
                    "revision_id": r.revision_id,
                    "node_id": r.node_id,
                    "doc_code": r.doc_code,
                    "state": r.state,
                })).collect::<Vec<_>>(),
                "waiting_for": waiting,
            })
        })
        .collect();
    let next = more
        .then(|| page.last().map(|(q, _, _, _)| q.ord.to_string()))
        .flatten();
    Ok(json!({ "kb_id": kb_id, "requests": requests, "next_cursor": next }))
}

/// The chain's header, every event from `after` (up to `limit`, 0 for all),
/// whether more follow, and the signed head over the whole chain as it stands
/// (E10). `None` for the header's key and the head when this daemon has no
/// signing identity.
pub(crate) async fn chain_page(
    store: &DocStore,
    kb_id: &str,
    after: u64,
    limit: usize,
) -> Result<(Value, Vec<Value>, bool, Value), McpError> {
    let kb = kb_id.to_string();
    let fetch = if limit == 0 { 0 } else { limit + 1 };
    #[cfg(test)]
    let hook = store.take_between_export_reads();
    // @ai-caution: [sync] One snapshot for both reads: the head signs `last`,
    // so it must be the last of the events read, not of a chain an act has
    // extended since.
    let (rows, last) = store
        .review_read(move |c| {
            let rows = store::events(c, &kb, after, fetch)?;
            #[cfg(test)]
            if let Some(hook) = hook {
                hook();
            }
            let last = store::last_event(c, &kb)?;
            Ok((rows, last))
        })
        .await
        .map_err(storage_fault)?;
    let more = limit != 0 && rows.len() > limit;
    let lines = rows
        .iter()
        .take(if limit == 0 { rows.len() } else { limit })
        .map(store::EventRow::export_line)
        .collect::<Result<Vec<_>, _>>()
        .map_err(storage_fault)?;
    let signer = store.signer().cloned();
    let header = match &signer {
        Some(s) => chain::header_line(kb_id, &s.public().to_bytes()),
        None => {
            json!({"type": "header", "format": chain::EXPORT_FORMAT, "kb_id": kb_id, "daemon_key": null})
        }
    };
    let head = match &signer {
        None => Value::Null,
        Some(s) => {
            let (seq, hash) = last.map_or((0, ZERO_HASH.to_string()), |l| (l.seq, l.entry_hash));
            chain::head_line(kb_id, seq, &hash, &time(store.now_ms() as i64), s).map_err(|e| {
                tracing::warn!(kb_id, error = %e, "publication review: head not signed");
                McpError::internal_fault("the event chain's head could not be signed".into())
            })?
        }
    };
    Ok((header, lines, more, head))
}

/// The whole chain as E10's JSON Lines export: header, events, signed head.
pub async fn export_lines(store: &DocStore, kb_id: &str) -> Result<Vec<Value>, McpError> {
    let (header, events, _, head) = chain_page(store, kb_id, 0, 0).await?;
    if head.is_null() {
        return Err(McpError::signer_unavailable(
            "no daemon identity to sign the export's head with".into(),
        ));
    }
    let mut out = vec![header];
    out.extend(events);
    out.push(head);
    Ok(out)
}

/// [`export_lines`] as the file holds it: what `kb review export` writes,
/// whether it reads the stopped store or the running daemon answers it.
pub async fn export_text(store: &DocStore, kb_id: &str) -> Result<String, McpError> {
    Ok(export_lines(store, kb_id)
        .await?
        .iter()
        .map(|l| l.to_string() + "\n")
        .collect())
}

/// `kb/review.events {kb_id, cursor?, limit?}` (E9, E10): the chain, paged,
/// with the current signed head on every page. The owner and ADR-117 D9's
/// auditor only: it names principals.
pub(super) async fn events(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let refusal = "the event chain is readable by the owner and the auditor only";
    owner_or_auditor_gate(store, kb_id, who, refusal).await?;
    let limit = page_limit(params, limits)?;
    let after = match cursor_position(params)? {
        None => 0,
        Some(a) => {
            let kb = kb_id.to_string();
            let last = store
                .review_read(move |c| store::last_event(c, &kb))
                .await
                .map_err(storage_fault)?
                .map_or(0, |l| l.seq);
            if a as u64 > last {
                return Err(McpError::invalid_params(
                    "cursor",
                    "cursor is not one this method issued".into(),
                ));
            }
            a as u64
        }
    };
    let (header, lines, more, head) = chain_page(store, kb_id, after, limit).await?;
    let next = more
        .then(|| {
            lines
                .last()
                .and_then(|l| l["seq"].as_u64())
                .map(|s| s.to_string())
        })
        .flatten();
    Ok(json!({
        "kb_id": kb_id,
        "header": header,
        "events": lines,
        "head": head,
        "next_cursor": next,
    }))
}

/// `kb/query.revisions {kb_id, node_id}`.
pub(super) async fn revisions(
    store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    params: &Value,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let g = gate(store, kb_id, principal, false).await?;
    let node_id = required_str(params, "node_id")?.to_string();
    let NodeRecord {
        mut revs,
        reqs,
        code,
        notes,
        signed,
        imports,
        ..
    } = node_record(store, kb_id, &node_id).await?;
    // ADR-113 Amendment 5: a reader sees published revisions only, and a node
    // with none answers as a missing one. A draft reader sees every revision
    // of an unserved node (Amendment 9 D4).
    let reader = !g.reads_drafts_of(caller, served(&revs)) && !g.lists_performer(caller);
    if reader {
        revs.retain(|r| super::PUBLISHED_STATES.contains(&r.state.as_str()));
    }
    if (reader || !g.coll.has_node(&node_id)) && revs.is_empty() {
        return Err(node_not_in_kb());
    }
    let entries: Vec<Value> = revs
        .iter()
        .map(|r| revision_entry(r, &revs, request_of(&reqs, r), &notes, (&signed, &imports)))
        .collect();
    Ok(json!({ "kb_id": kb_id, "node_id": node_id, "doc_code": code, "revisions": entries }))
}

/// `kb/query.get {kb_id, revision, node_id?}` (D5): the frozen node as the
/// working view shows a node, its frozen `version`, and its revision record.
/// The source is checked against its sha256 and its version before it is
/// served: a frozen source that no longer matches its record is a fault, not
/// a document.
pub(super) async fn get_revision(
    store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    params: &Value,
    max_body_bytes: usize,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let g = gate(store, kb_id, principal, false).await?;
    let revision_id = required_str(params, "revision")?;
    let named_node = optional_str(params, "node_id")?;
    let unknown = || McpError::unknown_revision("no such revision in this KB".into());
    let reply = || revision_reply(store, &g, kb_id, revision_id, named_node, max_body_bytes);
    if !g.reader(caller) || g.lists_performer(caller) {
        return reply().await;
    }
    // ADR-113 Amendment 5: a draft's revision answers as an unknown one,
    // except to a draft reader, for a node that is unserved (Amendment 9),
    // decided again after the read: should the node have entered into force,
    // the revision is answered as a served node's.
    for _ in 0..2 {
        let (kb, id) = (kb_id.to_string(), revision_id.to_string());
        let found = store
            .review_read(move |c| {
                let Some(r) = store::revision(c, &kb, &id)? else {
                    return Ok(None);
                };
                let served = store::node_served(c, &kb, &r.node_id)?;
                Ok(Some((r.state, r.node_id, served)))
            })
            .await
            .map_err(storage_fault)?;
        let (state, node, served) = found.ok_or_else(unknown)?;
        if super::PUBLISHED_STATES.contains(&state.as_str()) {
            return reply().await;
        }
        if !g.reads_drafts_of(caller, served) {
            return Err(unknown());
        }
        let read = reply().await;
        if super::served::stays_unserved(store, kb_id, &node).await {
            return read;
        }
    }
    Err(unknown())
}

/// A revision's frozen content and record, as `kb/query.get` returns it, for
/// a caller the gate admitted. `named_node`: the node the caller named, which
/// the revision must be of.
pub(super) async fn revision_reply(
    store: &DocStore,
    g: &super::Gated,
    kb_id: &str,
    revision_id: &str,
    named_node: Option<&str>,
    max_body_bytes: usize,
) -> Result<Value, McpError> {
    let (kb, id) = (kb_id.to_string(), revision_id.to_string());
    let found = store
        .review_read(move |c| {
            let Some(r) = store::revision(c, &kb, &id)? else {
                return Ok(None);
            };
            let src = store::source(c, &kb, &r.source_sha256)?;
            let acts = store::act_records(c, &r.revision_id)?;
            let files = super::attach_store::of_revision(c, &r.revision_id)?;
            Ok(Some((r, src, (acts, files))))
        })
        .await
        .map_err(storage_fault)?;
    let unknown = || McpError::unknown_revision("no such revision in this KB".into());
    let (r, src, (acts, files)) = found.ok_or_else(unknown)?;
    if named_node.is_some_and(|n| n != r.node_id.as_str()) {
        return Err(unknown());
    }
    let fault = |what: &str| McpError::internal_fault(format!("revision {revision_id}: {what}"));
    let src = src.ok_or_else(|| fault("its frozen source is missing"))?;
    if hex::encode(Sha256::digest(&src)) != r.source_sha256 {
        return Err(fault("its frozen source does not match its sha256"));
    }
    let node = decode_content(&src).map_err(|e| {
        tracing::warn!(kb_id, revision_id, error = %e, "publication review: source undecodable");
        fault("its frozen source does not decode")
    })?;
    if hex::encode(&node.digest()[..16]) != r.version {
        return Err(fault("its frozen source does not match its version"));
    }
    let truncated = node.body.len() > max_body_bytes;
    let mut out = crate::kb_query::content_fields(&node, g.coll.body_format().as_deref(), kb_id);
    let mut body = node.body.clone();
    if truncated {
        let mut end = max_body_bytes;
        while end > 0 && !body.is_char_boundary(end) {
            end -= 1;
        }
        body.truncate(end);
    }
    let ended = |state: &str| (r.state == state).then_some(r.ended_at).flatten();
    // Amendment 9 D3: published text, in force now or once (`state` says
    // which), or a draft's.
    let served = match super::PUBLISHED_STATES.contains(&r.state.as_str()) {
        true => crate::kb_query::PUBLISHED,
        false => crate::kb_query::WORKING,
    };
    out.extend(
        json!({
            "served": served,
            "kb_id": kb_id,
            "node_id": r.node_id,
            "encryption": "none",
            "version": r.version,
            "body": body,
            "body_truncated": truncated,
            "links": node.links,
            "revision": {
                "revision_id": r.revision_id,
                "doc_code": r.doc_code,
                "rev": r.rev_no,
                "state": r.state,
                "approval_record": r.approval_record,
                "approved_at": t(r.approved_at),
                "in_force_at": t(r.in_force_since),
                "superseded_at": t(ended("superseded")),
                "acts": acts,
                "attachments": super::attach::attachments_json(kb_id, &files),
            },
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
    );
    Ok(Value::Object(out))
}

/// `kb/review.policy {kb_id}`: the KB's review policy, for any member, and
/// what the caller itself may do under it. A plain read: it records nothing,
/// and a non-member or an unknown KB gets the gate's one refusal.
///
/// Who is on a list is the owner's to see (ADR-117 D1): a member who is not
/// the owner gets each entry's label in place of its id (`member: null`,
/// `group: null`). An entry with no label the daemon holds (a group the owner
/// gave no `group_labels` entry, a member no longer in the KB or whose stored
/// label is a key) has no `label`: the client supplies its own words, in its
/// own language. `you` is decided by the functions the gates themselves
/// use, from the same sign-in, so it never claims what an act would refuse.
pub(super) async fn policy(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), false).await?;
    let owner = g.shows_ids_to(&who.principal);
    let daemon_owned = store
        .signer()
        .is_some_and(|s| g.coll.owner() == s.fingerprint());
    let labels = super::in_force::Labels::of(&g.coll);
    let p = &g.policy;
    let entry = |x: &store::Performer| match x {
        store::Performer::Group(id) => {
            let mut e = json!({ "group": owner.then_some(id) });
            if let Some(l) = p.group_labels.get(id) {
                e["label"] = json!(l);
            }
            e
        }
        store::Performer::Member(m) => {
            let mut e = json!({ "member": owner.then_some(m) });
            if let Some(l) = labels.label(m) {
                e["label"] = json!(l);
            }
            e
        }
    };
    let list = |l: &[store::Performer]| l.iter().map(entry).collect::<Vec<_>>();
    let mut policy = json!({
        "review_enabled": p.review_enabled,
        "in_force_on_approval": p.in_force_on_approval,
        "required_acts": p.required_acts,
        "reviewers": list(&p.reviewers),
        "approvers": list(&p.approvers),
        "draft_readers": list(&p.draft_readers),
        "approval_requires_mfa": p.approval_requires_mfa,
        "forbid_self_approval": p.forbid_self_approval,
        "approval_requires_rendered_pdf": p.approval_requires_rendered_pdf,
        "approval_record": p.approval_record,
        "reauth_max_age_secs": p.reauth_max_age_secs,
        "attachment_retention_days": null,
        "code_prefixes": p.code_prefixes,
        "classification_key": p.classification_key,
        "classification_required": p.classification_required,
        "classification_lowering_acts": p.classification_lowering_acts,
        "vocabulary_node": p.vocabulary_node,
    });
    if owner {
        policy["group_labels"] = json!(p.group_labels);
    }
    Ok(json!({
        "kb_id": kb_id,
        "owner_kind": if daemon_owned { "daemon" } else { "person" },
        "policy": policy,
        "you": {
            "owner": owner,
            "may_set_policy": g.role == SyncRole::Owner,
            "capacities": capacities(&g, who, owner),
        },
    }))
}

/// What `who` may do on this KB, by the gates' own tests. Nothing while review
/// is off: every act and every document-control method refuses
/// `review_not_enabled` then (only `set_policy` is served, `may_set_policy`).
/// With it on: `reviewer` and
/// `approver` as `act` and `approve` decide them (a person, on the list),
/// `draft_reader` as every read surface does, and `document_control` (codes,
/// attachments, the event chain) as the owner.
fn capacities(g: &super::Gated, who: &ValidatedPrincipal, owner: bool) -> Vec<&'static str> {
    if !g.policy.review_enabled {
        return Vec::new();
    }
    let person = super::acts::person(who).is_ok();
    let mut out = Vec::new();
    if person && super::acts::listed(&g.policy.reviewers, who) {
        out.push("reviewer");
    }
    if person && super::acts::listed(&g.policy.approvers, who) {
        out.push("approver");
    }
    if g.policy.reads_drafts(Caller::signed_in(who)) {
        out.push("draft_reader");
    }
    if owner {
        out.push("document_control");
    }
    out
}
