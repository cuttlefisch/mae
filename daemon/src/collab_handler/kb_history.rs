//! ADR-116 D7: the version-history methods. `kb/history.checkpoint` cuts a
//! named version (D2.3).

use super::method_authz::Method;
use super::published_view::Caller;
use super::*;
use crate::storage::StorageError;
use mae_sync::kb::history::{verify_chain, HistoryEntry, HistoryKey};
use mae_sync::kb::MaterializedNode;

/// The longest name a version may carry, in characters.
const MAX_NAME_CHARS: usize = 200;

/// The most versions one `kb/history.list` page returns when the request
/// names no `limit`: a history view's first screen, in one round trip.
pub(super) const LIST_DEFAULT_LIMIT: u32 = 100;

/// The most a request may ask for. A page's size grows with it (a record is
/// a few hundred bytes, more with a long name or many editors), so this keeps
/// a page far under the 10 MiB frame limit of `mae_mcp` while the SQL stays
/// one index range scan of at most this many rows.
pub(super) const LIST_MAX_LIMIT: u32 = 500;

/// A version as the history methods report it. Every record carries `kind`,
/// one of [`VersionKind::as_str`]'s values: `edit` (cut at a handoff between
/// editors), `named` (a checkpoint someone asked for: `kb/history.checkpoint`,
/// with `name` set), `rollback` (`restored_from` set), `import`, `seed`,
/// `rebirth`, `delete`, or `pruned` (an audit entry of a pruning pass, which
/// holds no content). A reader that meets a kind it does not know shows it as
/// a version of that kind, never as an edit.
pub(super) fn entry_json(e: &HistoryEntry) -> serde_json::Value {
    record_json(e, e.is_pruned())
}

/// [`entry_json`] for a record whose content was not read: `pruned` says
/// whether the stored version holds any.
fn record_json(e: &HistoryEntry, pruned: bool) -> serde_json::Value {
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(e.created_at.max(0) as u64);
    serde_json::json!({
        "kb_id": e.kb_id,
        "node_id": e.node_id,
        "seq": e.seq,
        "kind": e.kind.as_str(),
        "created_at": humantime::format_rfc3339_seconds(at).to_string(),
        "editors": e.editors.iter()
            .map(|ed| serde_json::json!({"kind": ed.kind.as_str(), "principal": ed.principal}))
            .collect::<Vec<_>>(),
        "wal_from": e.wal_from,
        "wal_to": e.wal_to,
        "summary": e.summary,
        "name": e.name,
        "restored_from": e.restored_from,
        "pruned": pruned,
        "content_hash": hex::encode(e.content_hash),
        "entry_hash": hex::encode(e.entry_hash),
    })
}

fn checkpoint_params(params: &serde_json::Value) -> Result<(String, String, String), McpError> {
    let text = |key: &str| {
        params[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| McpError::invalid_params(key, format!("{key} is required")))
    };
    let (kb_id, node_id, name) = (text("kb_id")?, text("node_id")?, text("name")?);
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(McpError::invalid_params(
            "name",
            "a version name is visible text, with no control characters".into(),
        ));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(McpError::invalid_params(
            "name",
            format!("a version name is at most {MAX_NAME_CHARS} characters"),
        ));
    }
    Ok((kb_id, node_id, name))
}

