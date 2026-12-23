//! The writer methods PR-4 builds: `kb/review.request`, `.withdraw` (by the
//! requester), `.set_policy` (switch, mode, `required_acts`,
//! `approval_record`, code prefixes) and `.set_code`. Each change and its
//! event commit in one transaction (D7), or neither does.

use std::collections::{BTreeMap, BTreeSet};

use mae_mcp::protocol::McpError;
use mae_sync::kb::Role as SyncRole;
use serde_json::{json, Map, Value};

use super::store::{self, NewEvent, Performer, Policy, Request, Revision};
use super::{
    actor, gate, optional_bool, optional_str, over_limit, require_role, required_str,
    required_text, signer, storage_fault, time, within_bytes, MAX_CODE_PREFIXES, MAX_REASON_BYTES,
    MAX_REQUEST_NODES, MAX_SET_NAME_BYTES,
};
use crate::doc_store::{DocStore, FreezeError, Frozen};
use crate::kb_query::KbQueryLimits;
use crate::oauth_self_issue::ValidatedPrincipal;
use crate::storage::StorageError;

/// A revision is open while its request can still move: in review, or
/// approved and not yet in force.
pub(super) const OPEN_STATES: &[&str] = &["in_review", "approved"];
/// States a withdrawal can no longer end (E1): only a successor or a
/// derogation ends a revision in force.
pub(super) const ENDED_BY_FORCE: &[&str] = &["in_force", "superseded", "derogated"];

/// An opaque identifier (E9): `prefix-` and 16 random hex digits.
pub(super) fn new_id(prefix: &str) -> String {
    let mut b = [0u8; 8];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut b);
    format!("{prefix}-{}", hex::encode(b))
}

fn node_not_in_kb() -> McpError {
    McpError::node_not_in_kb("no such node in this KB".into())
}

/// A refusal decided inside a transaction, or the transaction's own failure.
pub(super) type TxnResult<T> = Result<Result<T, McpError>, StorageError>;

pub(super) fn flatten<T>(r: TxnResult<T>) -> Result<T, McpError> {
    r.map_err(storage_fault)?
}

