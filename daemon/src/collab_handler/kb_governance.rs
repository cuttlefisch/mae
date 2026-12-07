//! KB governance doc-request handlers (`kb/set_policy`, `kb/set_governance`,
//! `kb/block_principal`/`kb/unblock_principal`, `kb/blocklist`, `kb/revoke`;
//! `kb/rename` is dispatched from here to `kb_rename.rs`),
//! split out of `collab_handler/mod.rs`'s `handle_doc_request_inner` match
//! (pure code motion — see that module's doc comment).

use super::*;

pub(super) async fn handle_kb_set_policy(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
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
            )
        }
    };
    let policy = match params["policy"].as_str().and_then(JoinPolicy::parse) {
        Some(p) => p,
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params(
                    "policy",
                    "policy must be restrictive|invite|permissive".to_string(),
                ),
            )
        }
    };
    let decision = kb_access(doc_store, &kb_id, auth_principal, KbOp::Manage, transport).await;
    if let Err(r) = require_allow(decision, || {
        format!("not authorized to manage KB '{kb_id}'")
    }) {
        return JsonRpcResponse::error(id, r.into());
    }
    let mut coll = match load_collection(doc_store, &kb_id).await {
        Ok(c) => c,
        Err(e) => return JsonRpcResponse::error(id, e.into()),
    };
    let update = coll.set_join_policy(policy);
    match persist_and_broadcast_collection(doc_store, broadcaster, who, &kb_id, &update).await {
        Ok(_) => {
            info!(session = session_id, kb_id = %kb_id, policy = policy.as_str(), "kb/set_policy: complete");
            JsonRpcResponse::success(
                id,
                serde_json::json!({ "kb_id": kb_id, "policy": policy.as_str() }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, McpError::internal_fault(e)),
    }
}

/// Whether this session is the daemon's own operator: the session presents
/// the daemon's own identity (the editor on the same machine shares its key
/// file), or the session is the unauthenticated loopback of `auth.mode =
/// none`, which `kb_access` already trusts fully. Without a daemon identity
/// an authenticated session is never the operator (fail closed).
fn is_daemon_operator(doc_store: &DocStore, auth_principal: Option<&str>) -> bool {
    match auth_principal {
        None => true,
        Some(p) => doc_store.signer().is_some_and(|me| me.fingerprint() == p),
    }
}

fn not_operator(id: serde_json::Value) -> JsonRpcResponse {
    JsonRpcResponse::error(
        id,
        McpError::not_operator(
            "only this daemon's operator may read or change its local blocklist".to_string(),
        ),
    )
}

// ADR-039 A2 (#162): manage this daemon's LOCAL self-protection blocklist for a KB.
// NOT owner-gated and NOT routed through `kb_access`: blocking even the owner is
// the explicit capability (you reach for a local block precisely when you cannot
// get a principal globally removed but want THIS daemon to stop trusting them),
// and it mutates only local trust, never the synced `kbc:` collection.
// The block is honored at every membership-derivation site (`membership_view_for`),
// so once set it fences the principal at the access gate AND the content paths AND
// the removal derivation (complete mediation).
// @ai-caution: [authz] Operator-only (`is_daemon_operator`). Open to any
// authenticated client, a shared daemon let anyone list every hosted KB id with
// its blocked keys, block another KB's owner, or unblock themselves.
pub(super) async fn handle_kb_block_unblock_principal(
    doc_store: &DocStore,
    session_id: u64,
    auth_principal: Option<&str>,
    method: &str,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if !is_daemon_operator(doc_store, auth_principal) {
        return not_operator(id);
    }
    let block = method == "kb/block_principal";
    let kb_id = match params["kb_id"].as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
            )
        }
    };
    // Accept `fingerprint` (the canonical name) or `principal` as an alias.
    let principal = match params["fingerprint"]
        .as_str()
        .or_else(|| params["principal"].as_str())
    {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params(
                    "fingerprint",
                    "missing 'fingerprint' field (the principal to block)".to_string(),
                ),
            )
        }
    };
    let result = if block {
        doc_store.add_kb_block(&kb_id, &principal).await
    } else {
        doc_store.remove_kb_block(&kb_id, &principal).await
    };
    match result {
        Ok(()) => {
            info!(
                session = session_id,
                operator = ?auth_principal,
                kb_id = %kb_id,
                principal = %principal,
                block,
                "kb local blocklist updated (ADR-039 A2; local-only, not propagated)"
            );
            JsonRpcResponse::success(
                id,
                serde_json::json!({
                    "kb_id": kb_id,
                    "fingerprint": principal,
                    "blocked": block,
                }),
            )
        }
        Err(e) => JsonRpcResponse::error(
            id,
            McpError::internal_fault(format!("blocklist update failed: {e}")),
        ),
    }
}