/// `kb/history.checkpoint {kb_id, node_id, name, if_changed?}`: cut a named
/// version of the node as it stands. Needs `Edit` on the KB; refused for an
/// E2E KB, whose content the daemon cannot read. The requester is recorded in
/// the version's summary: naming is an act, not an edit, so it does not make
/// them one of the version's editors.
///
/// A named version is written even when nothing changed, unless
/// `if_changed: true`: then, when the content equals the latest version's,
/// nothing is written and the answer is the latest version as it stands
/// (whatever its kind or name), with `cut: false`. A written version answers
/// `cut: true`.
async fn checkpoint(
    doc_store: &DocStore,
    auth_principal: Option<&str>,
    transport: Transport,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let (kb_id, node_id, name) = checkpoint_params(params)?;
    let if_changed = match params.get("if_changed") {
        None | Some(serde_json::Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| {
            McpError::invalid_params("if_changed", "if_changed is true or false".into())
        })?,
    };
    gate(
        doc_store,
        &kb_id,
        Caller::keyed(auth_principal),
        transport,
        KbOp::Edit,
    )
    .await?;
    // A version of a private note is cut by its latest writer only
    // (`private_view`); anyone else is answered as for a node out of scope.
    let as_who = crate::doc_editors::Attribution::Principal(auth_principal.unwrap_or(""));
    let writer = crate::doc_editors::Writer::signed(as_who, None);
    if crate::private_view::write_refused(doc_store, &kb_id, &node_id, &writer).await {
        return Err(super::node_scope_denial(&kb_id, &node_id).into());
    }
    let summary = Some(format!(
        "named by {}",
        auth_principal.unwrap_or("unauthenticated")
    ));
    let answer = |e: &HistoryEntry, pruned: bool, cut: bool| {
        let mut v = record_json(e, pruned);
        v["cut"] = serde_json::json!(cut);
        v
    };
    match doc_store
        .history_name(&kb_id, &node_id, name, summary, if_changed)
        .await
    {
        Ok(Some(entry)) => Ok(answer(&entry, entry.is_pruned(), true)),
        Ok(None) if if_changed => {
            // `None` also means no history key: never answer "unchanged" then.
            if kb_key(doc_store, &kb_id).await?.is_none() {
                return Err(McpError::e2e_unsupported(format!(
                    "KB '{kb_id}' keeps no version history on the daemon"
                )));
            }
            let latest = doc_store
                .history_page(&kb_id, &node_id, None, 1)
                .await
                .map_err(|e| McpError::internal_fault(format!("checkpoint: {e}")))?;
            match latest.first() {
                Some(l) => Ok(answer(&l.entry, l.pruned, false)),
                None => Err(McpError::internal_fault(
                    "a named version was not written".into(),
                )),
            }
        }
        Ok(None) => Err(McpError::internal_fault(
            "a named version was not written".into(),
        )),
        Err(StorageError::DurableDocMissing(_)) => Err(McpError::doc_not_found(format!(
            "KB '{kb_id}' has no node '{node_id}'"
        ))),
        Err(e) => Err(McpError::internal_fault(format!("checkpoint: {e}"))),
    }
}