/// `nodes: [{node_id, version}]`: at least one, at most `max` (refused with
/// the cap in `data.limit`), no node twice.
fn parse_nodes(params: &Value, max: usize) -> Result<Vec<(String, String)>, McpError> {
    let bad = |m: &str| McpError::invalid_params("nodes", m.to_string());
    let list = params
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("nodes must be an array of {node_id, version}"))?;
    if list.is_empty() {
        return Err(bad("nodes must name at least one node"));
    }
    if list.len() > max {
        return Err(over_limit(
            "nodes",
            format!("a request names at most {max} nodes"),
            max,
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for n in list {
        let (Some(node_id), Some(version)) = (
            n.get("node_id").and_then(Value::as_str),
            n.get("version").and_then(Value::as_str),
        ) else {
            return Err(bad("each node needs a string node_id and version"));
        };
        if !seen.insert(node_id.to_string()) {
            return Err(bad("a node is named twice"));
        }
        out.push((node_id.to_string(), version.to_string()));
    }
    Ok(out)
}

/// The first open revision among `nodes`, as `(node_id, state)`.
fn first_open(
    c: &sqlite::Connection,
    kb_id: &str,
    nodes: &[String],
) -> Result<Option<(String, String)>, StorageError> {
    for n in nodes {
        if let Some(r) = store::node_revisions_in(c, kb_id, n, OPEN_STATES)?.first() {
            return Ok(Some((n.clone(), r.state.clone())));
        }
    }
    Ok(None)
}

fn already_open(node_id: &str, state: &str) -> McpError {
    McpError::invalid_transition(
        format!("node {node_id} already has a revision {state}; withdraw it first"),
        state,
        "request",
        None,
    )
}

/// `kb/review.request` (D2, D8, E9): freeze each node at the version the
/// requester names and open one request over them.
pub(super) async fn request(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    require_role(&g, SyncRole::Editor, "a member with Edit")?;
    let nodes = parse_nodes(params, MAX_REQUEST_NODES.min(limits.max_scan_nodes).max(1))?;
    let reason = required_text(params, "reason")?.to_string();
    within_bytes("reason", &reason, MAX_REASON_BYTES)?;
    let set_name = optional_str(params, "set_name")?.map(str::to_string);
    let name = set_name.as_deref().unwrap_or_default();
    within_bytes("set_name", name, MAX_SET_NAME_BYTES)?;
    let asked = optional_bool(params, "in_force_on_approval")?;
    // D3: a requester may only tighten; loosening is the owner's.
    if asked == Some(true) && !g.policy.in_force_on_approval && g.role != SyncRole::Owner {
        return Err(McpError::role_forbidden(
            "only the owner may loosen in_force_on_approval".into(),
            None,
        ));
    }
    let in_force_on_approval = asked.unwrap_or(g.policy.in_force_on_approval);
    let signer = signer(store)?;
    if nodes.iter().any(|(n, _)| !g.coll.has_node(n)) {
        return Err(node_not_in_kb());
    }
    let ids: Vec<String> = nodes.iter().map(|(n, _)| n.clone()).collect();
    super::classification::vocabulary_alone(&g.policy, &ids)?;
    let (kb, check) = (kb_id.to_string(), ids.clone());
    if let Some((n, s)) = store
        .review_read(move |c| first_open(c, &kb, &check))
        .await
        .map_err(storage_fault)?
    {
        return Err(already_open(&n, &s));
    }
    classified_before_freezing(store, kb_id, &g.policy, &nodes).await?;
    // Held to the commit, so a switch to E2E serializes with this request
    // (`doc_store_e2e_switch`): under it, the KB must still be plaintext.
    let _switch = store.e2e_switch_gate(kb_id).await;
    still_plaintext(store, kb_id).await?;
    let mut frozen = Vec::with_capacity(nodes.len());
    for (node_id, version) in &nodes {
        frozen.push(match store.review_freeze(kb_id, node_id, version).await {
            Ok(f) => f,
            Err(FreezeError::Stale { current }) => {
                return Err(McpError::stale_version(
                    "node has changed since that version".into(),
                    node_id,
                    &current,
                ))
            }
            Err(FreezeError::Unreadable(m)) => return Err(McpError::internal_fault(m)),
            Err(FreezeError::Storage(e)) => return Err(storage_fault(e)),
        });
    }
    let req = Request {
        ord: 0,
        request_id: new_id("rq"),
        kb_id: kb_id.to_string(),
        set_name,
        in_force_on_approval,
        reason,
        requester: who.principal.clone(),
        requester_kind: who.kind.as_str().to_string(),
        created_at: store.now_ms() as i64,
        ended_at: None,
        end_reason: None,
    };
    let actor = actor(who);
    let out = store
        .review_write(move |c| record_request(c, &signer, req, frozen, ids, actor))
        .await;
    flatten(out)
}

/// Amendment 7, K2, before anything is frozen: each node's working copy, when
/// it still stands at the version named (else the freeze answers
/// `stale_version`), against the approved list. So a refused request leaves
/// no frozen version in history; `record_request` judges the frozen content
/// again, under the writer, against the list as it is then.
async fn classified_before_freezing(
    store: &DocStore,
    kb_id: &str,
    p: &Policy,
    nodes: &[(String, String)],
) -> Result<(), McpError> {
    if p.classification_key.is_none() {
        return Ok(());
    }
    let (kb, pc) = (kb_id.to_string(), p.clone());
    let list = store
        .review_read(move |c| super::classification::approved_list(c, &kb, &pc))
        .await
        .map_err(storage_fault)?;
    for (node_id, version) in nodes {
        let name = mae_sync::kb_node_doc_name(kb_id, node_id);
        let Ok(state) = store.encode_state(&name).await else {
            continue;
        };
        let Ok(doc) = mae_sync::kb::KbNodeDoc::from_bytes(&state) else {
            continue;
        };
        if doc.version() == *version {
            super::classification::verdict(p, list.as_deref(), node_id, &doc.properties())?;
        }
    }
    Ok(())
}

/// Refuse `e2e_unsupported` when `kb_id` has become E2E since the gate read
/// it. Called under the KB's switch gate.
async fn still_plaintext(store: &DocStore, kb_id: &str) -> Result<(), McpError> {
    let coll = crate::collab_handler::load_collection(store, kb_id)
        .await
        .map_err(|r| {
            tracing::warn!(kb_id, error = %r.message, "publication review: collection unreadable");
            McpError::internal_fault("the KB's collection could not be read".into())
        })?;
    if store.collection_is_e2e(kb_id, &coll).await {
        return Err(McpError::e2e_unsupported(
            "publication review serves plaintext KBs only".into(),
        ));
    }
    Ok(())
}

/// Amendment 7, K2, under the writer: each frozen node's value against the
/// list approved now, in order, or the first refusal.
fn frozen_markings(
    c: &sqlite::Connection,
    kb_id: &str,
    frozen: &[Frozen],
) -> TxnResult<Vec<Option<String>>> {
    let policy = store::policy(c, kb_id)?;
    let list = super::classification::approved_list(c, kb_id, &policy)?;
    let mut markings = Vec::with_capacity(frozen.len());
    for f in frozen {
        let props = &f.node.properties;
        match super::classification::verdict(&policy, list.as_deref(), &f.node.id, props) {
            Ok(m) => markings.push(m),
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Ok(markings))
}

/// The request's rows and its `request` event, in the caller's transaction.
/// Re-checks that no node is already open: two requests racing past the
/// first check are decided here, under the writer, and the loser writes
/// nothing (its freeze versions stay, as plain history).
fn record_request(
    c: &sqlite::Connection,
    signer: &mae_mcp::identity::Identity,
    req: Request,
    frozen: Vec<Frozen>,
    ids: Vec<String>,
    actor: Value,
) -> TxnResult<Value> {
    if let Some((n, s)) = first_open(c, &req.kb_id, &ids)? {
        return Ok(Err(already_open(&n, &s)));
    }
    let policy = store::policy(c, &req.kb_id)?;
    if let Err(e) = super::classification::vocabulary_alone(&policy, &ids) {
        return Ok(Err(e));
    }
    let markings = match frozen_markings(c, &req.kb_id, &frozen)? {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    store::insert_request(c, &req)?;
    let approval_record = store::policy(c, &req.kb_id)?.approval_record; // E3: when requested
    let mut answer = Vec::with_capacity(frozen.len());
    let mut logged = Vec::with_capacity(frozen.len());
    for (i, f) in frozen.into_iter().enumerate() {
        let node_id = f.node.id.clone();
        let replaces = store::node_revisions_in(c, &req.kb_id, &node_id, &["in_force"])?
            .last()
            .map(|r| r.revision_id.clone());
        let rev = Revision {
            revision_id: format!("{}-{}", req.request_id.replacen("rq-", "rv-", 1), i + 1),
            kb_id: req.kb_id.clone(),
            node_id: node_id.clone(),
            request_id: req.request_id.clone(),
            doc_code: store::node_code(c, &req.kb_id, &node_id)?,
            rev_no: None,
            source_sha256: f.source_sha256.clone(),
            version: f.version.clone(),
            cutoff_wal: f.cutoff_wal,
            history_seq: f.history_seq,
            state: "in_review".into(),
            doc_type: None,
            template_id: None,
            template_sha256: None,
            approval_record: approval_record.clone(),
            replaces,
            created_by: req.requester.clone(),
            created_by_kind: req.requester_kind.clone(),
            created_at: req.created_at,
            approved_at: None,
            in_force_since: None,
            ended_at: None,
        };
        store::put_source(c, &req.kb_id, &f.source_sha256, &f.content)?;
        store::insert_revision(c, &rev)?;
        store::set_marking(c, &rev.revision_id, markings[i].as_deref())?;
        answer.push(json!({
            "revision_id": rev.revision_id,
            "node_id": node_id,
            "rev": null,
            "source_sha256": rev.source_sha256,
        }));
        logged.push(json!({
            "revision_id": rev.revision_id,
            "node_id": node_id,
            "doc_code": rev.doc_code,
            "version": rev.version,
            "source_sha256": rev.source_sha256,
            "cutoff_wal": rev.cutoff_wal,
            "history_seq": rev.history_seq,
            "replaces": rev.replaces,
        }));
    }
    let seq = store::append_event(
        c,
        signer,
        NewEvent {
            kb_id: &req.kb_id,
            kind: "request",
            at: time(req.created_at),
            actor,
            payload: json!({
                "request_id": req.request_id,
                "set_name": req.set_name,
                "in_force_on_approval": req.in_force_on_approval,
                "reason": req.reason,
                "revisions": logged,
            }),
        },
    )?;
    Ok(Ok(json!({
        "request_id": req.request_id,
        "event_id": store::event_id(seq),
        "state": "in_review",
        "revisions": answer,
    })))
}

/// `kb/review.withdraw` (E2), PR-4's part: by the requester, before entry
/// into force; it ends the whole request, every member `withdrawn`. A listed
/// approver's withdrawal comes with the lists (PR-5): until then, anyone
/// else is `not_approver`.
pub(super) async fn withdraw(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    let request_id = required_str(params, "request_id")?.to_string();
    let reason = required_text(params, "reason")?.to_string();
    within_bytes("reason", &reason, MAX_REASON_BYTES)?;
    // E2: a listed approver who is a person and an author of no member may
    // withdraw too; anyone else gets the requester's refusal.
    let approver =
        super::acts::approver_may_withdraw(store, kb_id, &request_id, who, &g.policy.approvers)
            .await?;
    // Withdrawing as an approver is a person's act; as the requester, it is not.
    let satisfied = match approver {
        true => super::strength::floor(store, who)?,
        false => None,
    };
    let signer = signer(store)?;
    let (kb, principal, actor) = (
        kb_id.to_string(),
        who.principal.clone(),
        super::strength::actor(who, &satisfied),
    );
    let at = store.now_ms() as i64;
    flatten(
        store
            .review_write(move |c| {
                let who = Withdrawer {
                    principal: &principal,
                    approver,
                };
                record_withdrawal(c, &signer, &kb, &request_id, &reason, who, actor, at)
            })
            .await,
    )
}

/// Who is withdrawing: their principal, and whether they qualified as a
/// listed approver (checked before the write, E2).
struct Withdrawer<'a> {
    principal: &'a str,
    approver: bool,
}

#[allow(clippy::too_many_arguments)]
fn record_withdrawal(
    c: &sqlite::Connection,
    signer: &mae_mcp::identity::Identity,
    kb_id: &str,
    request_id: &str,
    reason: &str,
    who: Withdrawer<'_>,
    actor: Value,
    at: i64,
) -> TxnResult<Value> {
    let Some(req) = store::request(c, kb_id, request_id)? else {
        return Ok(Err(McpError::unknown_request(
            "no such request in this KB".into(),
        )));
    };
    // Before anything about its state: a non-requester learns nothing of where
    // the request stands (open, ended or in force) from the refusal.
    if req.requester != who.principal && !who.approver {
        return Ok(Err(McpError::not_approver(
            "only the requester or a listed approver may withdraw this request".into(),
        )));
    }
    let members = store::request_revisions(c, request_id)?;
    if let Some(r) = members
        .iter()
        .find(|r| !OPEN_STATES.contains(&r.state.as_str()))
    {
        let message = if ENDED_BY_FORCE.contains(&r.state.as_str()) {
            "a revision in force is ended only by a successor or a derogation"
        } else {
            "the request has already ended"
        };
        return Ok(Err(McpError::invalid_transition(
            message.into(),
            &r.state,
            "withdraw",
            None,
        )));
    }
    store::end_request_revisions(c, request_id, "withdrawn", at)?;
    store::end_request(c, request_id, at, "withdrawn")?;
    let seq = store::append_event(
        c,
        signer,
        NewEvent {
            kb_id,
            kind: "withdraw",
            at: time(at),
            actor,
            payload: json!({
                "request_id": request_id,
                "reason": reason,
                "revisions": members.iter().map(|r| r.revision_id.clone()).collect::<Vec<_>>(),
            }),
        },
    )?;
    Ok(Ok(json!({ "event_id": store::event_id(seq) })))
}

/// The policy fields a later PR adds (refused until then, never silently
/// ignored).
const LATER_FIELDS: &[&str] = &["attachment_retention_days"];
const ACTS: &[&str] = &["reviewed", "approved"];
const RECORDS: &[&str] = &["act", "signed_pdf"];

/// A document-code prefix: an uppercase letter, then up to fifteen uppercase
/// letters or digits (`PRO`, `IT`, `REG`).
fn valid_prefix(p: &str) -> bool {
    let mut b = p.bytes();
    b.next().is_some_and(|c| c.is_ascii_uppercase())
        && p.len() <= 16
        && b.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn string_list(params: &Value, name: &str) -> Result<Option<Vec<String>>, McpError> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .map(Some)
            .ok_or_else(|| McpError::invalid_params(name, format!("{name} must be strings"))),
        Some(_) => Err(McpError::invalid_params(
            name,
            format!("{name} must be an array"),
        )),
    }
}

/// Most performers one list may name, and the longest group or member
/// string: a policy row is read on every act, so it stays small.
const MAX_PERFORMERS: usize = 64;
const MAX_PERFORMER_BYTES: usize = 256;

/// A performer list from `params`, if present: objects with exactly one of
/// `group` or `member`, distinct, a member a fingerprint (D3, Amendment 3).
fn performer_list(params: &Value, name: &str) -> Result<Option<Vec<Performer>>, McpError> {
    let Some(v) = params.get(name).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let bad = || {
        McpError::invalid_params(
            name,
            format!(
                "{name} must be an array of {{\"group\": name}} or {{\"member\": fingerprint}}"
            ),
        )
    };
    let items = v.as_array().ok_or_else(bad)?;
    if items.len() > MAX_PERFORMERS {
        return Err(over_limit(
            name,
            format!("{name} names at most {MAX_PERFORMERS} performers"),
            MAX_PERFORMERS,
        ));
    }
    let list: Vec<Performer> = items
        .iter()
        .map(Performer::from_json)
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    for p in &list {
        let (Performer::Group(x) | Performer::Member(x)) = p;
        within_bytes(name, x, MAX_PERFORMER_BYTES)?;
        if let Performer::Member(m) = p {
            if !crate::identity_binding::is_fingerprint(m) {
                return Err(bad());
            }
        }
    }
    let unique: BTreeSet<_> = list
        .iter()
        .map(Performer::to_json)
        .map(|j| j.to_string())
        .collect();
    if unique.len() != list.len() {
        return Err(bad());
    }
    Ok(Some(list))
}

/// Most group labels a policy keeps: one for every performer its three lists
/// can name.
const MAX_GROUP_LABELS: usize = 3 * MAX_PERFORMERS;
/// Largest group label, in UTF-8 bytes: a title, as long as a set name.
const MAX_GROUP_LABEL_BYTES: usize = super::MAX_SET_NAME_BYTES;

/// `group_labels`, if given: `{group id: display name}`, replacing the whole
/// map. Each id is a performer-sized string, each name non-empty, without
/// control characters, at most [`MAX_GROUP_LABEL_BYTES`].
fn group_labels(params: &Value) -> Result<Option<BTreeMap<String, String>>, McpError> {
    let Some(v) = params.get("group_labels") else {
        return Ok(None);
    };
    let bad = || {
        McpError::invalid_params(
            "group_labels",
            "group_labels must map each group id to a non-empty display name".into(),
        )
    };
    let o = v.as_object().ok_or_else(bad)?;
    if o.len() > MAX_GROUP_LABELS {
        return Err(over_limit(
            "group_labels",
            format!("group_labels names at most {MAX_GROUP_LABELS} groups"),
            MAX_GROUP_LABELS,
        ));
    }
    let mut out = BTreeMap::new();
    for (g, l) in o {
        let l = l.as_str().ok_or_else(bad)?;
        if !shown_text(g) || !shown_text(l) {
            return Err(bad());
        }
        within_bytes("group_labels", g, MAX_PERFORMER_BYTES)?;
        within_bytes("group_labels", l, MAX_GROUP_LABEL_BYTES)?;
        out.insert(g.clone(), l.to_string());
    }
    Ok(Some(out))
}

/// Whether `s` may be shown to members as an id or a name: not blank, and
/// without control or invisible formatting characters (bidirectional
/// overrides, zero-width marks) that could make it read as another.
fn shown_text(s: &str) -> bool {
    !s.trim().is_empty() && !s.chars().any(|c| c.is_control() || invisible_format(c))
}

/// The Unicode format characters (`Cf`) a label could hide or reorder text
/// with: the soft hyphen, the Arabic letter mark, the Mongolian vowel
/// separator, zero-width and directional marks, embeddings and isolates,
/// invisible operators, and the byte-order mark.
fn invisible_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

/// E8: a KB's window may only shorten the operator's `op_max`, and never go
/// under 60 seconds (the clock leeway).
fn reauth_window(params: &Value, op_max: u64) -> Result<Option<Option<u64>>, McpError> {
    let Some(v) = params.get("reauth_max_age_secs") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(Some(None));
    }
    let min = crate::sign_in::MIN_REAUTH_MAX_AGE_SECS;
    match v.as_u64() {
        Some(w) if (min..=op_max).contains(&w) => Ok(Some(Some(w))),
        _ => Err(McpError::invalid_params(
            "reauth_max_age_secs",
            format!(
                "reauth_max_age_secs must be a whole number of seconds from {min} to this \
                 daemon's {op_max}, or null for the daemon's"
            ),
        )),
    }
}

/// The policy's on/off switches and E8's window, as `params` sets them.
fn set_switches(p: &mut Policy, params: &Value, op_max: u64) -> Result<(), McpError> {
    let switches: [(&str, &mut bool); 5] = [
        ("review_enabled", &mut p.review_enabled),
        (
            "approval_requires_rendered_pdf",
            &mut p.approval_requires_rendered_pdf,
        ),
        ("approval_requires_mfa", &mut p.approval_requires_mfa),
        ("in_force_on_approval", &mut p.in_force_on_approval),
        ("forbid_self_approval", &mut p.forbid_self_approval),
    ];
    for (name, field) in switches {
        if let Some(b) = optional_bool(params, name)? {
            *field = b;
        }
    }
    if let Some(w) = reauth_window(params, op_max)? {
        p.reauth_max_age_secs = w;
    }
    Ok(())
}

/// Amendment 7's policy fields. Only the owner sets them, and only as a
/// person: an agent never chooses what bounds a document's classification
/// (K5, principle #16).
pub(super) const CLASSIFICATION_FIELDS: &[&str] = &[
    "classification_key",
    "classification_required",
    "classification_lowering_acts",
    "vocabulary_node",
];

/// Longest classification key, in bytes (K1).
const MAX_CLASSIFICATION_KEY_BYTES: usize = 64;

/// A property name for K1: a letter, then letters, digits, `_` or `-`, at
/// most [`MAX_CLASSIFICATION_KEY_BYTES`]. Stored in lower case, as ingest
/// stores property names.
fn classification_key(params: &Value) -> Result<Option<Option<String>>, McpError> {
    let Some(v) = params.get("classification_key") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(Some(None));
    }
    let ok = v.as_str().filter(|k| {
        k.len() <= MAX_CLASSIFICATION_KEY_BYTES
            && k.starts_with(|c: char| c.is_ascii_alphabetic())
            && k.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    });
    match ok {
        Some(k) => Ok(Some(Some(k.to_ascii_lowercase()))),
        None => Err(McpError::invalid_params(
            "classification_key",
            "classification_key must be a property name (a letter, then letters, digits, _ or -, \
             at most 64), or null to turn classification off"
                .into(),
        )),
    }
}

