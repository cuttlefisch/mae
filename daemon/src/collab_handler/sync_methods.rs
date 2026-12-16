//! `sync/*` doc-request handlers, split out of `collab_handler/mod.rs`'s
//! `handle_doc_request_inner` match (pure code motion — see that module's
//! doc comment). Each function is one former match arm, taking only the
//! subset of the shared fixed parameter list (doc_store, broadcaster,
//! start_time, session_id, auth_label/auth_principal/auth_pubkey,
//! session_docs, transport, id, params) it actually reads.

use super::*;

pub(super) async fn handle_sync_state_vector(
    doc_store: &DocStore,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let doc_name = params["doc"].as_str().unwrap_or("default").to_string();
    if let Err(msg) = deny_kb_doc_read(doc_store, &doc_name, auth_principal, transport).await {
        warn!(session = session_id, doc = %doc_name, reason = %msg, "sync/state_vector denied");
        return JsonRpcResponse::error(id, msg.into());
    }
    match doc_store.state_vector(&doc_name).await {
        Ok(sv) => {
            let sv_b64 = update_to_base64(&sv);
            JsonRpcResponse::success(id, serde_json::json!({ "doc": doc_name, "sv": sv_b64 }))
        }
        Err(e) => JsonRpcResponse::error(id, storage_error(e)),
    }
}

/// `sync/update`'s `update` param: present, valid base64, and within the
/// per-update size gate.
fn update_param(params: &serde_json::Value, max_update: usize) -> Result<Vec<u8>, McpError> {
    let update_b64 = params["update"]
        .as_str()
        .ok_or_else(|| McpError::invalid_params("update", "missing 'update' field".to_string()))?;
    let update_bytes = base64_to_update(update_b64)
        .map_err(|e| McpError::invalid_params("update", format!("invalid base64: {e}")))?;
    if update_bytes.len() > max_update {
        return Err(McpError::update_too_large(
            format!(
                "update too large: {} bytes (max {})",
                update_bytes.len(),
                max_update
            ),
            update_bytes.len(),
            max_update,
        ));
    }
    Ok(update_bytes)
}

