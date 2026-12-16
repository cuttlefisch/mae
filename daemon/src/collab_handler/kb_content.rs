//! KB content doc-request handlers (`kb/share`, `kb/node_fetch`,
//! `kb/node_update`, `kb/collection_op`, `kb/collection_node_add`/
//! `kb/collection_node_remove`), split out of `collab_handler/mod.rs`'s
//! `handle_doc_request_inner` match (pure code motion — see that module's
//! doc comment).

use super::published_view::Caller;
use super::*;
use crate::member_label;

/// `kb/share`'s `collection_state`: required, and base64.
fn collection_state_param(params: &serde_json::Value) -> Result<Vec<u8>, McpError> {
    let invalid = |m: String| McpError::invalid_params("collection_state", m);
    let b64 = params["collection_state"]
        .as_str()
        .ok_or_else(|| invalid("missing 'collection_state' field".to_string()))?;
    base64_to_update(b64).map_err(|e| invalid(format!("invalid collection_state base64: {e}")))
}

/// The caller of `kb/share` and `kb/join`: session, principal, the session's
/// key (absent for a bearer or `none` session) and transport.
pub(super) type KbCaller<'a> = (u64, Option<&'a str>, Option<&'a [u8; 32]>, Transport);

/// ADR-018 strict binding: the OWNER is the AUTHENTICATED principal (key
/// fingerprint), overriding whatever the client baked in. A self-claimed
/// creator is simply ignored — never rejected. `none` mode (no principal)
/// keeps the client collection as-is (loopback trust).
fn bind_owner(
    collection_bytes: Vec<u8>,
    auth_principal: Option<&str>,
    owner_label: &str,
    kb_id: &str,
) -> Vec<u8> {
    let Some(principal) = auth_principal else {
        return collection_bytes;
    };
    match KbCollectionDoc::from_bytes(&collection_bytes) {
        Ok(mut coll) => {
            coll.set_owner(principal, owner_label);
            coll.encode_state()
        }
        Err(e) => {
            warn!(
                kb_id = %kb_id,
                error = %e,
                "kb/share: owner-binding decode failed; using client collection unbound"
            );
            collection_bytes
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_kb_share(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    (session_id, auth_principal, auth_pubkey, transport): KbCaller<'_>,
    auth_label: Option<&str>,
    session_docs: &mut HashSet<String>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let who = (session_id, Attribution::session(auth_principal, transport));
    let kb_id = match params["kb_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
            );
        }
    };
    let name = params["name"].as_str().unwrap_or("").to_string();
    // ADR-018: the client-supplied `creator` is only a DISPLAY label hint —
    // never authoritative. The daemon derives the OWNER from the verified
    // cert principal (key fingerprint) and ignores any claimed identity, so
    // there is no "creator mismatch" failure (the old I-7 reject is gone).
    let creator_hint = params["creator"].as_str().unwrap_or("").to_string();
    let owner_label = owner_label(auth_label, &creator_hint, auth_principal);
    info!(
        session = session_id, kb_id = %kb_id, name = %name,
        owner = ?auth_principal, owner_label = %owner_label, "kb/share"
    );

    // Decode the collection doc.
    let collection_bytes = match collection_state_param(params) {
        Ok(b) => b,
        Err(e) => return JsonRpcResponse::error(id, e),
    };
    let collection_bytes = bind_owner(collection_bytes, auth_principal, &owner_label, &kb_id);
    let collection_doc = format!("kbc:{kb_id}");
    // ADR-020 B-12: an owner reconnect/re-share must NOT clobber the daemon's
    // authoritative collection. It holds the durable membership — approved
    // members, roles, pending requests (set via kb/approve_member /
    // kb/add_member) — that the owner's LOCAL collection copy does not carry,
    // plus the collection's CRDT lineage. `share_doc` is destructive
    // (delete+replace), so re-sharing the owner-only copy silently revoked
    // every trusted member. PRESERVE an existing collection; create it only
    // on the FIRST share. Membership changes flow through the dedicated
    // member/approve/policy methods, never through re-share.
    if !doc_store.has_doc(&collection_doc).await {
        if let Err(e) = doc_store
            .share_doc(&collection_doc, &collection_bytes, who.1)
            .await
        {
            return JsonRpcResponse::error(
                id,
                McpError::internal_fault(format!("failed to share collection doc: {e}")),
            );
        }
    } else {
        // ADR-105 D5: the collection exists — but is it THIS caller's? (See
        // `kb_share_ownership` for why B-12's preserve-don't-clobber was not enough
        // on its own.)
        if let Some(resp) = kb_share_ownership::refuse_if_owned_by_another(
            doc_store,
            session_id,
            &kb_id,
            auth_principal,
            &id,
        )
        .await
        {
            return resp;
        }
        info!(
            session = session_id,
            kb_id = %kb_id,
            "kb/share: collection exists — preserving daemon-side membership (B-12)"
        );
    }
    // ADR-036 Amendment 1 F1: the sharer's key anchors the KB, at its first
    // share; an owner re-sharing a KB shared before the amendment anchors it.
    adopt_owner_anchor(doc_store, &kb_id, None, auth_pubkey).await;
    session_docs.insert(collection_doc.clone());
    // ADR-020 liveness: count the sharer as a connected client so the
    // collection doc isn't idle-evicted while the owner stays connected.
    let _ = doc_store.track_client_connect(&collection_doc).await;
    broadcaster
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .subscribe_doc(session_id, &collection_doc);

    widen_share_transport(doc_store, broadcaster, who, &kb_id, params).await;

    // Store each node doc.
    let nodes = params["nodes"].as_array();
    let mut node_count: u64 = 0;
    if let Some(node_arr) = nodes {
        for node in node_arr {
            let node_id = match node["id"].as_str() {
                Some(s) => s,
                None => continue,
            };
            let state_b64 = match node["state"].as_str() {
                Some(s) => s,
                None => continue,
            };
            let state_bytes = match base64_to_update(state_b64) {
                Ok(b) => b,
                Err(e) => {
                    warn!(session = session_id, node_id, error = %e, "kb/share: skipping node with invalid base64");
                    continue;
                }
            };
            let node_doc = mae_sync::kb_node_doc_name(&kb_id, node_id);
            // ADR-020 B-12: MERGE onto an existing node instead of
            // delete+replace, so an owner re-share does not reset the node's
            // CRDT lineage or clobber peer edits the owner hasn't seen yet.
            // Post-B-16 the owner's lineage is stable + persisted, so this is
            // a clean idempotent merge. Create fresh only on the first share.
            let node_res = if doc_store.has_doc(&node_doc).await {
                doc_store
                    .apply_update(&node_doc, &state_bytes, None, who.1)
                    .await
                    .map(|_| ())
            } else {
                doc_store
                    .share_doc(&node_doc, &state_bytes, who.1)
                    .await
                    .map(|_| ())
            };
            if let Err(e) = node_res {
                warn!(session = session_id, node_id, error = %e, "kb/share: failed to share node doc");
                continue;
            }
            session_docs.insert(node_doc.clone());
            let _ = doc_store.track_client_connect(&node_doc).await;
            broadcaster
                .lock()
                .unwrap()
                .subscribe_doc(session_id, &node_doc);
            node_count += 1;
        }
    }

    // Store KB metadata.
    let meta = serde_json::json!({
        "kb_id": kb_id,
        "name": name,
        "owner": auth_principal.unwrap_or(""),
        "owner_label": owner_label,
        "node_count": node_count,
        "shared_by": session_id,
    });
    doc_store.set_kb_meta(&kb_id, meta).await;

    info!(session = session_id, kb_id = %kb_id, node_count, "kb/share: complete");
    // Return the AUTHORITATIVE collection state (post-set_owner, or the
    // preserved one on re-share — B-12) so the owner can seed a local
    // collection replica and introspect its own KB's members/roles/policy
    // on the same CRDT lineage future `kbc:` broadcasts advance (C1).
    let owner_collection = doc_store
        .encode_state_and_sv(&collection_doc)
        .await
        .map(|(state, _sv)| update_to_base64(&state))
        .unwrap_or_default();
    JsonRpcResponse::success(
        id,
        serde_json::json!({
            "kb_id": kb_id,
            "shared": true,
            "node_count": node_count,
            "collection_state": owner_collection,
        }),
    )
}

// ADR-024 R1: fetch a single node's authoritative state so a fenced member
// can ADOPT it (drop its stale-epoch divergence, ADR-023) + re-author. The
// editor's local doc still carries the rejected op, so it cannot self-adopt.
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_kb_node_fetch(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    caller: Caller<'_>,
    session_docs: &mut HashSet<String>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let auth_principal = caller.principal;
    let kb_id = match params["kb_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
            );
        }
    };
    let node_id = match params["node_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("node_id", "missing 'node_id' field".to_string()),
            );
        }
    };
    info!(session = session_id, kb_id = %kb_id, node_id = %node_id, "kb/node_fetch");

    // Read access suffices (members only — a non-member is denied).
    match kb_access(doc_store, &kb_id, auth_principal, KbOp::Read, transport).await {
        Ok(AccessDecision::Allow) | Ok(AccessDecision::AllowAutoJoin) => {}
        Ok(AccessDecision::Deny(msg)) | Err(msg) => {
            warn!(session = session_id, kb_id = %kb_id, reason = %msg, "kb/node_fetch denied");
            return JsonRpcResponse::error(id, msg.into());
        }
        Ok(AccessDecision::Pending) => {
            return JsonRpcResponse::error(
                id,
                McpError::not_member(format!("cannot read KB '{kb_id}'")),
            );
        }
    }

    // ADR-113 Amendment 5: a reader gets the node's published revision, as
    // `kb/query.get` gives it, and never its document: no state, no
    // subscription. A node with none answers as a missing one.
    if super::published_view::is_reader(doc_store, &kb_id, caller, transport).await {
        let max = crate::kb_query::KbQueryLimits::default().max_body_bytes;
        let get = crate::review::published::get;
        return match get(doc_store, &kb_id, &node_id, auth_principal, max).await {
            Ok(Some(mut v)) => {
                v["published_view_only"] = serde_json::json!(true);
                JsonRpcResponse::success(id, v)
            }
            Ok(None) => JsonRpcResponse::error(id, super::published_view::refusal(&kb_id)),
            Err(e) => JsonRpcResponse::error(id, e),
        };
    }

    // #571: the gate above authorized the KB; this authorizes the DOCUMENT.
    // Placed here deliberately -- ABOVE both `encode_state_and_sv` (which
    // materializes any name via `get_or_create`, so a later check would still
    // permit pre-squatting a node id another KB will create) and the
    // subscribe below (a successful cross-KB fetch would otherwise grant a
    // STANDING live feed of that node's future updates, long outliving the
    // one response).
    if let Err(msg) = super::require_node_in_kb(doc_store, &kb_id, &node_id, None).await {
        warn!(session = session_id, kb_id = %kb_id, node_id = %node_id,
              "kb/node_fetch denied: node is not in this KB");
        return JsonRpcResponse::error(id, msg.into());
    }

    let node_doc = mae_sync::kb_node_doc_name(&kb_id, &node_id);
    // `_authorized`: the manifest check above has established that this node
    // belongs to this KB, so materializing its document here is a member fetching
    // a node whose content has not arrived yet — not a squat. ADR-105 makes the
    // ordering the comment above relies on structural: the plain accessor now
    // REFUSES to create a durable doc, so this call has to say that it may.
    match doc_store.encode_state_and_sv_authorized(&node_doc).await {
        Ok((state, sv)) => {
            // Keep the member live-subscribed to this node going forward.
            if session_docs.insert(node_doc.clone()) {
                let _ = doc_store.track_client_connect(&node_doc).await;
                broadcaster
                    .lock()
                    .unwrap()
                    .subscribe_doc(session_id, &node_doc);
            }
            JsonRpcResponse::success(
                id,
                serde_json::json!({
                    "kb_id": kb_id,
                    "node_id": node_id,
                    "state": update_to_base64(&state),
                    "sv": update_to_base64(&sv),
                }),
            )
        }
        Err(e) => JsonRpcResponse::error(
            id,
            McpError::internal_fault(format!("node fetch failed for '{node_id}': {e}")),
        ),
    }
}