/// The history methods, routed from one dispatch arm (ADR-116 D7).
pub(super) async fn dispatch(
    method: Method,
    (doc_store, broadcaster): (&DocStore, &SharedBroadcaster),
    who: (u64, Caller<'_>, Transport),
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let (session_id, keyed, transport) = who;
    let auth_principal = keyed.principal;
    let result = match method {
        Method::KbHistoryRollback => {
            let who = (session_id, auth_principal, transport);
            rollback(doc_store, broadcaster, who, params).await
        }
        Method::KbHistoryCheckpoint => {
            checkpoint(doc_store, auth_principal, transport, params).await
        }
        Method::KbHistoryList => list(doc_store, keyed, transport, params).await,
        Method::KbHistoryGet => get(doc_store, keyed, transport, params).await,
        Method::KbHistoryDiff => diff(doc_store, keyed, transport, params).await,
        Method::KbHistoryVerify => verify(doc_store, keyed, transport, params).await,
        other => Err(McpError::method_not_found(format!(
            "{other:?} is not a history method"
        ))),
    };
    match result {
        Ok(v) => JsonRpcResponse::success(id, v),
        Err(e) => JsonRpcResponse::error(id, e),
    }
}

/// The history reads [`https_read`] serves on the HTTPS listener.
pub const HTTPS_READS: &[&str] = &[
    "kb/history.list",
    "kb/history.get",
    "kb/history.diff",
    "kb/history.verify",
];

/// The history READS on the HTTPS listener (ADR-116 D7, beside
/// `kb/review.*`): [`HTTPS_READS`], for the bearer
/// principal, gated as on `/ws` (`Read`, at the hub). `None` for any other
/// method, so the caller falls through: the writes (`checkpoint`, and
/// `rollback`, which carries a member-signed request) stay on the session.
pub async fn https_read(
    method: &str,
    params: &serde_json::Value,
    doc_store: &DocStore,
    caller: Caller<'_>,
) -> Option<Result<serde_json::Value, McpError>> {
    let (who, hub) = (caller, Transport::Hub);
    Some(match method {
        "kb/history.list" => list(doc_store, who, hub, params).await,
        "kb/history.get" => get(doc_store, who, hub, params).await,
        "kb/history.diff" => diff(doc_store, who, hub, params).await,
        "kb/history.verify" => verify(doc_store, who, hub, params).await,
        _ => return None,
    })
}

/// What every history method needs: `op` on the KB, and a KB whose content
/// the daemon can read. An E2E KB's history is client-side (D7). Returns the
/// KB's body format, which decides where a version's aliases come from.
async fn gate(
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    transport: Transport,
    op: KbOp,
) -> Result<Option<String>, McpError> {
    let coll = load_collection(doc_store, kb_id).await.ok();
    let decision = kb_access_with_coll(
        doc_store,
        kb_id,
        caller.principal,
        op,
        transport,
        coll.as_ref(),
    )
    .await;
    require_allow(decision, || {
        format!("cannot use the history of KB '{kb_id}'")
    })
    .map_err(Into::<McpError>::into)?;
    // ADR-113 Amendment 5: history is every version, drafts included, so a
    // reader of a review-enabled KB is refused it, the same for every node.
    // Here, the gate both surfaces share, so `/ws` and HTTPS answer alike.
    if super::published_view::is_reader(doc_store, kb_id, caller, transport).await {
        return Err(super::published_view::refusal(kb_id));
    }
    if let Some(c) = &coll {
        if kb_is_e2e(doc_store, kb_id, c).await {
            return Err(McpError::e2e_unsupported(format!(
                "KB '{kb_id}' is end-to-end encrypted: its history is not on the daemon"
            )));
        }
    }
    Ok(coll.and_then(|c| c.body_format()))
}

fn text(params: &serde_json::Value, key: &str) -> Result<String, McpError> {
    params[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| McpError::invalid_params(key, format!("{key} is required")))
}

fn seq(params: &serde_json::Value, key: &str) -> Result<u64, McpError> {
    params[key]
        .as_u64()
        .filter(|s| *s > 0)
        .ok_or_else(|| McpError::invalid_params(key, format!("{key} is a version seq (1 or more)")))
}

async fn load(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
) -> Result<Vec<HistoryEntry>, McpError> {
    let h = doc_store
        .history_list(kb_id, node_id)
        .await
        .map_err(|e| McpError::internal_fault(format!("history of '{node_id}' unreadable: {e}")))?;
    // A private note's history answers as a node's that never had one.
    if crate::private_view::history_withheld(doc_store, kb_id, node_id, &h).await {
        return Ok(Vec::new());
    }
    Ok(h)
}

fn version_at<'a>(
    h: &'a [HistoryEntry],
    seq: u64,
    key: &str,
) -> Result<&'a HistoryEntry, McpError> {
    h.iter()
        .find(|e| e.seq == seq)
        .ok_or_else(|| McpError::doc_not_found(format!("there is no version {seq} ({key})")))
}

/// The KB's history key: content is checked only with it.
async fn kb_key(doc_store: &DocStore, kb_id: &str) -> Result<Option<HistoryKey>, McpError> {
    doc_store
        .history_key(kb_id)
        .await
        .map_err(|e| McpError::internal_fault(format!("history key unreadable: {e}")))
}

/// The chain check of a node's whole history, as the methods report it.
fn chain_status(
    kb_id: &str,
    node_id: &str,
    h: &[HistoryEntry],
    key: Option<&HistoryKey>,
) -> serde_json::Value {
    match verify_chain(kb_id, node_id, h, None, key) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "seq": e.seq, "broken": e.broken.as_str() }),
    }
}

/// `kb/history.list {kb_id, node_id, limit?, before_seq?}`: a page of the
/// node's version records, without content, **newest first**. `limit` is
/// 1..=[`LIST_MAX_LIMIT`] (default [`LIST_DEFAULT_LIMIT`]); `before_seq`
/// returns only versions with `seq < before_seq`. `next` is the `before_seq`
/// of the following page, or `null` when this page reaches the oldest
/// version. Seqs never change once written and new versions only ever take a
/// higher one, so paging with `next` returns every version that existed at
/// the first call exactly once, however many are cut meanwhile.
async fn list(
    doc_store: &DocStore,
    caller: Caller<'_>,
    transport: Transport,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let (kb_id, node_id) = (text(params, "kb_id")?, text(params, "node_id")?);
    let (limit, before) = page_params(params)?;
    gate(doc_store, &kb_id, caller, transport, KbOp::Read).await?;
    let mut page = if load(doc_store, &kb_id, &node_id).await?.is_empty() {
        Vec::new()
    } else {
        doc_store
            .history_page(&kb_id, &node_id, before, limit + 1)
            .await
            .map_err(|e| {
                McpError::internal_fault(format!("history of '{node_id}' unreadable: {e}"))
            })?
    };
    let more = page.len() > limit as usize;
    page.truncate(limit as usize);
    let next = page.last().filter(|_| more).map(|l| l.entry.seq);
    Ok(serde_json::json!({
        "kb_id": kb_id,
        "node_id": node_id,
        "versions": page.iter().map(|l| record_json(&l.entry, l.pruned)).collect::<Vec<_>>(),
        "next": next,
    }))
}