/// Mediate a `sync/update` write to a KB node document, in this order:
///
/// 1. the request names its KB (`kb_id`) — #169 M1: without it the write
///    skipped membership, signature AND fence;
/// 2. the CALLER may edit that KB (`kb_access`);
/// 3. the content op verifies (ADR-036 §D3 + Amendment 1,
///    `verify_relayed_content_op`): unsigned refused when the policy requires
///    signatures (always on P2p), else counted; signature; on a session, the
///    author is the caller (`not_author`); the author an Editor+ member at the
///    op's epoch — a peer daemon relaying a member's edit is untrusted;
/// 4. the ADR-023 epoch fence, on the verified author;
/// 5. the node document's field types (`invalid_field`).
///
/// Returns the verified header, carried onward with the broadcast. A session
/// with a key that owns a KB shared before Amendment 1 anchors it first (F1).
async fn authorize_node_write(
    doc_store: &DocStore,
    (session_id, auth_principal, auth_pubkey, transport): NodeWriter<'_>,
    (doc_name, node_id): (&str, &str),
    update_bytes: &[u8],
    params: &serde_json::Value,
) -> Result<Option<serde_json::Value>, McpError> {
    let Some(kb_id) = params.get("kb_id").and_then(|v| v.as_str()) else {
        warn!(session = session_id, doc = %doc_name, "sync/update: kb node write WITHOUT kb_id — REJECTED (would bypass membership + epoch fence, #169 M1)");
        return Err(McpError::invalid_params(
            "kb_id",
            "kb node writes via sync/update must carry kb_id".to_string(),
        ));
    };
    // ADR-036 Amendment 1 F1: an owner's key anchors a KB shared before it.
    adopt_owner_anchor(doc_store, kb_id, None, auth_pubkey).await;
    // Membership FIRST, and unconditionally — before anything that reads the
    // op's header. Two reasons, each with a regression test:
    //
    // - Everything after this is conditional on a signature being present, and
    //   the hub accepts unsigned ops by design, so without this gate a
    //   non-member wrote any KB node by omitting the header (the write reached
    //   the WAL and was replayed on every restart).
    //   `collab_handler_unauthorized_surface_tests::
    //   unsigned_sync_update_from_a_non_member_cannot_write_a_kb_node`.
    // - The author checks below refuse with the AUTHOR's status (`not_member`,
    //   `role_forbidden`, `epoch_fenced` with its epochs). Run before this
    //   gate, they let a non-member holding someone's captured signed op learn
    //   that author's standing in a KB it cannot see.
    //   `collab_handler_error_kind_no_oracle_tests::
    //   a_non_member_replaying_a_captured_op_learns_nothing_about_its_author`.
    //
    // @ai-caution: [dispatch-authz] Do NOT fold this gate into, or move it
    // after, the signature checks. Signature verification answers "who wrote
    // this"; `kb_access` answers "may the caller write here at all", and only
    // the second may be answered to a stranger.
    let decision = kb_access(doc_store, kb_id, auth_principal, KbOp::Edit, transport).await;
    if let Err(m) = require_allow(decision, || format!("cannot write to KB '{kb_id}'")) {
        warn!(session = session_id, doc = %doc_name, kb_id = %kb_id, reason = %m,
              "sync/update: kb node write DENIED (not a member / insufficient role)");
        return Err(m.into());
    }
    let header = verify_relayed_content_op(
        doc_store,
        kb_id,
        doc_name,
        update_bytes,
        params.get("content_header"),
        OpSender::session(auth_principal, transport),
    )
    .await
    .map_err(|e| {
        warn!(session = session_id, doc = %doc_name, reason = %e, "sync/update: SIGNED CONTENT OP REJECTED (ADR-036)");
        McpError::from(e)
    })?;
    // Fence on the VERIFIED header author (a relayed op's true author — never
    // the connection principal), mirroring the dialer's #157 N1 path.
    if let Some(author) = header
        .as_ref()
        .and_then(|h| h.get("author").and_then(|a| a.as_str()))
    {
        if let Err(reason) =
            enforce_epoch_fence(doc_store, kb_id, node_id, doc_name, update_bytes, author).await
        {
            warn!(session = session_id, doc = %doc_name, %reason, "sync/update: kb node REJECTED (epoch fence — #169 M1)");
            return Err(reason.into());
        }
    }
    // 5. Field types, last: only an authorized writer learns its update was
    // mistyped (a stranger got its refusal above).
    refuse_mistyped_node_update(doc_store, (kb_id, doc_name), None, update_bytes, false).await?;
    Ok(header)
}

/// Who is writing a node over `sync/update`: session, principal, the session's
/// key (absent for a bearer or `none` session), transport.
type NodeWriter<'a> = (u64, Option<&'a str>, Option<&'a [u8; 32]>, Transport);