/// K4's `classification_lowering_acts`: distinct acts other than `approved`,
/// which every revision needs anyway.
fn lowering_acts(params: &Value) -> Result<Option<Vec<String>>, McpError> {
    let Some(acts) = string_list(params, "classification_lowering_acts")? else {
        return Ok(None);
    };
    let set: BTreeSet<&str> = acts.iter().map(String::as_str).collect();
    if set.len() != acts.len() || set.iter().any(|a| *a == "approved" || !ACTS.contains(a)) {
        return Err(McpError::invalid_params(
            "classification_lowering_acts",
            "classification_lowering_acts names acts other than \"approved\" (today \"reviewed\"), \
             each once"
                .into(),
        ));
    }
    Ok(Some(acts))
}

/// Amendment 7's fields, as `params` sets them.
fn set_classification(p: &mut Policy, params: &Value) -> Result<(), McpError> {
    if let Some(k) = classification_key(params)? {
        p.classification_key = k;
    }
    if let Some(b) = optional_bool(params, "classification_required")? {
        p.classification_required = b;
    }
    if let Some(acts) = lowering_acts(params)? {
        p.classification_lowering_acts = acts;
    }
    match params.get("vocabulary_node") {
        None => {}
        Some(Value::Null) => p.vocabulary_node = None,
        Some(Value::String(n)) if !n.trim().is_empty() => {
            within_bytes("vocabulary_node", n, MAX_PERFORMER_BYTES)?;
            p.vocabulary_node = Some(n.clone());
        }
        Some(_) => {
            return Err(McpError::invalid_params(
                "vocabulary_node",
                "vocabulary_node must be a node id of this KB, or null".into(),
            ))
        }
    }
    Ok(())
}