/// `list`'s `limit` and `before_seq`, each optional, and refused when out of
/// range rather than adjusted: a client that asked for 1000 must not take 500
/// for the whole history.
fn page_params(params: &serde_json::Value) -> Result<(u32, Option<u64>), McpError> {
    let limit = match &params["limit"] {
        serde_json::Value::Null => LIST_DEFAULT_LIMIT,
        v => v
            .as_u64()
            .filter(|n| (1..=u64::from(LIST_MAX_LIMIT)).contains(n))
            .ok_or_else(|| {
                McpError::invalid_params("limit", format!("limit is 1 to {LIST_MAX_LIMIT}"))
            })? as u32,
    };
    let before = match &params["before_seq"] {
        serde_json::Value::Null => None,
        _ => Some(seq(params, "before_seq")?),
    };
    Ok((limit, before))
}

/// A version's content as a reader shows it, if it holds one that matches its
/// hash. `None` when pruned or when it does not verify.
fn content_json(
    e: &HistoryEntry,
    key: &HistoryKey,
    body_format: Option<&str>,
    kb_id: &str,
) -> Option<serde_json::Value> {
    let node = e
        .node()?
        .ok()
        .filter(|n| key.content_hash(n) == e.content_hash)?;
    let mut m = crate::kb_query::content_fields(&node, body_format, kb_id);
    m.insert("body".into(), serde_json::json!(node.body));
    m.insert("links".into(), serde_json::json!(node.links));
    m.insert(
        "version".into(),
        serde_json::json!(hex::encode(&node.digest()[..16])),
    );
    Some(serde_json::Value::Object(m))
}

/// `kb/history.get {kb_id, node_id, seq}`: one version's record and content,
/// with the verification of the node's chain.
async fn get(
    doc_store: &DocStore,
    caller: Caller<'_>,
    transport: Transport,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let (kb_id, node_id, want) = (
        text(params, "kb_id")?,
        text(params, "node_id")?,
        seq(params, "seq")?,
    );
    let body_format = gate(doc_store, &kb_id, caller, transport, KbOp::Read).await?;
    let h = load(doc_store, &kb_id, &node_id).await?;
    let e = version_at(&h, want, "seq")?;
    let mut out = entry_json(e);
    let key = kb_key(doc_store, &kb_id).await?;
    out["content"] = key
        .as_ref()
        .and_then(|k| content_json(e, k, body_format.as_deref(), &kb_id))
        .unwrap_or(serde_json::Value::Null);
    out["verification"] = chain_status(&kb_id, &node_id, &h, key.as_ref());
    Ok(out)
}

/// `kb/history.diff {kb_id, node_id, from, to}`: the fields that differ
/// between two versions, each of which must hold content that verifies.
async fn diff(
    doc_store: &DocStore,
    caller: Caller<'_>,
    transport: Transport,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let (kb_id, node_id) = (text(params, "kb_id")?, text(params, "node_id")?);
    let (from, to) = (seq(params, "from")?, seq(params, "to")?);
    gate(doc_store, &kb_id, caller, transport, KbOp::Read).await?;
    let h = load(doc_store, &kb_id, &node_id).await?;
    let hkey = kb_key(doc_store, &kb_id)
        .await?
        .ok_or_else(|| McpError::internal_fault(format!("KB '{kb_id}' has no history key")))?;
    let node = |s: u64, key: &str| -> Result<MaterializedNode, McpError> {
        let e = version_at(&h, s, key)?;
        let refuse = |why: &str| McpError::invalid_params(key, format!("version {s} {why}"));
        let n = e.node().ok_or_else(|| refuse("is pruned"))?;
        n.ok()
            .filter(|n| hkey.content_hash(n) == e.content_hash)
            .ok_or_else(|| refuse("does not verify"))
    };
    let (a, b) = (node(from, "from")?, node(to, "to")?);
    let changes: Vec<serde_json::Value> = mae_sync::kb::history::diff(&a, &b)
        .into_iter()
        .map(|c| serde_json::json!({ "field": c.field, "change": c.change }))
        .collect();
    Ok(
        serde_json::json!({ "kb_id": kb_id, "node_id": node_id, "from": from, "to": to, "changes": changes }),
    )
}