/// A session's first write to `doc_name`: track the client and subscribe it to
/// the document's events. Later writes do nothing here.
async fn track_first_write(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    session_docs: &mut HashSet<String>,
    doc_name: &str,
) {
    if session_docs.insert(doc_name.to_string()) {
        let _ = doc_store.track_client_connect(doc_name).await;
        broadcaster
            .lock()
            .unwrap()
            .subscribe_doc(session_id, doc_name);
        debug!(session = session_id, doc = %doc_name, "sync/update: first interaction, tracking connect");
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_sync_update(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    (auth_principal, auth_pubkey): (Option<&str>, Option<&[u8; 32]>),
    session_docs: &mut HashSet<String>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    info!(session = session_id, "sync/update: processing");
    let doc_name = match params["doc"].as_str() {
        Some(d) => d.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("doc", "missing 'doc' field".to_string()),
            );
        }
    };
    // ADR-018 membership-smuggling defense: a raw write to a collection doc
    // (`kbc:`) is owner-only.
    if let Err(e) = deny_collection_smuggling(doc_store, &doc_name, auth_principal, transport).await
    {
        warn!(session = session_id, doc = %doc_name, reason = %e, "sync/update denied (collection smuggling)");
        return JsonRpcResponse::error(id, e.into());
    }
    let update_bytes = match update_param(params, doc_store.max_update_size()) {
        Ok(b) => b,
        Err(e) => return JsonRpcResponse::error(id, e),
    };
    let client_id = params["client_id"].as_u64();
    let by = Attribution::session(auth_principal, transport);

    // A `kb:{node}` write is mediated before it is applied; any other document
    // is not KB content (`verify_relayed_content_op` would pass it through).
    // @ai-caution: [kb-scoping] (ADR-105 D1) Address TYPE, not string prefix. A node
    // doc that stops matching here skips signature verification, `kb_access` AND the
    // epoch fence.
    let sync_content_header = match mae_sync::DocAddress::parse(&doc_name) {
        Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) => {
            let who = (session_id, auth_principal, auth_pubkey, transport);
            let node = (doc_name.as_str(), node_id.as_str());
            let header =
                match authorize_node_write(doc_store, who, node, &update_bytes, params).await {
                    Ok(header) => header,
                    Err(e) => return JsonRpcResponse::error(id, e),
                };
            // A private note is written by its latest writer only, as on
            // `kb/node_update`, checked once the caller is authorized (so the
            // refusal tells an outsider nothing): anyone else's write would
            // subscribe them to it, and one removing the mark would make it
            // readable to them (`crate::private_view::write_refused`).
            let signer = crate::doc_editors::verified_signer(header.as_ref());
            let writer = Writer::signed(by, signer);
            if crate::private_view::write_refused(doc_store, &kb_id, &node_id, &writer).await {
                warn!(session = session_id, kb_id = %kb_id, node_id = %node_id,
                      "sync/update refused: a private note");
                return JsonRpcResponse::error(
                    id,
                    super::node_scope_denial(&kb_id, &node_id).into(),
                );
            }
            header
        }
        _ => None,
    };
    // Track and subscribe only once the write is authorized: a refused caller
    // must not join the document's live feed.
    track_first_write(doc_store, broadcaster, session_id, session_docs, &doc_name).await;

    // ADR-113 D3: a verified signer is the content's author; record it beside
    // the session (a relay, on the P2P transport) that delivered it.
    let signer = crate::doc_editors::verified_signer(sync_content_header.as_ref());
    let by = Writer::signed(by, signer);
    let applied = doc_store
        .apply_update(&doc_name, &update_bytes, client_id, by)
        .await;
    match applied {
        Ok(result) => {
            // A KB document this update left withheld (a note made private)
            // is sent to no one, and nobody stays subscribed to it.
            if crate::private_view::withdraw_if_withheld(doc_store, broadcaster, &doc_name).await {
                info!(session = session_id, doc = %doc_name, wal_seq = result.wal_seq, "sync/update: applied; withheld, so not broadcast");
                return JsonRpcResponse::success(
                    id,
                    serde_json::json!({ "doc": doc_name, "wal_seq": result.wal_seq }),
                );
            }
            // Broadcast to other subscribers (skip sender to avoid echo).
            {
                let mut bc = broadcaster.lock().unwrap_or_else(|e| e.into_inner());
                bc.broadcast_except(
                    &EditorEvent::SyncUpdate {
                        buffer_name: doc_name.clone(),
                        update_base64: update_to_base64(&result.update),
                        wal_seq: result.wal_seq,
                        content_header: sync_content_header,
                    },
                    session_id,
                );
            }
            info!(session = session_id, doc = %doc_name, wal_seq = result.wal_seq, update_len = result.update.len(), "sync/update: applied and broadcast");
            JsonRpcResponse::success(
                id,
                serde_json::json!({
                    "doc": doc_name,
                    "wal_seq": result.wal_seq,
                }),
            )
        }
        Err(e) => {
            // Refused under the document's lock after this session was
            // subscribed above (a write that raced the note being made
            // private): nobody follows a private note.
            if matches!(e, crate::storage::StorageError::PrivateNote { .. }) {
                let _ =
                    crate::private_view::withdraw_if_withheld(doc_store, broadcaster, &doc_name)
                        .await;
            }
            JsonRpcResponse::error(id, storage_error(e))
        }
    }
}