/// The policy as `params` would leave it, and the reason, if one is needed.
/// `op_max` is the operator's window, the longest a KB may set (E8).
fn proposed_policy(
    current: &Policy,
    params: &Value,
    op_max: u64,
) -> Result<(Policy, Option<String>), McpError> {
    if let Some(f) = LATER_FIELDS.iter().find(|f| params.get(**f).is_some()) {
        return Err(McpError::invalid_params(
            f,
            format!("{f} is not supported by this daemon yet"),
        ));
    }
    let mut p = current.clone();
    set_switches(&mut p, params, op_max)?;
    set_classification(&mut p, params)?;
    if let Some(acts) = string_list(params, "required_acts")? {
        let set: BTreeSet<&str> = acts.iter().map(String::as_str).collect();
        if set.len() != acts.len()
            || !set.contains("approved")
            || set.iter().any(|a| !ACTS.contains(a))
        {
            return Err(McpError::invalid_params(
                "required_acts",
                "required_acts must include \"approved\", may add \"reviewed\", and names each once"
                    .into(),
            ));
        }
        p.required_acts = acts;
    }
    if let Some(l) = performer_list(params, "reviewers")? {
        p.reviewers = l;
    }
    if let Some(l) = performer_list(params, "approvers")? {
        p.approvers = l;
    }
    if let Some(l) = performer_list(params, "draft_readers")? {
        p.draft_readers = l;
    }
    if let Some(m) = group_labels(params)? {
        p.group_labels = m;
    }
    if let Some(r) = optional_str(params, "approval_record")? {
        if !RECORDS.contains(&r) {
            return Err(McpError::invalid_params(
                "approval_record",
                "approval_record must be \"act\" or \"signed_pdf\"".into(),
            ));
        }
        p.approval_record = r.to_string();
    }
    if let Some(prefixes) = string_list(params, "code_prefixes")? {
        if prefixes.len() > MAX_CODE_PREFIXES {
            return Err(over_limit(
                "code_prefixes",
                format!("a KB declares at most {MAX_CODE_PREFIXES} code prefixes"),
                MAX_CODE_PREFIXES,
            ));
        }
        let unique: BTreeSet<&String> = prefixes.iter().collect();
        if unique.len() != prefixes.len() || !prefixes.iter().all(|x| valid_prefix(x)) {
            return Err(McpError::invalid_params(
                "code_prefixes",
                "code_prefixes must be distinct uppercase prefixes such as \"PRO\"".into(),
            ));
        }
        p.code_prefixes = prefixes;
    }
    let reason = optional_str(params, "reason")?
        .filter(|r| !r.trim().is_empty())
        .map(str::to_string);
    if let Some(r) = &reason {
        within_bytes("reason", r, MAX_REASON_BYTES)?;
    }
    // E3: changing what counts as the record of approval needs a reason.
    if p.approval_record != current.approval_record && reason.is_none() {
        return Err(McpError::invalid_params(
            "reason",
            "reason is required when approval_record changes".into(),
        ));
    }
    Ok((p, reason))
}