// ADR-039 A2 (#162): read this daemon's LOCAL blocklist. Read-only introspection
// for the operator's `*KB Sharing*` Blocked view — the ONLY way a client learns
// the local blocklist, since it is never in the synced `kbc:` collection. Returns
// `{ blocklist: { kb_id: [fingerprint, ...] } }`; with `kb_id` it scopes to one.
pub(super) async fn handle_kb_blocklist(
    doc_store: &DocStore,
    auth_principal: Option<&str>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if !is_daemon_operator(doc_store, auth_principal) {
        return not_operator(id);
    }
    let all = doc_store.all_kb_blocklists().await;
    let payload = match params["kb_id"].as_str() {
        Some(kb_id) => {
            let one = all.get(kb_id).cloned().unwrap_or_default();
            serde_json::json!({ "blocklist": { kb_id: one } })
        }
        None => serde_json::json!({ "blocklist": all }),
    };
    JsonRpcResponse::success(id, payload)
}

/// `kb/set_governance` or `kb/rename`: the owner-only settings the daemon
/// signs as the KB's owner (one dispatch arm for both).
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_owner_setting(
    rename: bool,
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let (d, b, s, p, t) = (
        doc_store,
        broadcaster,
        session_id,
        auth_principal,
        transport,
    );
    if rename {
        super::kb_rename::handle_kb_rename(d, b, s, p, t, id, params).await
    } else {
        handle_kb_set_governance(d, b, s, p, t, id, params).await
    }
}

// ADR-026 §A4: set the KB's governance rule (`single-owner` | `quorum:N`),
// recorded as an owner-signed `SetGovernance` op in the membership log so
// every peer derives the same rule. Genesis-owner-only: changing the rule is
// anchored to the trust root (`derive_governance` counts only the anchored
// owner's op), so a non-owner daemon — which can only join, never sign as the
// owner — is rejected with a clear error rather than a silent no-op.
pub(super) async fn handle_kb_set_governance(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let kb_id = match params["kb_id"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
            )
        }
    };
    let governance = match params["governance"]
        .as_str()
        .and_then(Governance::parse_spec)
    {
        Some(g) => g,
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params(
                    "governance",
                    "governance must be single-owner|quorum:N (N>=1)".to_string(),
                ),
            )
        }
    };
    let decision = kb_access(doc_store, &kb_id, auth_principal, KbOp::Manage, transport).await;
    if let Err(r) = require_allow(decision, || {
        format!("not authorized to manage KB '{kb_id}'")
    }) {
        return JsonRpcResponse::error(id, r.into());
    }
    let mut coll = match load_collection(doc_store, &kb_id).await {
        Ok(c) => c,
        Err(e) => return JsonRpcResponse::error(id, e.into()),
    };
    // Only the genesis owner's signature counts toward `derive_governance`;
    // reject up front so the caller never sees a false success.
    match doc_store.signer() {
        Some(s) if s.fingerprint() == coll.owner() && !coll.owner().is_empty() => {}
        _ => {
            return JsonRpcResponse::error(
                id,
                McpError::signer_unavailable(format!(
                    "only the owner of KB '{kb_id}' may set its governance"
                )),
            )
        }
    }
    // The signed append is this handler's ONLY effect — nothing else persists
    // the new governance. Swallowing its failure (audit #589.4) meant the RPC
    // reported success having changed nothing at all, so this one is fatal.
    let appended = append_signed_membership(
        doc_store,
        broadcaster,
        (session_id, Attribution::session(auth_principal, transport)),
        &kb_id,
        &mut coll,
        MembershipAction::SetGovernance,
        &governance.to_spec(),
        None,
        false,
        None,
    )
    .await;
    if let Some(e) = appended.failure() {
        return JsonRpcResponse::error(
            id,
            McpError::internal_fault(format!("governance for KB '{kb_id}' was NOT changed: {e}")),
        );
    }
    info!(session = session_id, kb_id = %kb_id, governance = %governance.to_spec(), "kb/set_governance");
    JsonRpcResponse::success(
        id,
        serde_json::json!({ "kb_id": kb_id, "governance": governance.to_spec() }),
    )
}

// ADR-026 §A4: strong-removal of a member, the m-of-n quorum co-sign
// primitive. Each current owner's daemon contributes one distinct-author
// `Revoke`; under `Quorum{m}` the member is removed once m distinct owners
// have co-signed (under `SingleOwner` a single owner's revoke suffices).
// Authorized at Manage (any current owner) — distinct from `kb/remove_member`
// (genesis-owner-only owned-KB housekeeping).
pub(super) async fn handle_kb_revoke(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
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
            )
        }
    };
    let member = match params["member"].as_str() {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::error(
                id,
                McpError::invalid_params("member", "missing 'member' field".to_string()),
            )
        }
    };
    let decision = kb_access(doc_store, &kb_id, auth_principal, KbOp::Manage, transport).await;
    if let Err(r) = require_allow(decision, || {
        format!("not authorized to manage KB '{kb_id}'")
    }) {
        return JsonRpcResponse::error(id, r.into());
    }
    let mut coll = match load_collection(doc_store, &kb_id).await {
        Ok(c) => c,
        Err(e) => return JsonRpcResponse::error(id, e.into()),
    };
    match append_signed_revoke(doc_store, broadcaster, who, &kb_id, &mut coll, &member).await {
        Ok(()) => {
            info!(session = session_id, kb_id = %kb_id, member = %member, "kb/revoke: signed co-removal appended");
            JsonRpcResponse::success(
                id,
                serde_json::json!({ "kb_id": kb_id, "member": member, "revoked": true }),
            )
        }
        Err(e) => JsonRpcResponse::error(id, e),
    }
}