/// `sync/awareness` and `sync/share`, routed here so the dispatcher (whose
/// length is ratcheted) holds one arm for both.
pub(super) async fn relay(
    method: super::method_authz::Method,
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    (session_id, auth_label, auth_principal, transport): (
        u64,
        Option<&str>,
        Option<&str>,
        Transport,
    ),
    session_docs: &mut HashSet<String>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if method == super::method_authz::Method::SyncShare {
        let who = (session_id, auth_principal, transport);
        return handle_sync_share(doc_store, broadcaster, who, session_docs, id, params).await;
    }
    handle_sync_awareness(
        doc_store,
        broadcaster,
        session_id,
        auth_label,
        auth_principal,
        transport,
        session_docs,
        id,
        params,
    )
    .await
}

/// Most client ids one presence update may carry (a session is one client
/// per open editor; this bounds a decode, not a real client).
const MAX_AWARENESS_CLIENTS: usize = 16;
/// The presence rate floor per session and document: 20 Hz, the rate the
/// awareness module already asks clients to keep to.
const AWARENESS_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// B5: presence in the y-protocols awareness encoding. Decoded and bounded;
/// every client id in it must be this session's (the first session to send
/// an id on a document claims it); relayed as sent, with the session's
/// principal stamped for each id, never one the client chose. A faster
/// update than the floor is accepted and dropped (presence supersedes).
fn relay_awareness_yjs(
    broadcaster: &SharedBroadcaster,
    (session_id, principal): (u64, Option<&str>),
    session_docs: &mut HashSet<String>,
    doc_name: &str,
    id: serde_json::Value,
    update: &serde_json::Value,
) -> JsonRpcResponse {
    use mae_sync::yrs::updates::decoder::Decode;
    let bad =
        |m: &str| JsonRpcResponse::error(id.clone(), McpError::invalid_params("update", m.into()));
    let Some(bytes) = update.as_str().and_then(|u| base64_to_update(u).ok()) else {
        return bad("'update' is not base64");
    };
    let Ok(decoded) = mae_sync::yrs::sync::awareness::AwarenessUpdate::decode_v1(&bytes) else {
        return bad("'update' is not a y-protocols awareness update");
    };
    if decoded.clients.len() > MAX_AWARENESS_CLIENTS {
        return bad("'update' names too many clients");
    }
    let ids: Vec<u64> = decoded.clients.keys().map(|c| c.get()).collect();
    let stamp = principal.unwrap_or("unauthenticated").to_string();
    let principals = ids.iter().map(|c| (c.to_string(), stamp.clone())).collect();
    session_docs.insert(doc_name.to_string());
    let mut bc = broadcaster.lock().unwrap_or_else(|e| e.into_inner());
    bc.subscribe_doc(session_id, doc_name);
    bc.add_event_sub(session_id, "awareness_yjs");
    use mae_mcp::broadcast::AwarenessClaimError;
    match bc.claim_awareness(doc_name, (session_id, &stamp), &ids, MAX_AWARENESS_CLIENTS) {
        Ok(()) => {}
        Err(AwarenessClaimError::Taken(taken)) => {
            return JsonRpcResponse::error(
                id,
                McpError::awareness_not_owned(format!(
                    "awareness client {taken} on '{doc_name}' belongs to another principal"
                )),
            );
        }
        Err(AwarenessClaimError::TooMany) => {
            drop(bc);
            return bad("this session already holds its cap of awareness client ids here");
        }
    }
    if bc.awareness_due(
        session_id,
        doc_name,
        std::time::Instant::now(),
        AWARENESS_MIN_INTERVAL,
    ) {
        bc.broadcast_except(
            &EditorEvent::AwarenessYjs {
                doc_id: doc_name.to_string(),
                update_base64: update.as_str().unwrap_or_default().to_string(),
                principals,
            },
            session_id,
        );
    }
    JsonRpcResponse::success(id, serde_json::json!({ "relayed": true }))
}