/// `kb/history.verify {kb_id, node_id?}`: verify one node's chain, or the
/// whole KB (`crate::history_verify`, shared with the operator's command),
/// which also checks the chains against the latest signed head. A head kept
/// outside the daemon is still the only defence against a rewrite by whoever
/// holds the daemon's key (`mae-daemon kb history verify --against`).
async fn verify(
    doc_store: &DocStore,
    caller: Caller<'_>,
    transport: Transport,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let kb_id = text(params, "kb_id")?;
    gate(doc_store, &kb_id, caller, transport, KbOp::Read).await?;
    let unreadable = |e: StorageError| McpError::internal_fault(format!("history unreadable: {e}"));
    let Some(node) = params["node_id"].as_str() else {
        let r = crate::history_verify::verify_kb(doc_store, &kb_id, None)
            .await
            .map_err(unreadable)?;
        // A private note's broken chain is not named; the counts still
        // include it (the design doc's list of what remains).
        // Each failing node is judged as its history reads are (listed and
        // private now, or private in a version, a deleted note included), and
        // `load` already fails closed on a history it cannot read.
        let mut failures: Vec<serde_json::Value> = Vec::new();
        for (n, e) in &r.failures {
            if load(doc_store, &kb_id, n)
                .await
                .map_or(true, |h| h.is_empty())
            {
                continue;
            }
            failures.push(
                serde_json::json!({ "node_id": n, "seq": e.seq, "broken": e.broken.as_str() }),
            );
        }
        return Ok(serde_json::json!({
            "kb_id": kb_id, "ok": r.ok(), "nodes": r.nodes, "versions": r.versions,
            "failures": failures, "head": hex::encode(r.head),
            "head_checked": !matches!(r.signed, crate::history_verify::HeadCheck::Unchecked(_)),
            "signed_head": r.signed.json(),
        }));
    };
    let key = kb_key(doc_store, &kb_id).await?;
    let h = load(doc_store, &kb_id, node).await?;
    let failures: Vec<serde_json::Value> = verify_chain(&kb_id, node, &h, None, key.as_ref())
        .err()
        .map(|e| serde_json::json!({ "node_id": node, "seq": e.seq, "broken": e.broken.as_str() }))
        .into_iter()
        .collect();
    Ok(serde_json::json!({
        "kb_id": kb_id, "ok": failures.is_empty(), "nodes": 1, "versions": h.len(),
        "failures": failures, "head": null, "head_checked": false, "signed_head": null,
    }))
}

/// The window (seconds, either way of the daemon clock) a signed rollback
/// request is accepted in (ADR-116 Amendment 2 R2): long enough for a clock
/// a few minutes off, short enough that a captured request goes stale. A
/// replay inside it fails `base_seq` anyway, since the restore cuts a newer
/// version.
pub(crate) const ROLLBACK_WINDOW_SECS: u64 = 300;