// ADR-105 (#718): this path used to write `kb:{node_id}` from the flat, KB-unscoped
// doc namespace after gating `KbOp::Edit` on `kb_id` — so a write authorized against
// one KB landed on another KB's node, and the epoch fence did not close it (the
// author writes under their OWN KB's epoch, which the fence accepts).
//
// The address now carries `kb_id` (D2), which is what makes the collision
// unexpressible. The `require_node_in_kb` check below is defense in depth on top of
// that, per the prior-art brief: prefixed keys AND authorization checks, neither
// sufficient alone. It answers a question scoping does not — whether the node is in
// THIS KB's manifest.
//
// The old marker here warned that adding `require_node_in_kb` to this path would
// break node creation. ADR-105 first planned to add it anyway (D6) once the drain
// was reordered — and implementation refuted that. Post-scoping it is a
// MANIFEST-CONSISTENCY check, not a tenant-isolation one: the address already
// carries `kb_id` and `kb_access` above already proved membership, so all it adds
// is "a member may not create an orphan node inside their OWN KB". Against that it
// costs a distributed ordering dependency — a joining peer pulling nodes, or a
// relay forwarding content, can legitimately deliver a node update before its
// manifest entry. It broke ten such flows in the daemon's own suite. Withdrawn;
// see ADR-105 D6.
/// The parsed, validated parameters of a `kb/node_update` call.
///
/// Extracted so `handle_kb_node_update` is about UPDATING a node rather than
/// about reading JSON — it was 259 lines against an 80-line ceiling before
/// ADR-107 added anything, and parameter parsing was a third of it.
struct NodeUpdateParams {
    kb_id: String,
    node_id: String,
    update_bytes: Vec<u8>,
    /// ADR-037 #171: re-encrypt in place — PURGE the plaintext snapshot + WAL and
    /// recreate from a ciphertext-only op, rather than stacking the op-set on top.
    reseal: bool,
    /// ADR-107: replace the node document with a fresh single-client lineage,
    /// discarding its operation history. Structurally the same store operation as
    /// a reseal (purge and replace, never merge), so it shares that path rather
    /// than growing a second one (principle #8). What differs is the gate: a
    /// rebirth must be BOUND to an owner-signed `Rebirth` op.
    rebirth: bool,
}