/// The policy as the wire shows it (E9): every field, the ones a later PR
/// builds at the values that hold until then.
fn policy_json(p: &Policy) -> Value {
    json!({
        "review_enabled": p.review_enabled,
        "in_force_on_approval": p.in_force_on_approval,
        "required_acts": p.required_acts,
        "reviewers": p.reviewers.iter().map(Performer::to_json).collect::<Vec<_>>(),
        "approvers": p.approvers.iter().map(Performer::to_json).collect::<Vec<_>>(),
        "draft_readers": p.draft_readers.iter().map(Performer::to_json).collect::<Vec<_>>(),
        "group_labels": p.group_labels,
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
    })
}

/// The fields that differ between `a` and `b`, with `b`'s values.
fn changes(a: &Policy, b: &Policy) -> Map<String, Value> {
    let (ja, jb) = (policy_json(a), policy_json(b));
    jb.as_object()
        .expect("an object")
        .iter()
        .filter(|(k, v)| ja.get(k.as_str()) != Some(*v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `kb/review.set_policy` (D3, E3, E9), owner only. The only method served
/// with review off: it is how review is turned on. Each change is a
/// `policy_changed` event carrying the changed fields and the reason; a call
/// that changes nothing records nothing and answers `event_id: null`.
pub(super) async fn set_policy(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
) -> Result<Value, McpError> {
    // Principle 16: the switch that stops self-approval bounds agents, so no
    // agent sets it either way, whatever principal it carries. The other
    // switches keep today's rule until ADR-117 D6 (an administrative act is a
    // person's, with a fresh second factor) is built for this method.
    if params.get("forbid_self_approval").is_some() {
        super::acts::person(who)?;
    }
    let actor = PolicyActor::Person(who.clone());
    change_policy(store, kb_id, &who.principal, actor, params).await
}

/// K5: a principal that is not a person never sets the classification
/// fields, whatever its role; the owner's own agent included.
fn classification_by_person(actor: &PolicyActor, params: &Value) -> Result<(), McpError> {
    let PolicyActor::Person(who) = actor else {
        return Ok(());
    };
    match CLASSIFICATION_FIELDS
        .iter()
        .find(|f| params.get(**f).is_some())
    {
        Some(f) if who.kind != crate::oauth_self_issue::PrincipalKind::Person => {
            Err(McpError::agent_forbidden(format!(
                "{f} is set by the KB owner as a person; an agent never sets it"
            )))
        }
        _ => Ok(()),
    }
}

/// Who changes a review policy.
pub(super) enum PolicyActor {
    /// The KB's owner, signed in through the OAuth listener: E8 applies.
    Person(ValidatedPrincipal),
    /// The local operator through `mae-daemon kb review set-policy`, on a KB
    /// this daemon owns: an act at the host, with no IdP sign-in to hold a
    /// second factor, so E8 does not apply; recorded as the operator.
    Operator { os_user: String },
}

/// `mae-daemon kb review set-policy`: `set_policy` by the local operator on a
/// KB this daemon owns. The daemon's identity IS such a KB's owner, so the
/// gate runs as it and answers exactly as for the owner over the listener
/// (access, role, the E2E refusal, the stored policy), and the parameters go
/// through the same validation. A KB a person owns is refused: its owner sets
/// its policy from their session. Requests already open keep the settings
/// frozen into them (the approval record), as with the listener's method;
/// `forbid_self_approval` is read live at each act, so a change binds them.
pub(super) async fn operator_set_policy(
    store: &DocStore,
    kb_id: &str,
    params: &Value,
    os_user: &str,
) -> Result<Value, McpError> {
    let daemon = signer(store)?.fingerprint();
    let coll = crate::collab_handler::load_collection(store, kb_id)
        .await
        .map_err(McpError::from)?;
    if coll.owner() != daemon {
        return Err(McpError::role_forbidden(
            format!(
                "KB '{kb_id}' is owned by {}, not this daemon ({daemon}); its owner sets its \
                 review policy from their session",
                coll.owner()
            ),
            None,
        ));
    }
    let actor = PolicyActor::Operator {
        os_user: os_user.to_string(),
    };
    change_policy(store, kb_id, &daemon, actor, params).await
}

/// Both paths' change: the gate as `principal`, who must be the owner, the
/// listener's validation, then the write recorded as `actor`.
async fn change_policy(
    store: &DocStore,
    kb_id: &str,
    principal: &str,
    actor: PolicyActor,
    params: &Value,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(principal), false).await?;
    if g.role != SyncRole::Owner {
        return Err(McpError::role_forbidden(
            "only the KB owner may change the review policy".into(),
            None,
        ));
    }
    classification_by_person(&actor, params)?;
    // Validated against the gate's read, and again against the row under the
    // writer, so a concurrent change is never silently overwritten.
    let op = store.step_up_rule();
    let (proposed, _) = proposed_policy(&g.policy, params, op.max_age_secs)?;
    if let Some(n) = proposed
        .vocabulary_node
        .as_deref()
        .filter(|n| Some(*n) != g.policy.vocabulary_node.as_deref())
    {
        if !g.coll.has_node(n) {
            return Err(McpError::invalid_params(
                "vocabulary_node",
                "vocabulary_node must be a node of this KB".into(),
            ));
        }
    }
    let org = g.coll.owner() == signer(store)?.fingerprint();
    if org {
        groups_only(&proposed)?;
    }
    named_members_are_persons(store, &proposed)?;
    let signer = signer(store)?;
    let (kb, params) = (kb_id.to_string(), params.clone());
    let at = store.now_ms() as i64;
    let written = store
        .review_write(move |c| write_policy(c, &signer, (&kb, &params, &actor, &op), (org, at)))
        .await;
    // Visible now: who is a reader (ADR-113 Amendment 5) may have changed, so
    // every cached access decision for the KB is decided again.
    store.note_review_policy_change(kb_id);
    flatten(written)
}

/// `set_policy`'s write: the change against the stored row, E8 on it, the
/// row and its `policy_changed` event (or nothing, for no change).
pub(super) fn write_policy(
    c: &sqlite::Connection,
    signer: &mae_mcp::identity::Identity,
    (kb, params, actor, op): (&str, &Value, &PolicyActor, &crate::sign_in::StepUpRule),
    (org, at): (bool, i64),
) -> TxnResult<Value> {
    let current = store::policy(c, kb)?;
    let (next, reason) = match proposed_policy(&current, params, op.max_age_secs) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    // An organisation's KB names groups only, judged again on the row the
    // writer holds: a list another change wrote since the gate's read is
    // judged too, not inherited.
    if org {
        if let Err(e) = groups_only(&next) {
            return Ok(Err(e));
        }
    }
    // Amendment 7: the vocabulary node and key stay while a request is open.
    if let Err(e) = super::classification::pinned_while_open(c, kb, &current, &next)? {
        return Ok(Err(e));
    }
    // Amendment 7: required with no approved list would refuse every node.
    if let Err(e) = super::classification::required_needs_list(c, kb, &current, &next)? {
        return Ok(Err(e));
    }
    // E8 on the owner's administration, judged on the stored row: switching
    // the requirement off needs it, and so does switching it on (the owner
    // shows they can meet it before it binds them).
    let recorded = match actor {
        PolicyActor::Person(who) => match policy_strength(who, op, (&current, &next), at) {
            Ok(s) => super::strength::actor(who, &s),
            Err(e) => return Ok(Err(e)),
        },
        // No sign-in to judge, but E8's precondition still holds: a KB is
        // never bound to a second factor this daemon accepts none of (every
        // approval would be refused). Switching it off stays open: for a KB
        // left that way, it is the only way out.
        PolicyActor::Operator { .. }
            if next.approval_requires_mfa && super::strength::accepted(op).is_empty() =>
        {
            return Ok(Err(McpError::second_factor_unconfigured(
                "this policy requires a second factor, and this daemon accepts none \
                 ([oauth] second_factor_amr is empty)"
                    .into(),
            )))
        }
        PolicyActor::Operator { os_user } => super::operator_actor(os_user),
    };
    let mut changed = changes(&current, &next);
    if changed.is_empty() {
        return Ok(Ok(
            json!({ "event_id": null, "policy": policy_json(&next) }),
        ));
    }
    store::put_policy(c, kb, &next)?;
    changed.insert("reason".into(), json!(reason));
    let seq = store::append_event(
        c,
        signer,
        NewEvent {
            kb_id: kb,
            kind: "policy_changed",
            at: time(at),
            actor: recorded,
            payload: Value::Object(changed),
        },
    )?;
    Ok(Ok(json!({
        "event_id": store::event_id(seq),
        "policy": policy_json(&next),
    })))
}

/// E8 for a policy change from `current` to `next`, at `at_ms`: required when
/// either requires a second factor, or the operator requires it for every
/// person's act, under the shorter of their windows.
fn policy_strength(
    who: &ValidatedPrincipal,
    op: &crate::sign_in::StepUpRule,
    (current, next): (&Policy, &Policy),
    at_ms: i64,
) -> Result<Option<super::strength::Satisfied>, McpError> {
    if !current.approval_requires_mfa && !next.approval_requires_mfa && !op.every_person_act {
        return Ok(None);
    }
    let window = super::strength::window(op, current).min(super::strength::window(op, next));
    let now = u64::try_from(at_ms).unwrap_or_default() / 1000;
    super::strength::check(who, op, window, now).map(Some)
}

/// Amendment 6, by group (owner, 2026-12-07): a KB this daemon owns is an
/// organisation's, and its directory is the one source of who may act or read
/// drafts. Every list names groups; a named member on any of them is refused,
/// so the whole policy must be restated in groups before any change is made.
fn groups_only(p: &Policy) -> Result<(), McpError> {
    let lists = [
        ("reviewers", &p.reviewers),
        ("approvers", &p.approvers),
        ("draft_readers", &p.draft_readers),
    ];
    for (name, list) in lists {
        if let Some(Performer::Member(m)) = list.iter().find(|x| matches!(x, Performer::Member(_)))
        {
            return Err(McpError::group_performer_required(
                format!(
                    "this KB is an organisation's: {name} names directory groups only, \
                     as {{\"group\": id}}; replace the named member in the same change"
                ),
                name,
                m,
            ));
        }
    }
    Ok(())
}

/// ADR-117 D8: a member named as a performer must be bound as a person, or no
/// act of theirs could ever pass `agent_forbidden`. Without identity bindings
/// nobody is a person, so a named member is refused.
fn named_members_are_persons(store: &DocStore, p: &Policy) -> Result<(), McpError> {
    let members: Vec<&String> = p
        .reviewers
        .iter()
        .chain(&p.approvers)
        .chain(&p.draft_readers)
        .filter_map(|x| match x {
            Performer::Member(m) => Some(m),
            Performer::Group(_) => None,
        })
        .collect();
    if members.is_empty() {
        return Ok(());
    }
    let persons: BTreeSet<String> = match store.bindings() {
        Some(b) => b
            .list()
            .map_err(|e| {
                tracing::warn!(error = %e, "publication review: binding table unreadable");
                McpError::internal_fault("the identity bindings could not be read".into())
            })?
            .into_iter()
            .filter(|b| b.kind == crate::oauth_self_issue::PrincipalKind::Person)
            .map(|b| b.fingerprint)
            .collect(),
        None => BTreeSet::new(),
    };
    match members.into_iter().find(|m| !persons.contains(*m)) {
        Some(m) => Err(McpError::performer_not_person(
            format!("{m} is not bound as a person"),
            m,
        )),
        None => Ok(()),
    }
}

/// `PREFIX-n`, `n` a positive integer without leading zeros.
pub(super) fn parse_code(code: &str) -> Option<(&str, i64)> {
    let (prefix, n) = code.split_once('-')?;
    let ok = valid_prefix(prefix)
        && !n.is_empty()
        && n.len() <= 15
        && n.bytes().all(|b| b.is_ascii_digit())
        && !n.starts_with('0');
    ok.then(|| n.parse().ok().map(|n| (prefix, n))).flatten()
}

/// `kb/review.set_code` (D2), owner only: assign a node its document code,
/// unique per `(KB, prefix, number)` and from one of the KB's prefixes. A
/// number is never freed, so it names one document for good.
pub(super) async fn set_code(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    params: &Value,
) -> Result<Value, McpError> {
    let g = gate(store, kb_id, Some(&who.principal), true).await?;
    if g.role != SyncRole::Owner {
        return Err(McpError::role_forbidden(
            "only the KB owner may assign document codes".into(),
            None,
        ));
    }
    let satisfied = super::strength::required(store, &g.policy, who)?;
    let node_id = required_str(params, "node_id")?.to_string();
    let code = required_str(params, "doc_code")?.to_string();
    let bad_code = || {
        McpError::invalid_params(
            "doc_code",
            "doc_code must be one of this KB's prefixes, a dash and a number (PRO-1)".into(),
        )
    };
    let (prefix, number) = parse_code(&code).ok_or_else(bad_code)?;
    let prefix = prefix.to_string();
    if !g.coll.has_node(&node_id) {
        return Err(node_not_in_kb());
    }
    let signer = signer(store)?;
    let (kb, actor) = (kb_id.to_string(), super::strength::actor(who, &satisfied));
    let at = store.now_ms() as i64;
    flatten(
        store
            .review_write(move |c| {
                if !store::policy(c, &kb)?.code_prefixes.contains(&prefix) {
                    return Ok(Err(bad_code()));
                }
                if let Some(holder) = store::code_holder(c, &kb, &prefix, number)? {
                    if holder != node_id {
                        return Ok(Err(McpError::doc_code_taken(
                            format!("{code} is already assigned"),
                            &holder,
                        )));
                    }
                }
                let previous = store::node_code(c, &kb, &node_id)?;
                let seq = store::append_event(
                    c,
                    &signer,
                    NewEvent {
                        kb_id: &kb,
                        kind: "code_set",
                        at: time(at),
                        actor,
                        payload: json!({
                            "node_id": node_id,
                            "doc_code": code,
                            "previous": previous,
                        }),
                    },
                )?;
                store::assign_code(c, &kb, &prefix, number, &node_id, seq)?;
                Ok(Ok(
                    json!({ "event_id": store::event_id(seq), "doc_code": code }),
                ))
            })
            .await,
    )
}