/// ADR-116 D6 + Amendment 2: restore a node to an earlier version at a
/// member-signed request. Every check comes before anything is written.
async fn rollback(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    (session_id, auth_principal, transport): (u64, Option<&str>, Transport),
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let (kb_id, node_id) = (text(params, "kb_id")?, text(params, "node_id")?);
    let who = (auth_principal, transport);
    let request = verified_request(doc_store, (&kb_id, &node_id), who, params).await?;
    let target = restore_target(doc_store, &kb_id, &node_id, &request).await?;
    let author = request.op.author.clone();
    let (listed, update, wal_seq) = doc_store
        .history_rollback(&kb_id, &node_id, &target, request)
        .await
        .map_err(|e| match e {
            // A restore from the same base landed first (checked in the write).
            StorageError::HistoryMoved { latest, .. } => {
                McpError::stale_version(e.to_string(), &node_id, &latest.to_string())
            }
            // ADR-125 D3: the node is in the bin; Amendment 2: or purged
            e @ (StorageError::InBin { .. } | StorageError::Purged { .. }) => {
                super::storage_error(e)
            }
            // Made private since its target was judged: as an absent node.
            e @ StorageError::PrivateNote { .. } => super::storage_error(e),
            e => McpError::internal_fault(format!("rollback: {e}")),
        })?;

    // A private note's history reads as empty, so `restore_target` refuses
    // it before the write; this covers a note made private since.
    let node_doc = mae_sync::kb_node_doc_name(&kb_id, &node_id);
    if !crate::private_view::withdraw_if_withheld(doc_store, broadcaster, &node_doc).await {
        broadcaster
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .broadcast(&EditorEvent::SyncUpdate {
                buffer_name: node_doc,
                update_base64: update_to_base64(&update),
                wal_seq,
                content_header: None,
            });
    }
    // Broadcast first: the restore is committed whatever the read back says.
    let Some(listed) = listed else {
        return Err(McpError::internal_fault(
            "the restore was applied, but its version could not be read back".into(),
        ));
    };
    let entry = &listed.entry;
    info!(session = session_id, kb_id = %kb_id, node_id = %node_id, seq = entry.seq,
        restored_from = ?entry.restored_from, requested_by = %author, "kb/history.rollback");
    let mut out = record_json(entry, listed.pruned);
    out["requested_by"] = serde_json::json!(author);
    out["request_verified"] = serde_json::json!(true);
    Ok(out)
}

/// The request behind a rollback, verified: `Edit` on the KB, the signed
/// request (signature, author, membership, role, epoch) and its time window.
async fn verified_request(
    doc_store: &DocStore,
    (kb_id, node_id): (&str, &str),
    (auth_principal, transport): (Option<&str>, Transport),
    params: &serde_json::Value,
) -> Result<mae_sync::kb::history::RestoreRequest, McpError> {
    gate(
        doc_store,
        kb_id,
        Caller::keyed(auth_principal),
        transport,
        KbOp::Edit,
    )
    .await?;
    let coll = load_collection(doc_store, kb_id)
        .await
        .map_err(McpError::from)?;
    let sender = super::content_verify::OpSender::session(auth_principal, transport);
    let request = super::content_verify::verify_rollback_op(
        doc_store,
        (kb_id, node_id),
        params,
        sender,
        &coll,
    )
    .await
    .map_err(McpError::from)?;
    let now = now_unix();
    if now.abs_diff(request.op.issued_at) > ROLLBACK_WINDOW_SECS {
        return Err(McpError::invalid_transition(
            format!(
                "the rollback request was issued at {}, more than {ROLLBACK_WINDOW_SECS} s from the daemon's clock ({now})",
                request.op.issued_at
            ),
            "requested",
            "rollback",
            Some("request_expired"),
        ));
    }
    Ok(request)
}

/// The version a verified request restores, refused unless the version's
/// chain verifies and it holds content.
async fn restore_target(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    request: &mae_sync::kb::history::RestoreRequest,
) -> Result<mae_sync::kb::MaterializedNode, McpError> {
    // `base_seq` is checked in the restore's own transaction, where it holds
    // (`StorageError::HistoryMoved`), not here, where it could change after.
    let h = load(doc_store, kb_id, node_id).await?;
    let at = h
        .iter()
        .position(|e| e.seq == request.op.seq)
        .ok_or_else(|| {
            McpError::doc_not_found(format!("there is no version {}", request.op.seq))
        })?;
    let key = kb_key(doc_store, kb_id)
        .await?
        .ok_or_else(|| McpError::e2e_unsupported(format!("KB '{kb_id}' has no history key")))?;
    let refuse = |reason: &str, why: String| {
        McpError::invalid_transition(why, "requested", "rollback", Some(reason))
    };
    if verify_chain(kb_id, node_id, &h[..=at], None, Some(&key)).is_err() {
        return Err(refuse(
            "target_unverified",
            format!(
                "version {} does not verify: it is not restored",
                request.op.seq
            ),
        ));
    }
    match h[at].node() {
        Some(Ok(n)) => Ok(n),
        Some(Err(_)) => Err(refuse(
            "target_unverified",
            "the version's content is unreadable".into(),
        )),
        None => Err(refuse(
            "target_pruned",
            format!("version {} was pruned: its content is gone", request.op.seq),
        )),
    }
}