impl NodeUpdateParams {
    fn parse(params: &serde_json::Value, max_update: usize) -> Result<Self, McpError> {
        let field = |name: &str| -> Result<String, McpError> {
            params[name]
                .as_str()
                .map(|s| s.to_string())
                .ok_or_else(|| McpError::invalid_params(name, format!("missing '{name}' field")))
        };
        let kb_id = field("kb_id")?;
        let node_id = field("node_id")?;
        let update_bytes = base64_to_update(&field("update")?).map_err(|e| {
            McpError::invalid_params("update", format!("invalid 'update' base64: {e}"))
        })?;
        if update_bytes.len() > max_update {
            return Err(McpError::update_too_large(
                format!("node update exceeds {max_update} bytes"),
                update_bytes.len(),
                max_update,
            ));
        }
        Ok(Self {
            kb_id,
            node_id,
            update_bytes,
            reseal: params["reseal"].as_bool().unwrap_or(false),
            rebirth: params["rebirth"].as_bool().unwrap_or(false),
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_kb_node_update(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    (auth_principal, auth_pubkey): (Option<&str>, Option<&[u8; 32]>),
    session_docs: &mut HashSet<String>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let parsed = match NodeUpdateParams::parse(params, doc_store.max_update_size()) {
        Ok(p) => p,
        Err(e) => return JsonRpcResponse::error(id, e),
    };
    let NodeUpdateParams {
        kb_id,
        node_id,
        update_bytes,
        reseal,
        rebirth,
    } = parsed;

    // Rebirth is owner-only (ADR-107 D4) for the same reason reseal is: it
    // destroys state, and that is a decision rather than an edit.
    let required_op = if reseal || rebirth {
        KbOp::Manage
    } else {
        KbOp::Edit
    };
    // Perf: the `kbc:{kb_id}` collection doc is NOT mutated by this handler
    // arm (only the `kb:{node}` doc is), so load it ONCE and share the
    // snapshot across all four gates below instead of re-encoding+decoding
    // it 4× (kb_access / resolve_content_anchor / verify_content_op /
    // enforce_epoch_fence). `None` (a failed load) makes each gate load
    // itself, reproducing its exact original semantics.
    let pre_coll = load_collection(doc_store, &kb_id).await.ok();
    adopt_owner_anchor(doc_store, &kb_id, pre_coll.as_ref(), auth_pubkey).await;
    let decision = kb_access_with_coll(
        doc_store,
        &kb_id,
        auth_principal,
        required_op,
        transport,
        pre_coll.as_ref(),
    )
    .await;
    if let Err(msg) = require_allow(decision, || format!("cannot edit KB '{kb_id}'")) {
        warn!(session = session_id, kb_id = %kb_id, reseal, reason = %msg, "kb/node_update denied");
        return JsonRpcResponse::error(id, msg.into());
    }

    let node_doc = mae_sync::kb_node_doc_name(&kb_id, &node_id);

    // ADR-036 §D3 + Amendment 1: one verification for every write path —
    // unsigned policy (F6), signature (F1), authorship (F4), and membership at
    // the op's epoch from the source `kb_access` just read (F2). The verified
    // header rides the broadcast, so a mesh peer re-verifies the same op (#255).
    // The header fields are this request's own top-level params.
    let sender = OpSender::session(auth_principal, transport);
    let node = (kb_id.as_str(), node_id.as_str());
    let verified = verify_node_op(
        doc_store,
        node,
        &update_bytes,
        Some(params),
        sender,
        pre_coll.as_ref(),
    );
    let content_header = match verified.await {
        Ok(signed) => signed.map(|s| s.header_params()),
        Err(e) => {
            warn!(session = session_id, kb_id = %kb_id, node_id = %node_id, reason = %e,
                  "kb/node_update: CONTENT OP REJECTED (ADR-036)");
            return JsonRpcResponse::error(id, e.into());
        }
    };

    // ADR-023 (B-19) EPOCH FENCE — the security core. `kb_access` above
    // confirmed the sender's *current* role permits editing, but a granted
    // member must author under their *current-epoch* client_id. Decode the
    // update's NEW ops (those beyond the daemon's authoritative node SV) and
    // reject any authored under a stale-epoch client_id. That is precisely a
    // member's pre-grant divergent lineage (e.g. viewer-era edits) trying to
    // cascade after a grant — denied here, at the daemon, independent of any
    // (possibly malicious) client behaviour. Only enforced in key-auth mode:
    // `none`/loopback has no per-identity principal to derive an epoch from.
    // A reseal REPLACES the doc (fresh op-set at clock 0) — there is no prior-SV
    // merge to fence, and the owner's op is authored under its current epoch
    // anyway, so the fence is skipped for it (owner-gated above).
    if !reseal {
        if let Some(principal) = auth_principal {
            if let Err(reason) = enforce_epoch_fence_with_coll(
                doc_store,
                &kb_id,
                &node_id,
                &node_doc,
                &update_bytes,
                principal,
                pre_coll.as_ref(),
            )
            .await
            {
                warn!(
                    session = session_id, kb_id = %kb_id, node_id = %node_id, %reason,
                    "kb/node_update: epoch fence rejected (B-19)"
                );
                return JsonRpcResponse::error(id, reason.into());
            }
        }
    }

    // A private note is written by its latest writer only, on this route and
    // `sync/update` alike, decided before the session is subscribed below:
    // anyone else's write would subscribe them to it, and one removing the
    // mark would make it readable to them. Refused as an unlisted node's write
    // reads (`crate::private_view::write_refused`).
    {
        let signer = crate::doc_editors::verified_signer(content_header.as_ref());
        let writer = Writer::signed(Attribution::session(auth_principal, transport), signer);
        if crate::private_view::write_refused(doc_store, &kb_id, &node_id, &writer).await {
            warn!(session = session_id, kb_id = %kb_id, node_id = %node_id,
                  "kb/node_update refused: a private note");
            return JsonRpcResponse::error(id, super::node_scope_denial(&kb_id, &node_id).into());
        }
    }

    // ADR-020 liveness: an editing session keeps its node doc alive (count
    // it as a connected client on first touch) so the doc the member is
    // actively editing isn't idle-evicted out from under them.
    if session_docs.insert(node_doc.clone()) {
        let _ = doc_store.track_client_connect(&node_doc).await;
        broadcaster
            .lock()
            .unwrap()
            .subscribe_doc(session_id, &node_doc);
    }
    if let Some(resp) = gate_rebirth(RebirthGate {
        doc_store,
        kb_id: &kb_id,
        node_id: &node_id,
        state: &update_bytes,
        pre_coll: pre_coll.as_ref(),
        session_id,
        id: id.clone(),
        requested: rebirth,
    })
    .await
    {
        return resp;
    }

    if let Err(e) = refuse_mistyped_node_update(
        doc_store,
        (&kb_id, &node_doc),
        pre_coll.as_ref(),
        &update_bytes,
        reseal || rebirth,
    )
    .await
    {
        return JsonRpcResponse::error(id, e);
    }
    let signer = crate::doc_editors::verified_signer(content_header.as_ref());
    let by = Writer::signed(Attribution::session(auth_principal, transport), signer);
    let applied = write_node(doc_store, &node_doc, &update_bytes, reseal || rebirth, by).await;
    match applied {
        Ok(result) => {
            // A note this update made private is no session's to follow: its
            // earlier subscribers subscribed while it was public, and the
            // update itself may carry new text with the tag. Nothing is sent,
            // and every subscription to it is dropped (`crate::private_view`).
            if crate::private_view::withdraw_if_withheld(doc_store, broadcaster, &node_doc).await {
                info!(session = session_id, kb_id = %kb_id, node_id = %node_id, wal_seq = result.wal_seq, "kb/node_update: applied; the note is private, so it is not broadcast");
                return JsonRpcResponse::success(id, serde_json::json!({ "applied": true }));
            }
            // Broadcast to other subscribers of the collection.
            {
                let mut bc = broadcaster.lock().unwrap_or_else(|e| e.into_inner());
                bc.broadcast_except(
                    &EditorEvent::SyncUpdate {
                        buffer_name: node_doc.clone(),
                        update_base64: update_to_base64(&result.update),
                        wal_seq: result.wal_seq,
                        // Relay the verified authorship header so a peer daemon
                        // re-verifies this op (ADR-036 mesh propagation).
                        content_header,
                    },
                    session_id,
                );
            }
            info!(session = session_id, kb_id = %kb_id, node_id = %node_id, wal_seq = result.wal_seq, reseal, "kb/node_update: applied");
            JsonRpcResponse::success(id, serde_json::json!({ "applied": true }))
        }
        Err(e) => {
            // Refused under the document's lock after the session was
            // subscribed above (a write racing the note being made private):
            // nobody follows a private note.
            if matches!(e, crate::storage::StorageError::PrivateNote { .. }) {
                let _ =
                    crate::private_view::withdraw_if_withheld(doc_store, broadcaster, &node_doc)
                        .await;
            }
            JsonRpcResponse::error(id, super::write_failure("failed to apply node update", e))
        }
    }
}

/// Write a `kb/node_update`. #171: a reseal or rebirth PURGES + replaces
/// (delete plaintext snapshot+WAL, recreate from this ciphertext-only op); an
/// ordinary edit MERGES into the CRDT. Either way `by` is recorded (ADR-113 D3).
async fn write_node(
    doc_store: &DocStore,
    node_doc: &str,
    update: &[u8],
    replace: bool,
    by: Writer<'_>,
) -> Result<crate::doc_store::ApplyResult, crate::storage::StorageError> {
    if replace {
        doc_store.share_doc(node_doc, update, by).await
    } else {
        doc_store.apply_update(node_doc, update, None, by).await
    }
}

/// Transport exposure (ADR-018/025): the `transport` param (hub|p2p|both,
/// default hub) WIDENS the KB's policy from its stored value, so a first
/// p2p-share is P2p-only while `kb-share` + `kb-share-p2p` becomes Both
/// (unlike membership, transport is owner-set metadata — safe on
/// re-share). This is how `kb-share-p2p` *establishes* a mesh-exposed KB.
async fn widen_share_transport(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    who: (u64, Attribution<'_>),
    kb_id: &str,
    params: &serde_json::Value,
) {
    let requested_transport = params["transport"]
        .as_str()
        .and_then(mae_sync::kb::TransportPolicy::parse)
        .unwrap_or(mae_sync::kb::TransportPolicy::Hub);
    if let Ok(mut coll) = load_collection(doc_store, kb_id).await {
        let raw = coll.transport_policy_raw();
        let new = raw.map_or(requested_transport, |c| c.union(requested_transport));
        if Some(new) != raw {
            let update = coll.set_transport_policy(new);
            if let Err(e) =
                persist_and_broadcast_collection(doc_store, broadcaster, who, kb_id, &update).await
            {
                warn!(kb_id = %kb_id, error = %e, "kb/share: failed to set transport policy");
            } else {
                info!(kb_id = %kb_id, transport = %new.as_str(), "kb/share: transport exposure set");
            }
        }
    }
}

/// Arguments to [`gate_rebirth`], grouped so the call site stays one statement.
struct RebirthGate<'a> {
    doc_store: &'a DocStore,
    kb_id: &'a str,
    node_id: &'a str,
    state: &'a [u8],
    pre_coll: Option<&'a KbCollectionDoc>,
    session_id: u64,
    id: serde_json::Value,
    /// Whether the caller asked for a rebirth at all. `false` short-circuits, so
    /// the ordinary edit path pays nothing.
    requested: bool,
}

/// The ADR-107 rebirth gate. `Some(response)` means REFUSED.
///
/// Split out of `handle_kb_node_update` (already 259 lines) rather than blessed —
/// and it reads better alone anyway, since the reasoning is about authority
/// versus binding rather than about applying an update.
async fn gate_rebirth(g: RebirthGate<'_>) -> Option<JsonRpcResponse> {
    if !g.requested {
        return None;
    }
    // @ai-caution: [security] This is the ONLY thing stopping a `rebirth: true`
    // call from replacing a node with arbitrary content while destroying the
    // history that would show what changed. `kb_access(Manage)` proves the caller
    // may rebirth SOMETHING; this proves it is rebirthing what the owner actually
    // signed. Both are required — authority without binding lets a compromised
    // owner session rewrite silently, and a relay never sees the difference.
    match verify_rebirth_binding(g.doc_store, g.kb_id, g.node_id, g.state, g.pre_coll).await {
        Ok(()) => {
            info!(
                session = g.session_id, kb_id = %g.kb_id, node_id = %g.node_id,
                "kb/node_update: rebirth verified against the signed op-log (ADR-107)"
            );
            None
        }
        Err(msg) => {
            warn!(
                session = g.session_id, kb_id = %g.kb_id, node_id = %g.node_id,
                reason = %msg,
                "kb/node_update: REBIRTH REJECTED (ADR-107)"
            );
            Some(JsonRpcResponse::error(g.id, msg.into()))
        }
    }
}

/// ADR-107: does `state` match an owner-signed `Rebirth` op for this node?
///
/// Three things must hold, and each closes a distinct attack:
///
/// 1. **A `Rebirth` op for this node exists in the signed log** — so a rebirth
///    cannot be performed without one, which is what makes it observable to
///    peers rather than a silent local truncation.
/// 2. **The op is owner-authored** — `derive_rebirths` enforces this, resolving
///    the owner across identity rotations.
/// 3. **The state hashes to what the op signed** — otherwise authority to
///    rebirth becomes authority to substitute arbitrary content, and the
///    destroyed history is exactly what would have revealed it.
///
/// The hash is `KbNodeDoc::rebirth_hash`, which covers every field a reborn node
/// must reproduce — deliberately wider than `content_hash` (title+body+tags),
/// since anything outside it is unverifiable once the history is gone.
async fn verify_rebirth_binding(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    state: &[u8],
    pre_coll: Option<&KbCollectionDoc>,
) -> Result<(), Refusal> {
    let unverified = |m: String| Refusal::new(RefusalKind::RebirthUnverified, m);
    let anchor = resolve_content_anchor_with_coll(doc_store, kb_id, pre_coll)
        .await
        .ok_or_else(|| {
            unverified(format!(
                "KB '{kb_id}' has no content anchor, so no rebirth can be verified"
            ))
        })?;
    let loaded;
    let coll = match pre_coll {
        Some(c) => c,
        None => {
            loaded = load_collection(doc_store, kb_id).await.map_err(|e| {
                let m = format!("rebirth: could not load collection '{kb_id}': {e}");
                e.with_message(m)
            })?;
            &loaded
        }
    };
    let rebirths = mae_sync::membership::derive_rebirths(&coll.oplog_ops(), &anchor);
    let (_epoch, signed_hash) = rebirths.get(node_id).ok_or_else(|| {
        unverified(format!(
            "rebirth: no owner-signed Rebirth op for node '{node_id}' in KB '{kb_id}'              -- author the op first, or this is not a rebirth"
        ))
    })?;

    let doc = mae_sync::kb::KbNodeDoc::from_bytes(state).map_err(|e| {
        unverified(format!(
            "rebirth: supplied state is not a decodable node doc: {e}"
        ))
    })?;
    let actual = doc.rebirth_hash();
    if &actual != signed_hash {
        return Err(unverified(format!(
            "rebirth: supplied state for '{node_id}' hashes to {actual} but the              owner signed {signed_hash} -- refusing to replace a node with content              the owner did not sign"
        )));
    }
    Ok(())
}

/// `kb/collection_op`'s `kb_id` and decoded `update`, within the update size
/// cap.
fn collection_op_params(
    params: &serde_json::Value,
    max_update: usize,
) -> Result<(String, Vec<u8>), McpError> {
    let kb_id = params["kb_id"]
        .as_str()
        .ok_or_else(|| McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()))?
        .to_string();
    let encoded = params["update"]
        .as_str()
        .ok_or_else(|| McpError::invalid_params("update", "missing 'update' field".to_string()))?;
    let update = base64_to_update(encoded)
        .map_err(|e| McpError::invalid_params("update", format!("invalid 'update' base64: {e}")))?;
    if update.len() > max_update {
        return Err(McpError::update_too_large(
            format!("collection update exceeds {max_update} bytes"),
            update.len(),
            max_update,
        ));
    }
    Ok((kb_id, update))
}

pub(super) async fn handle_kb_collection_op(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let who = (session_id, Attribution::session(auth_principal, transport));
    // ADR-037 Phase 3a: the editor's outbound collection-write path. The owner
    // authors a signed collection delta LOCALLY (a signed membership op, an
    // encryption-flag flip, …) and ships the opaque bytes here. The daemon stays
    // KEY-BLIND: it never inspects op semantics nor holds a content key — it only
    // confirms owner authority (Manage) and stores + rebroadcasts the
    // owner-signed bytes. `append_signed_op` (which produced them) does not
    // validate; every peer DERIVES validity from the signed log. This is the
    // only way to author signed membership for an EDITOR-owned KB while keeping
    // the daemon unable to read content (the owner, not the daemon, holds the key).
    let (kb_id, update) = match collection_op_params(params, doc_store.max_update_size()) {
        Ok(p) => p,
        Err(e) => return JsonRpcResponse::error(id, e),
    };
    // ADR-018: collection ops are owner-only (Manage) — with ONE narrow
    // exception (ADR-040 PR2c/PR3): a non-owner member managing their OWN identity
    // (self-rotation, recovery-key registration, or recovery rotation). Probe Manage
    // first; if it denies, accept the update IFF it is exactly such a self-service op
    // (`verify_member_self_service_update`) and nothing else.
    let manage = kb_access(doc_store, &kb_id, auth_principal, KbOp::Manage, transport).await;
    // The `(successor, predecessor)` pairs of an accepted rotation/recovery — used to
    // mirror each successor into the roster below. On the OWNER path (#265) these are
    // the owner's own self-`Rebind`s; on the member path they are the verified member
    // self-service rebinds; a bare recovery-key registration contributes none.
    let rebind_pairs: Vec<(String, String)> = match manage {
        Ok(AccessDecision::Allow) => {
            // #265: an OWNER's self-rotation reaches HERE (Manage = Allow), and its
            // `Rebind` must ALSO be mirrored into the roster — otherwise on an
            // un-anchored (owned/hub) KB the owner is locked out of their own KB after
            // reconnecting under the new key (`role_of(new_fp) = None`). The member
            // branch below already does this for non-owner rotations; do the same for
            // the owner. (Scans only the caller's own self-`Rebind`s — see the helper.)
            owner_self_rebind_pairs(doc_store, &kb_id, auth_principal.unwrap_or(""), &update).await
        }
        other => {
            match verify_member_self_service_update(doc_store, &kb_id, auth_principal, &update)
                .await
            {
                Ok(pairs) => {
                    info!(
                        session = session_id,
                        kb_id = %kb_id,
                        principal = auth_principal.unwrap_or("?"),
                        rebinds = pairs.len(),
                        "kb/collection_op: accepted a member self-service identity op (ADR-040 PR2c/PR3)"
                    );
                    pairs
                }
                Err(rebind_reason) => {
                    // The refusal keeps the Manage gate's kind: a non-member is
                    // `not_member`, a non-owner member `role_forbidden`.
                    let base = match other {
                        Ok(AccessDecision::Deny(r)) | Err(r) => r,
                        _ => Refusal::not_member(format!("not authorized to manage KB '{kb_id}'")),
                    };
                    let message = format!(
                        "{base} (and not a member self-service identity op: {rebind_reason})"
                    );
                    return JsonRpcResponse::error(id, base.with_message(message).into());
                }
            }
        }
    };
    // #156 F5: the owner sets `scrub` on the enable-time manifest-title-blank op so
    // the daemon force-COMPACTS the `kbc:` doc after applying — re-snapshotting the
    // title-blanked state and trimming + TRUNCATE-checkpointing the WAL (secure_delete
    // zeroes the freed pages), so the pre-enable cleartext title cannot linger in the
    // `kbc:` WAL at rest. (The manifest doc is mutated in place, not replaced like a
    // node doc under #171.) Additive flag — an old daemon ignores it.
    let scrub = params["scrub"].as_bool().unwrap_or(false);
    // A switch to E2E over plaintext (`doc_store_e2e_switch`) and an unsigned
    // node-list change (`doc_store_node_list_guard`) are refused inside the
    // write itself, on every path; here they only keep their kind.
    match super::persist_and_broadcast_collection_typed(
        doc_store,
        broadcaster,
        who,
        &kb_id,
        &update,
    )
    .await
    {
        Ok(wal_seq) => {
            if scrub {
                let coll_doc = format!("kbc:{kb_id}");
                if let Err(e) = doc_store.compact_doc(&coll_doc).await {
                    warn!(session = session_id, kb_id = %kb_id, error = %e, "kb/collection_op: scrub compaction failed (title may linger in the WAL until next compaction)");
                }
            }
            // ADR-040 PR2c/PR3: a member self-rotation or recovery rotation only appends
            // the `Rebind` to the op-log (a bare recovery-key registration appends none).
            // On a roster-model (owned/un-anchored) daemon, mirror each successor into the
            // `member_roles` roster with the PREDECESSOR's role so
            // it gains access here too — parallel to how `kb/add_member` mirrors
            // roster↔op-log. Additive: the predecessor is left in place (no lockout of
            // the rotating session); the user removes the old key explicitly. Derive
            // peers already alias + retire via the PR2a post-pass. Key-blind (the
            // roster holds no secrets).
            if !rebind_pairs.is_empty() {
                if let Ok(mut coll) = load_collection(doc_store, &kb_id).await {
                    for (successor, predecessor) in &rebind_pairs {
                        let role = coll.role_of(predecessor).unwrap_or(SyncRole::Editor);
                        let label = successor_label(&coll, successor, predecessor);
                        let u = coll.upsert_member(successor, &label, role);
                        if let Err(e) = persist_and_broadcast_collection(
                            doc_store,
                            broadcaster,
                            who,
                            &kb_id,
                            &u,
                        )
                        .await
                        {
                            warn!(session = session_id, kb_id = %kb_id, error = %e, "kb/collection_op: failed to mirror rotated successor into the roster");
                        }
                    }
                }
            }
            JsonRpcResponse::success(
                id,
                serde_json::json!({ "applied": true, "wal_seq": wal_seq, "scrubbed": scrub }),
            )
        }
        Err(
            e @ (crate::storage::StorageError::E2eSwitchRefused { .. }
            | crate::storage::StorageError::NodeHasRevisions { .. }
            | crate::storage::StorageError::UnsignedNodeListChange { .. }
            | crate::storage::StorageError::InBin { .. }
            | crate::storage::StorageError::Purged { .. }),
        ) => JsonRpcResponse::error(id, super::storage_error(e)),
        Err(e) => JsonRpcResponse::error(
            id,
            McpError::internal_fault(format!("failed to persist collection: {e}")),
        ),
    }
}

// Phase D1.1 (ADR-029): add/remove a node in a KB's collection manifest
// (`kbc:{kb_id}`). The projector materializes manifest membership into cozo, so
// this is how a *created* node joins the daemon's projection and a *deleted* one
// leaves it (the node doc itself rides `kb/node_update`). Daemon computes the
// collection update server-side (mirrors `kb/add_member`); authorized at Editor
// level (KbOp::Edit) like a node edit, and broadcast to other subscribers.
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_kb_collection_node_add_remove(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    method: &str,
    id: serde_json::Value,
    params: &serde_json::Value,
    max_scan_nodes: usize,
) -> JsonRpcResponse {
    let who = (session_id, Attribution::session(auth_principal, transport));
    let add = method == "kb/collection_node_add";
    let kb_id = match params["kb_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
            );
        }
    };
    let node_id = match params["node_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("node_id", "missing 'node_id' field".to_string()),
            );
        }
    };
    let title = params["title"].as_str().unwrap_or("");
    let decision = kb_access(doc_store, &kb_id, auth_principal, KbOp::Edit, transport).await;
    if let Err(r) = require_allow(decision, || format!("not authorized to edit KB '{kb_id}'")) {
        return JsonRpcResponse::error(id, r.into());
    }
    let mut coll = match load_collection(doc_store, &kb_id).await {
        Ok(c) => c,
        Err(e) => return JsonRpcResponse::error(id, e.into()),
    };
    // ADR-036 Amendment 2 (G1, G2): the change carries its author's signature,
    // refused unsigned once `require_signed_content_ops` is on. A removal
    // signs no title.
    let (action, signed_title) = match add {
        true => (mae_sync::manifest_op::ManifestAction::Add, title),
        false => (mae_sync::manifest_op::ManifestAction::Remove, ""),
    };
    let sender = super::content_verify::OpSender::session(auth_principal, transport);
    let change = (kb_id.as_str(), node_id.as_str(), action, signed_title);
    let verified =
        super::content_verify::verify_manifest_op(doc_store, change, params, sender, &coll).await;
    let signer = match verified {
        Ok(signer) => signer,
        Err(r) => return JsonRpcResponse::error(id, r.into()),
    };
    // ADR-125 D2, D4: what the result reports about the bin, read before
    // the write: whether an add re-lists a binned node (a restore), and a
    // removal's incoming links (also recorded on its bin row).
    let binned_before = match doc_store
        .bin_rows(&kb_id, std::slice::from_ref(&node_id))
        .await
    {
        Ok(rows) => !rows.is_empty(),
        Err(e) => return JsonRpcResponse::error(id, super::storage_error(e)),
    };
    let links = match add {
        true => None,
        false => {
            crate::kb_query::incoming_link_count(doc_store, &kb_id, &node_id, &coll, max_scan_nodes)
                .await
        }
    };
    let update = if add {
        coll.add_node(&node_id, title)
    } else {
        coll.remove_node(&node_id)
    };
    // A verified manifest op's update may change the node list (G3); an
    // unsigned one, accepted while the switch is off, is the session's own.
    let by = match signer.as_deref() {
        Some(author) => {
            let change = crate::doc_editors::ManifestChange {
                node_id: &node_id,
                title: add.then_some(title),
            };
            crate::doc_editors::Writer::manifest_op(who.1, author, change)
        }
        None => who.1.into(),
    };
    let by = by.with_removal_links(links);
    // #727 part 3: a verified change goes out with its signed op, so a mesh
    // joiner can verify it; an unsigned one with none (a joiner refuses it).
    let header = signer.is_some().then(|| {
        super::content_verify::manifest_relay_header(params, (action, &node_id, signed_title))
    });
    match super::persist_and_broadcast_collection_with(
        doc_store,
        broadcaster,
        (who.0, by),
        (&kb_id, &update),
        header,
    )
    .await
    {
        Ok(_) => {
            info!(session = session_id, kb_id = %kb_id, node_id = %node_id, add, "kb collection-manifest change");
            let mut result =
                serde_json::json!({ "kb_id": kb_id, "node_id": node_id, "added": add });
            match add {
                true => result["restored"] = serde_json::json!(binned_before),
                false => bin_result(doc_store, &mut result, &kb_id, &node_id, links).await,
            }
            JsonRpcResponse::success(id, result)
        }
        Err(e) => JsonRpcResponse::error(id, super::storage_error(e)),
    }
}