/// The address field a presence update names but leaves empty, if any. An
/// empty `doc`, `kb_id` or `node_id` would name a document no KB has (`kbc:`,
/// `kbn:x:`), which skips the KB gate; refused rather than relayed.
fn empty_address(params: &serde_json::Value) -> Option<&'static str> {
    ["doc", "kb_id", "node_id"]
        .into_iter()
        .find(|k| params.get(*k).and_then(|v| v.as_str()) == Some(""))
}

/// The document an awareness message names, or why it names none.
///
/// The malformed-name check runs here as well as up front: the notification
/// form does not pass `refused_up_front`, and a subscription to such a name
/// would make a document of it when the session closes.
fn awareness_doc(params: &serde_json::Value) -> Result<String, McpError> {
    if let Some(key) = empty_address(params) {
        return Err(McpError::invalid_params(
            key,
            format!("{key} must not be empty"),
        ));
    }
    let doc_name = super::governor::requested_doc(params).unwrap_or_else(|| "default".to_string());
    if super::method_authz::malformed_kb_name(&doc_name) {
        return Err(McpError::doc_unavailable(format!(
            "document '{doc_name}' is not available"
        )));
    }
    Ok(doc_name)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_sync_awareness(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_label: Option<&str>,
    auth_principal: Option<&str>,
    transport: Transport,
    session_docs: &mut HashSet<String>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    // Pure relay: broadcast awareness to all other clients on same doc.
    // No persistence — awareness is ephemeral. The document is named as any
    // other request names it (`doc`, or `kb_id` with or without `node_id`),
    // so it gets that document's access check.
    let doc_name = match awareness_doc(params) {
        Ok(name) => name,
        Err(e) => return JsonRpcResponse::error(id, e),
    };
    // Relaying subscribes the session to the doc (a standing feed of its
    // updates): a KB doc needs read access to its KB first.
    if let Err(msg) = deny_kb_awareness(doc_store, &doc_name, auth_principal, transport).await {
        warn!(session = session_id, doc = %doc_name, reason = %msg, "sync/awareness denied");
        return JsonRpcResponse::error(id, msg.into());
    }
    // Presence on a private note would name it and who is in it, and the
    // relay subscribes the session to it: refused as for an unlisted node.
    if let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
        mae_sync::DocAddress::parse(&doc_name)
    {
        if crate::private_view::stored_node_private(doc_store, &doc_name).await {
            warn!(session = session_id, doc = %doc_name, "sync/awareness refused: a private note");
            return JsonRpcResponse::error(id, super::node_scope_denial(&kb_id, &node_id).into());
        }
    }
    if let Some(update) = params.get("update") {
        let who = (session_id, auth_principal);
        return relay_awareness_yjs(broadcaster, who, session_docs, &doc_name, id, update);
    }
    let state = &params["state"];
    debug!(
        session = session_id,
        doc = %doc_name,
        "sync/awareness: relaying"
    );
    // Track doc for cleanup and doc-scoped broadcast filtering.
    session_docs.insert(doc_name.clone());
    {
        let mut bc = broadcaster.lock().unwrap_or_else(|e| e.into_inner());
        bc.subscribe_doc(session_id, &doc_name);
        bc.broadcast_except(
            &EditorEvent::AwarenessUpdate {
                doc_id: doc_name.clone(),
                client_id: session_id,
                // Strict binding: authenticated peer's cursor label wins.
                user_name: auth_label.map(str::to_string).unwrap_or_else(|| {
                    state
                        .get("user_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string()
                }),
                cursor_row: state
                    .get("cursor_row")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize,
                cursor_col: state
                    .get("cursor_col")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize,
                selection: state.get("selection").and_then(|v| {
                    let arr = v.as_array()?;
                    if arr.len() == 4 {
                        Some((
                            arr[0].as_u64()? as usize,
                            arr[1].as_u64()? as usize,
                            arr[2].as_u64()? as usize,
                            arr[3].as_u64()? as usize,
                        ))
                    } else {
                        None
                    }
                }),
                mode: state
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("normal")
                    .to_string(),
            },
            session_id,
        );
    }
    // Awareness is a notification (no `id` field), so if it has an id,
    // respond with a simple ack.
    JsonRpcResponse::success(id, serde_json::json!({ "doc": doc_name }))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_sync_full_state(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    session_docs: &mut HashSet<String>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let doc_name = params["doc"].as_str().unwrap_or("default").to_string();
    if let Err(msg) = deny_kb_doc_read(doc_store, &doc_name, auth_principal, transport).await {
        warn!(session = session_id, doc = %doc_name, reason = %msg, "sync/full_state denied");
        return JsonRpcResponse::error(id, msg.into());
    }
    // Track this doc for disconnect cleanup and doc-scoped broadcast filtering.
    if session_docs.insert(doc_name.clone()) {
        let _ = doc_store.track_client_connect(&doc_name).await;
        broadcaster
            .lock()
            .unwrap()
            .subscribe_doc(session_id, &doc_name);
        debug!(session = session_id, doc = %doc_name, "sync/full_state: first interaction, tracking connect");
    }
    match doc_store.encode_state(&doc_name).await {
        Ok(state) => {
            let state_b64 = update_to_base64(&state);
            debug!(session = session_id, doc = %doc_name, state_len = state.len(), "sync/full_state: returning state");
            JsonRpcResponse::success(
                id,
                serde_json::json!({ "doc": doc_name, "state": state_b64 }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, storage_error(e)),
    }
}

pub(super) async fn handle_sync_diff(
    auth_principal: Option<&str>,
    transport: Transport,
    doc_store: &DocStore,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let doc_name = params["doc"].as_str().unwrap_or("default").to_string();
    // @ai-caution: [security] `sync/diff` returns the same KB CRDT bytes
    // `sync/state_vector` and `sync/full_state` are gated for. It was ungated,
    // so a peer could read any other peer's KB node state by asking for a diff
    // instead of a read — while `kb/node_fetch` on the same node correctly
    // refused. `deny_kb_doc_read` only denies `kb:`/`kbc:` docs, so plain file
    // collaboration is unaffected.
    if let Err(msg) = deny_kb_doc_read(doc_store, &doc_name, auth_principal, transport).await {
        warn!(doc = %doc_name, reason = %msg, "sync/diff denied");
        return JsonRpcResponse::error(id, msg.into());
    }
    let sv_b64 = match params["sv"].as_str() {
        Some(s) => s,
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("sv", "missing 'sv' field".to_string()),
            );
        }
    };
    let sv_bytes = match base64_to_update(sv_b64) {
        Ok(b) => b,
        Err(e) => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("sv", format!("invalid base64: {e}")),
            );
        }
    };
    // BUG C fix: atomic diff + sv under single lock (INV-2).
    match doc_store.encode_diff_and_sv(&doc_name, &sv_bytes).await {
        Ok((diff, server_sv)) => {
            let diff_b64 = update_to_base64(&diff);
            let server_sv_b64 = update_to_base64(&server_sv);
            JsonRpcResponse::success(
                id,
                serde_json::json!({
                    "doc": doc_name,
                    "update": diff_b64,
                    "server_sv": server_sv_b64,
                }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, storage_error(e)),
    }
}

// `deny_kb_doc_read` needs the principal and the transport, which pushes this
// past the 7-argument lint. Splitting the signature into a params struct here
// would obscure the call site for one lint, and the alternative — leaving the
// gate off — is what this function is being fixed for.
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_sync_resync(
    auth_principal: Option<&str>,
    transport: Transport,
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    session_docs: &mut HashSet<String>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    // Full resync: returns full state + state vector for a document.
    // BUG C fix: atomic state + sv under single lock (INV-2).
    let raw_name = params["doc"].as_str().unwrap_or("default").to_string();
    info!(session = session_id, doc = %raw_name, "sync/resync: processing");
    // @ai-caution: [security] `sync/resync` returns FULL document state and
    // additionally SUBSCRIBES the session to that doc's live broadcast. It was
    // ungated, which made it both a read of any peer's KB node and a way to
    // self-subscribe to every subsequent update to it. Gate before either.
    // Checked on the raw name as well as the resolved one so suffix resolution
    // cannot be used to reach a `kb:` doc by another spelling.
    if let Err(msg) = deny_kb_doc_read(doc_store, &raw_name, auth_principal, transport).await {
        warn!(session = session_id, doc = %raw_name, reason = %msg, "sync/resync denied");
        return JsonRpcResponse::error(id, msg.into());
    }
    // Resolve bare filenames via suffix matching (e.g. "test.txt" finds "file:no-project/test.txt").
    let doc_name = if doc_store.has_doc(&raw_name).await {
        raw_name.clone()
    } else if let Some(found) = doc_store.find_doc_by_suffix(&raw_name).await {
        info!(requested = %raw_name, resolved = %found, "resolved doc by suffix match");
        found
    } else {
        raw_name.clone() // fall through — will create new empty doc
    };
    // Suffix resolution can map a bare name onto a `kb:`/`kbc:` doc, so the
    // RESOLVED name has to be checked too — otherwise the gate above is
    // bypassable by asking for "notes.org" instead of "kb:notes.org".
    if doc_name != raw_name {
        if let Err(msg) = deny_kb_doc_read(doc_store, &doc_name, auth_principal, transport).await {
            warn!(session = session_id, doc = %doc_name, reason = %msg, "sync/resync denied (resolved)");
            return JsonRpcResponse::error(id, msg.into());
        }
    }
    // Track this doc for disconnect cleanup and doc-scoped broadcast filtering.
    if session_docs.insert(doc_name.clone()) {
        let _ = doc_store.track_client_connect(&doc_name).await;
        broadcaster
            .lock()
            .unwrap()
            .subscribe_doc(session_id, &doc_name);
    }
    match doc_store.encode_state_and_sv(&doc_name).await {
        Ok((state, sv)) => {
            info!(session = session_id, doc = %doc_name, state_len = state.len(), sv_len = sv.len(), "sync/resync: returning state");
            JsonRpcResponse::success(
                id,
                serde_json::json!({
                    "doc": doc_name,
                    "state": update_to_base64(&state),
                    "sv": update_to_base64(&sv),
                }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, storage_error(e)),
    }
}

pub(super) async fn handle_sync_share(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    (session_id, auth_principal, transport): (u64, Option<&str>, Transport),
    session_docs: &mut HashSet<String>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    // BUG D fix: use atomic share_doc (delete + create + connected_clients=1).
    let doc_name = params["doc"].as_str().unwrap_or("default").to_string();
    info!(session = session_id, doc = %doc_name, "sync/share: processing");
    // Track this doc for disconnect cleanup and doc-scoped broadcast filtering.
    session_docs.insert(doc_name.clone());
    broadcaster
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .subscribe_doc(session_id, &doc_name);
    let update_b64 = match params["update"].as_str() {
        Some(s) => s,
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("update", "missing 'update' field".to_string()),
            );
        }
    };
    let update_bytes = match base64_to_update(update_b64) {
        Ok(b) => b,
        Err(e) => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("update", format!("invalid base64: {e}")),
            );
        }
    };

    let by = Attribution::session(auth_principal, transport);
    match doc_store.share_doc(&doc_name, &update_bytes, by).await {
        Ok(result) => {
            info!(session = session_id, doc = %doc_name, wal_seq = result.wal_seq,
                        update_len = result.update.len(), "sync/share: accepted");
            // Record this session as the sharer for disconnect notifications.
            doc_store.set_sharer_session(&doc_name, session_id).await;
            // Broadcast to all OTHER subscribers (not the sharer).
            {
                let mut bc = broadcaster.lock().unwrap_or_else(|e| e.into_inner());
                bc.broadcast_except(
                    &EditorEvent::SyncUpdate {
                        buffer_name: doc_name.clone(),
                        update_base64: update_to_base64(&result.update),
                        wal_seq: result.wal_seq,
                        content_header: None,
                    },
                    session_id,
                );
                let subscriber_count = bc.client_count().saturating_sub(1);
                debug!(session = session_id, doc = %doc_name, subscriber_count, "sync/share: broadcast sent");
            }
            JsonRpcResponse::success(
                id,
                serde_json::json!({ "doc": doc_name, "wal_seq": result.wal_seq }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, super::write_failure("sync/share", e)),
    }
}