/// ADR-125 D2: a removal's bin fields, from the row as storage now holds it
/// (read back, not assumed): `binned` false when no row exists (the node was
/// not listed, so nothing was removed).
async fn bin_result(
    doc_store: &DocStore,
    result: &mut serde_json::Value,
    kb_id: &str,
    node_id: &str,
    links: Option<u64>,
) {
    let row = match doc_store.bin_rows(kb_id, &[node_id.to_string()]).await {
        Ok(rows) => rows.into_iter().next(),
        Err(e) => {
            // the delete stands; only its report is short
            tracing::warn!(kb_id, node_id, error = %e, "bin: row could not be read back");
            None
        }
    };
    result["binned"] = serde_json::json!(row.is_some());
    result["incoming_links"] = serde_json::json!(links);
    if let Some(row) = row {
        result["undo_until"] = serde_json::json!(doc_store.bin_policy().undo_until(&row));
    }
}

/// The owner's label on `kb/share`: the session's label, or the client's
/// `creator` hint only for a session with no principal (the hint is
/// self-asserted, and review reads show the publisher's label). Never a key
/// ([`member_label::stored`]).
fn owner_label(auth_label: Option<&str>, creator_hint: &str, principal: Option<&str>) -> String {
    let label = auth_label.or(Some(creator_hint));
    member_label::stored(label, &[principal.unwrap_or_default()]).to_string()
}

/// A rebind successor's label: its own when it already has one (an owner may
/// have added the new key by name), else the predecessor's, since it is the
/// same person under a new key. Never either key.
pub(super) fn successor_label(
    coll: &KbCollectionDoc,
    successor: &str,
    predecessor: &str,
) -> String {
    let keys = [successor, predecessor];
    let label_of = |fp: &str| {
        coll.member_roles()
            .into_iter()
            .find(|m| m.fingerprint == fp)
            .map(|m| m.label)
    };
    let own = label_of(successor);
    let own = member_label::stored(own.as_deref(), &keys);
    if !own.is_empty() {
        return own.to_string();
    }
    member_label::stored(label_of(predecessor).as_deref(), &keys).to_string()
}
