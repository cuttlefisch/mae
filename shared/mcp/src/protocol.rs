//! MCP (Model Context Protocol) JSON-RPC types.
//!
//! @ai-caution: [dispatch] Sync message types are handled by `sync_exec.rs`.
//! Awareness types (`AwarenessState`) are implemented in `shared/sync/src/awareness.rs`,
//! wired through `daemon/src/collab_handler/sync_methods.rs::handle_sync_awareness`.
//! The existing message types remain stable — sync methods are additive.

use serde::{Deserialize, Serialize};

/// MCP protocol version — latest version we advertise.
pub const PROTOCOL_VERSION: &str = "2025-11-25";

/// All protocol versions this server accepts from clients.
/// Per spec, if the client requests a version we support, we MUST echo it back.
pub const SUPPORTED_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Given a client-requested version, return the version to echo back.
/// If the client's version is in our supported list, echo it. Otherwise return our latest.
pub fn negotiate_version(client_version: &str) -> &'static str {
    for &v in SUPPORTED_VERSIONS {
        if v == client_version {
            return v;
        }
    }
    PROTOCOL_VERSION
}

/// JSON-RPC 2.0 request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

/// JSON-RPC 2.0 response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<McpError>,
}

impl JsonRpcResponse {
    pub fn success(id: serde_json::Value, result: serde_json::Value) -> Self {
        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: serde_json::Value, error: McpError) -> Self {
        JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// JSON-RPC error object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpError {
    pub code: i64,
    pub message: String,
    /// JSON-RPC's optional `data` member. When present it carries `kind`, a
    /// stable string a client branches on (never the message text). Boxed so
    /// an error stays small on the paths that return one by value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<serde_json::Value>>,
}

impl McpError {
    pub fn parse_error(message: String) -> Self {
        McpError {
            code: -32700,
            message,
            data: None,
        }
    }

    pub fn method_not_found(message: String) -> Self {
        McpError {
            code: -32601,
            message,
            data: None,
        }
    }

    pub fn invalid_request(message: String) -> Self {
        McpError {
            code: -32600,
            message,
            data: None,
        }
    }

    pub fn internal_error(message: String) -> Self {
        McpError {
            code: -32603,
            message,
            data: None,
        }
    }

    // Application-level error codes (MCP/JSON-RPC -32000 range)

    pub fn backpressure(message: String) -> Self {
        McpError {
            code: -32000,
            message,
            data: None,
        }
    }

    pub fn editor_busy(message: String) -> Self {
        McpError {
            code: -32001,
            message,
            data: None,
        }
    }

    pub fn tool_not_found(message: String) -> Self {
        McpError {
            code: -32002,
            message,
            data: None,
        }
    }

    pub fn invalid_session(message: String) -> Self {
        McpError {
            code: -32003,
            message,
            data: None,
        }
    }

    pub fn session_expired(message: String) -> Self {
        McpError {
            code: -32004,
            message,
            data: None,
        }
    }

    /// The requested KB id already belongs to a different owner (ADR-105 D5).
    ///
    /// A distinct code rather than a generic `invalid_request`, because the client
    /// must be able to *act* on it: an id that was minted but never confirmed is
    /// safe to discard and re-mint, and that recovery cannot be driven by
    /// string-matching an error message. See `KB_ID_OWNED_BY_ANOTHER`.
    pub fn kb_id_owned_by_another(message: String) -> Self {
        Self::kinded(
            KB_ID_OWNED_BY_ANOTHER,
            message,
            "kb_id_owned_by_another",
            serde_json::json!({}),
        )
    }
}

impl McpError {
    /// JSON-RPC's -32602: a parameter is missing, has the wrong type or is out
    /// of range. `data` is `{"kind": "invalid_params", "param": <name>}`, so a
    /// client learns which parameter without parsing the message.
    pub fn invalid_params(param: &str, message: String) -> Self {
        McpError {
            code: INVALID_PARAMS,
            message,
            data: Some(Box::new(serde_json::json!({
                "kind": "invalid_params",
                "param": param,
            }))),
        }
    }

    /// An update would grow a document past the daemon's size limit (ADR-109
    /// D6). Nothing was applied, logged or relayed. `data` is
    /// `{"kind": "quota_exceeded", "size": <bytes it would hold>, "limit": <bytes>}`.
    pub fn document_too_large(message: String, size: usize, limit: usize) -> Self {
        McpError {
            code: DOCUMENT_TOO_LARGE,
            message,
            data: Some(Box::new(serde_json::json!({
                "kind": "quota_exceeded",
                "size": size,
                "limit": limit,
            }))),
        }
    }
}

/// Refusal constructors for the daemon's KB surfaces: the collab listener's
/// `kb/*`, `sync/*` and `docs/*` methods and `kb/query.*`.
///
/// Each one fixes `data.kind` — the stable snake_case string a client branches
/// on — and the extra `data` fields that kind carries. A client must never parse
/// the message text; it is for humans and logs. The JSON-RPC code is the one
/// the refusal already carried before kinds existed (mostly `-32603`), kept so
/// a client keyed on codes sees no change. The table operators and client
/// authors read is in `docs/DAEMON_ADMIN.md` ("Error kinds"); [`ERROR_KINDS`]
/// lists every kind, and a daemon test holds that table to it.
impl McpError {
    /// The one place a kinded error is built: `extra` must be a JSON object
    /// and is merged next to `kind`.
    fn kinded(code: i64, message: String, kind: &str, extra: serde_json::Value) -> Self {
        let mut data = match extra {
            serde_json::Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        data.insert("kind".to_string(), serde_json::Value::from(kind));
        McpError {
            code,
            message,
            data: Some(Box::new(serde_json::Value::Object(data))),
        }
    }

    /// The caller is not a member of the KB. Also what a non-member gets for
    /// ANY question about the KB's content, so it never learns whether a node
    /// exists (see `node_not_in_kb`).
    pub fn not_member(message: String) -> Self {
        Self::kinded(-32603, message, "not_member", serde_json::json!({}))
    }

    /// The caller is a member, but its role does not permit the operation.
    /// `required` (`"editor"` or `"owner"`) when the gate knows it.
    pub fn role_forbidden(message: String, required: Option<&str>) -> Self {
        let extra = match required {
            Some(r) => serde_json::json!({ "required": r }),
            None => serde_json::json!({}),
        };
        Self::kinded(-32603, message, "role_forbidden", extra)
    }

    /// The KB is not shared over the transport the request arrived on
    /// (`"hub"` or `"p2p"`).
    pub fn transport_forbidden(message: String, transport: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "transport_forbidden",
            serde_json::json!({ "transport": transport }),
        )
    }

    /// A member restricted to live queries (ADR-067) asked to replicate the KB.
    pub fn replication_restricted(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "replication_restricted",
            serde_json::json!({}),
        )
    }

    /// No KB with this id is hosted here.
    pub fn kb_not_found(message: String) -> Self {
        Self::kinded(-32603, message, "kb_not_found", serde_json::json!({}))
    }

    /// The KB's collection document exists but could not be read or decoded.
    pub fn collection_unavailable(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "collection_unavailable",
            serde_json::json!({}),
        )
    }

    /// The caller may read the KB, and no usable type note in it declares
    /// `:MAP: in`, so it has no floors map (ADR-121 D16: never inferred from
    /// content). Only ever returned after the read gate passed. The code stays
    /// invalid-params, with `param: "kb_id"`, as the answer was before it had
    /// a kind of its own.
    pub fn no_map_type(message: String) -> Self {
        Self::kinded(
            INVALID_PARAMS,
            message,
            "no_map_type",
            serde_json::json!({ "param": "kb_id" }),
        )
    }

    /// The caller may read the KB, and the KB's manifest does not list this
    /// node. Only ever returned after the read gate passed.
    pub fn node_not_in_kb(message: String) -> Self {
        Self::kinded(-32603, message, "node_not_in_kb", serde_json::json!({}))
    }

    /// The caller may read the KB, the KB holds no node of this id, and two or
    /// more of its nodes hold it as an anchor (ADR-121 D10): it names none of
    /// them. `nodes` are the claimants, all in the KB the caller may read.
    pub fn ambiguous_anchor(message: String, nodes: &[String]) -> Self {
        Self::kinded(
            -32603,
            message,
            "ambiguous_anchor",
            serde_json::json!({ "nodes": nodes }),
        )
    }

    /// A write carries an op from a stale authorization epoch (ADR-023): adopt
    /// the authoritative state and re-author under `current_epoch`.
    /// `caller_epoch` is the epoch the op claimed, when the op names one (a
    /// signed content op does; a bare CRDT update does not).
    pub fn epoch_fenced(message: String, current_epoch: u64, caller_epoch: Option<u64>) -> Self {
        let mut extra = serde_json::json!({ "current_epoch": current_epoch });
        if let Some(e) = caller_epoch {
            extra["caller_epoch"] = serde_json::json!(e);
        }
        Self::kinded(-32603, message, "epoch_fenced", extra)
    }

    /// A signed op's signature, or the header binding it, does not verify.
    pub fn signature_invalid(message: String) -> Self {
        Self::kinded(-32603, message, "signature_invalid", serde_json::json!({}))
    }

    /// An unsigned content op on a path that requires signatures (the mesh,
    /// and the hub once `require_signed_content_ops` is on).
    pub fn signature_required(message: String) -> Self {
        Self::kinded(-32603, message, "signature_required", serde_json::json!({}))
    }

    /// A content write to a KB the operator made read-only (G1.2): its
    /// content changes only through its seed. Signed or not, by anyone.
    pub fn kb_read_only(message: String) -> Self {
        Self::kinded(-32603, message, "kb_read_only", serde_json::json!({}))
    }

    /// G3.3: a KB the daemon's operator withdrew. Answered only to a caller
    /// the access check let through; one it refuses gets its own refusal.
    pub fn kb_withdrawn(message: String) -> Self {
        Self::kinded(-32603, message, "kb_withdrawn", serde_json::json!({}))
    }

    /// A session sent a content op signed by another principal (ADR-036
    /// Amendment 1 F4): a session may send only ops it authored.
    pub fn not_author(message: String) -> Self {
        Self::kinded(-32603, message, "not_author", serde_json::json!({}))
    }

    /// A rebirth (ADR-107) that is not bound to an owner-signed `Rebirth` op.
    pub fn rebirth_unverified(message: String) -> Self {
        Self::kinded(-32603, message, "rebirth_unverified", serde_json::json!({}))
    }

    /// A KB document named on a path that cannot authorize one. Deliberately
    /// says nothing about whether the document exists.
    pub fn doc_unavailable(message: String) -> Self {
        Self::kinded(-32603, message, "doc_unavailable", serde_json::json!({}))
    }

    /// A KB node document whose address names a different KB from the
    /// request's `kb_id`. Every check on the request runs against `kb_id`, so
    /// the write is refused rather than authorized against the wrong KB.
    pub fn doc_kb_mismatch(message: String) -> Self {
        Self::kinded(-32603, message, "doc_kb_mismatch", serde_json::json!({}))
    }

    /// A daemon-local administrative method (the local blocklist) called by
    /// a principal that is not this daemon's operator.
    pub fn not_operator(message: String) -> Self {
        Self::kinded(-32603, message, "not_operator", serde_json::json!({}))
    }

    /// A document that must already exist does not.
    pub fn doc_not_found(message: String) -> Self {
        Self::kinded(-32603, message, "doc_not_found", serde_json::json!({}))
    }

    /// The caller's tenant is over its request quota or connection cap.
    pub fn tenant_quota_exceeded(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "tenant_quota_exceeded",
            serde_json::json!({}),
        )
    }

    /// A multiplexed session (ADR-099 B4) already holds its `max_open_docs`
    /// documents and this request names one it does not hold. Nothing ran.
    /// Close a document (or open a new session) before opening another.
    pub fn too_many_open_docs(message: String, limit: usize) -> Self {
        Self::kinded(
            -32603,
            message,
            "too_many_open_docs",
            serde_json::json!({ "limit": limit }),
        )
    }

    /// The sync WebSocket's refusals (ADR-099 Amendment 1). Most are HTTP
    /// refusals before the upgrade, whose body carries the same `kind`; they
    /// are built here so the kind strings have one home and one registry.
    /// This one: a credential presented in the URL's query string (B1).
    pub fn credential_in_url(message: String) -> Self {
        Self::kinded(-32600, message, "credential_in_url", serde_json::json!({}))
    }

    /// A y-protocols awareness update names a client id another session on
    /// the same document already owns (B5): a session speaks only for its own
    /// cursors.
    pub fn awareness_not_owned(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "awareness_not_owned",
            serde_json::json!({}),
        )
    }

    /// A principal already holds `limit` unused connect tickets (B1): use one
    /// or let it expire (30 s) before minting another.
    pub fn too_many_tickets(message: String, limit: usize) -> Self {
        Self::kinded(
            -32600,
            message,
            "too_many_tickets",
            serde_json::json!({ "limit": limit }),
        )
    }

    /// A connect ticket that is unknown, used, expired or misbound — one
    /// refusal for all of them (B1).
    pub fn ticket_invalid(message: String) -> Self {
        Self::kinded(-32600, message, "ticket_invalid", serde_json::json!({}))
    }

    /// A token from an issuer this route does not accept (B6).
    pub fn issuer_not_supported(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "issuer_not_supported",
            serde_json::json!({}),
        )
    }

    /// A renewal token that does not validate (B3).
    pub fn invalid_token(message: String) -> Self {
        Self::kinded(-32600, message, "invalid_token", serde_json::json!({}))
    }

    /// No protocol version in common at the upgrade (B2).
    pub fn protocol_unsupported(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "protocol_unsupported",
            serde_json::json!({}),
        )
    }

    /// A handshake `Origin` outside the allowlist (B1).
    pub fn origin_not_allowed(message: String) -> Self {
        Self::kinded(-32600, message, "origin_not_allowed", serde_json::json!({}))
    }

    /// One update is larger than `[collab.sync] max_update_size_bytes`.
    /// Distinct from `quota_exceeded`, which is about the document it would grow.
    /// A node update would leave a known field of the node document with the
    /// wrong type (`mae_sync` node field types). Nothing was applied.
    pub fn invalid_field(field: &str, message: String) -> Self {
        Self::kinded(
            -32602,
            message,
            "invalid_field",
            serde_json::json!({ "field": field }),
        )
    }

    pub fn update_too_large(message: String, size: usize, limit: usize) -> Self {
        Self::kinded(
            -32603,
            message,
            "update_too_large",
            serde_json::json!({ "size": size, "limit": limit }),
        )
    }

    /// A request's framed length is over the session's request cap. The
    /// framing cannot resume past an unread body, so the session ends right
    /// after this answer; its `id` is `null` because the request was never
    /// read. Send the same content in smaller requests (`kb/share` takes node
    /// batches, ADR-022 Amendment 1).
    pub fn request_too_large(message: String, size: usize, limit: usize) -> Self {
        Self::kinded(
            -32600,
            message,
            "request_too_large",
            serde_json::json!({ "size": size, "limit": limit }),
        )
    }

    /// `kb/remove_member` named the KB's owner.
    pub fn cannot_remove_owner(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "cannot_remove_owner",
            serde_json::json!({}),
        )
    }

    /// This daemon cannot author the signed membership op the request needs:
    /// it has no signing identity, its identity is not the KB's owner, or the
    /// KB has no signed log to append to.
    pub fn signer_unavailable(message: String) -> Self {
        Self::kinded(-32603, message, "signer_unavailable", serde_json::json!({}))
    }

    /// `kb/revoke` named someone who is not a current member.
    pub fn subject_not_member(message: String) -> Self {
        Self::kinded(-32603, message, "subject_not_member", serde_json::json!({}))
    }

    /// The method needs an authenticated principal and the connection has none.
    pub fn not_authenticated(message: String) -> Self {
        Self::kinded(-32603, message, "not_authenticated", serde_json::json!({}))
    }

    /// `kb/query.self_token` on a daemon that does not issue tokens.
    pub fn self_issue_disabled(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "self_issue_disabled",
            serde_json::json!({}),
        )
    }

    /// An E2E KB with no signed content anchor, so nothing can be verified
    /// against it.
    pub fn no_content_anchor(message: String) -> Self {
        Self::kinded(-32603, message, "no_content_anchor", serde_json::json!({}))
    }

    /// The HTTPS listener does not serve `kb/query.*` on this daemon (turned
    /// off, or there is no document store to serve it from).
    pub fn kb_query_unavailable(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "kb_query_unavailable",
            serde_json::json!({}),
        )
    }

    /// A server-side operation the daemon cannot perform on an E2E KB,
    /// because it holds no key.
    pub fn e2e_unsupported(message: String) -> Self {
        Self::kinded(-32600, message, "e2e_unsupported", serde_json::json!({}))
    }

    /// A KB cannot be switched to E2E while its version history holds
    /// plaintext content: the switch would leave that plaintext readable on a
    /// daemon that must hold none (ADR-116 Amendment 1, ADR-037).
    pub fn history_holds_plaintext(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "history_holds_plaintext",
            serde_json::json!({}),
        )
    }

    /// An external token carrying none of the groups `oauth.allowed_groups` names
    /// (ADR-098 D4). Checked before the binding is looked up.
    pub fn group_required(message: String) -> Self {
        Self::kinded(-32600, message, "group_required", serde_json::json!({}))
    }

    /// A binding challenge that is unknown, already presented or expired — one
    /// refusal for all three (ADR-098 Amendment 1, C2).
    pub fn challenge_invalid(message: String) -> Self {
        Self::kinded(-32600, message, "challenge_invalid", serde_json::json!({}))
    }

    /// A binding challenge presented by a token of another subject or issuer,
    /// or issued for another audience (C2).
    pub fn challenge_mismatch(message: String) -> Self {
        Self::kinded(-32600, message, "challenge_mismatch", serde_json::json!({}))
    }

    /// The key's fingerprint is not the one challenged, or the signature over
    /// the challenge does not verify (C2).
    pub fn proof_invalid(message: String) -> Self {
        Self::kinded(-32600, message, "proof_invalid", serde_json::json!({}))
    }

    /// The subject, or the fingerprint, is already bound; replacing a binding
    /// takes an explicit unbind by the administrator first (C2). `field` is
    /// `"subject"` or `"fingerprint"`.
    pub fn binding_conflict(message: String, field: &str) -> Self {
        Self::kinded(
            -32600,
            message,
            "binding_conflict",
            serde_json::json!({ "field": field }),
        )
    }

    /// A subject already holds `limit` unused binding challenges (C2).
    pub fn too_many_challenges(message: String, limit: usize) -> Self {
        Self::kinded(
            -32600,
            message,
            "too_many_challenges",
            serde_json::json!({ "limit": limit }),
        )
    }

    /// An identity-provider token whose `(iss, sub)` is bound to no member key,
    /// presented to the sync socket (ADR-099 Amendment 2, E1). It is refused,
    /// never admitted as its raw subject (ADR-098 Amendment 1, C1).
    pub fn identity_not_bound(message: String) -> Self {
        Self::kinded(-32600, message, "identity_not_bound", serde_json::json!({}))
    }

    /// ADR-115: this KB holds no blob at that address (never uploaded, or
    /// collected). Only a caller who may read the KB is told this; anyone else
    /// gets `not_member` whether or not the blob exists.
    pub fn blob_missing(message: String) -> Self {
        Self::kinded(-32600, message, "blob_missing", serde_json::json!({}))
    }

    /// ADR-115 D3: the upload's `Content-Digest` does not match the bytes
    /// that arrived. Nothing was stored.
    pub fn blob_hash_mismatch(message: String) -> Self {
        Self::kinded(-32600, message, "blob_hash_mismatch", serde_json::json!({}))
    }

    /// ADR-115 D3a: an image whose declared size is over the pixel limit, or
    /// an animation over its frame or pixel budget. Refused before decoding.
    pub fn attachment_too_many_pixels(message: String, limit: u64) -> Self {
        Self::kinded(
            -32600,
            message,
            "attachment_too_many_pixels",
            serde_json::json!({ "limit": limit }),
        )
    }

    /// ADR-115 D3a: an image that is malformed or fails to decode within its
    /// limits.
    pub fn attachment_undecodable(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "attachment_undecodable",
            serde_json::json!({}),
        )
    }

    /// ADR-115 D3a: a type the daemon recognises but cannot process (AVIF).
    pub fn attachment_unsupported(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "attachment_unsupported",
            serde_json::json!({}),
        )
    }

    /// ADR-115 D3: an upload's body stalled past the idle timeout, or did not
    /// finish inside the upload deadline. Nothing was stored or charged.
    pub fn upload_timeout(message: String) -> Self {
        Self::kinded(-32600, message, "upload_timeout", serde_json::json!({}))
    }

    /// ADR-115 D3a: no image worker was free in time, or the caller's tenant
    /// already has its share of uploads waiting or processing. Nothing was
    /// stored or charged; retry after `retry_after_secs`.
    pub fn attachment_busy(message: String, retry_after_secs: u64) -> Self {
        Self::kinded(
            -32603,
            message,
            "attachment_busy",
            serde_json::json!({ "retry_after_secs": retry_after_secs }),
        )
    }

    /// A reader of a review-enabled KB asked for what only an editor sees:
    /// the working copy, a draft, a document's sync, its history (ADR-113
    /// Amendment 5). The same answer whatever the address, so it reveals
    /// nothing about what exists.
    pub fn published_view_only(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "published_view_only",
            serde_json::json!({ "required": "editor" }),
        )
    }

    /// Publication review is off for this KB (ADR-113 D3).
    pub fn review_not_enabled(message: String) -> Self {
        Self::kinded(-32603, message, "review_not_enabled", serde_json::json!({}))
    }

    /// A review request named a version the node's working copy no longer has
    /// (ADR-113 D2). `current` is the version it has now.
    pub fn stale_version(message: String, node_id: &str, current: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "stale_version",
            serde_json::json!({ "node_id": node_id, "current": current }),
        )
    }

    /// A review act against a state ADR-113 E1's table does not allow from.
    /// `reason` is set for the delete guard (E7).
    pub fn invalid_transition(
        message: String,
        from: &str,
        act: &str,
        reason: Option<&str>,
    ) -> Self {
        let mut extra = serde_json::json!({ "from": from, "act": act });
        if let Some(r) = reason {
            extra["reason"] = serde_json::Value::from(r);
        }
        Self::kinded(-32603, message, "invalid_transition", extra)
    }

    /// The caller may not perform an approver's act on this revision or
    /// request (ADR-113 D3, B3): not on the KB's approver list.
    pub fn not_approver(message: String) -> Self {
        Self::kinded(-32603, message, "not_approver", serde_json::json!({}))
    }

    /// A review request this KB does not hold (ADR-113 D8).
    pub fn unknown_request(message: String) -> Self {
        Self::kinded(-32603, message, "unknown_request", serde_json::json!({}))
    }

    /// A revision this KB does not hold (ADR-113 E9).
    pub fn unknown_revision(message: String) -> Self {
        Self::kinded(-32603, message, "unknown_revision", serde_json::json!({}))
    }

    /// A document code that names nothing in this KB, or names a document
    /// the caller may not see: the same answer for both (`kb/review.by_code`).
    pub fn unknown_code(message: String) -> Self {
        Self::kinded(-32603, message, "unknown_code", serde_json::json!({}))
    }

    /// ADR-125: the node is in the bin. `undo_until` is given to a writer
    /// refused a restore (D4), absent on a refused edit (D3).
    pub fn in_bin(message: String, deleted_at: u64, undo_until: Option<u64>) -> Self {
        let mut extra = serde_json::json!({ "deleted_at": deleted_at });
        if let Some(u) = undo_until {
            extra["undo_until"] = serde_json::json!(u);
        }
        Self::kinded(-32603, message, "in_bin", extra)
    }

    /// ADR-125 D5: the node is not in the bin (a purge or a bin read of a
    /// node that is listed, or unknown).
    pub fn not_in_bin(message: String) -> Self {
        Self::kinded(-32603, message, "not_in_bin", serde_json::json!({}))
    }

    /// ADR-125 D5: the node's retention period runs until `purgeable_after`
    /// (unix seconds); the owner may purge it from then on.
    pub fn retention_not_elapsed(message: String, purgeable_after: u64) -> Self {
        Self::kinded(
            -32603,
            message,
            "retention_not_elapsed",
            serde_json::json!({ "purgeable_after": purgeable_after }),
        )
    }

    /// ADR-125 Amendment 2: the node was purged at `purged_at` (unix seconds).
    /// Its id is never written again by a member: a client holding the old
    /// document drops it, since no restore can follow.
    pub fn purged(message: String, purged_at: u64) -> Self {
        Self::kinded(
            -32603,
            message,
            "purged",
            serde_json::json!({ "purged_at": purged_at }),
        )
    }

    /// ADR-125 Amendment 3: a KB whose bin, or whose purge record, holds a
    /// plaintext title cannot switch to end-to-end encryption. The message
    /// says which, and what the owner can do.
    pub fn bin_holds_plaintext(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "bin_holds_plaintext",
            serde_json::json!({}),
        )
    }

    /// A node holding a publication-review revision is never deleted, only
    /// derogated (ADR-113 E7): `invalid_transition` with act `delete`, reason
    /// `has_revisions`, on every delete path. A second constructor of an
    /// existing kind, so not in `every_kinded_error`.
    pub fn node_has_revisions(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "invalid_transition",
            serde_json::json!({ "act": "delete", "reason": "has_revisions" }),
        )
    }

    /// A KB cannot be switched to E2E while it holds publication-review
    /// revisions: their frozen sources are plaintext and are never deleted
    /// (ADR-113 D1, E7; O17).
    pub fn revisions_hold_plaintext(message: String) -> Self {
        Self::kinded(
            -32600,
            message,
            "revisions_hold_plaintext",
            serde_json::json!({}),
        )
    }

    /// A document code already assigned to another node (ADR-113 D2).
    pub fn doc_code_taken(message: String, holder: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "doc_code_taken",
            serde_json::json!({ "holder": holder }),
        )
    }

    /// A member named as a review performer is not bound as a person
    /// (ADR-113 E11, ADR-117 D8).
    pub fn performer_not_person(message: String, member: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "performer_not_person",
            serde_json::json!({ "member": member }),
        )
    }

    /// A KB this daemon owns names performers by directory group only: a named
    /// member on any of its lists is refused (ADR-113 Amendment 6, by group).
    pub fn group_performer_required(message: String, list: &str, member: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "group_performer_required",
            serde_json::json!({ "list": list, "member": member }),
        )
    }

    /// A revision's value is not in the KB's approved vocabulary, or no
    /// vocabulary is approved (ADR-113 C11, Amendment 7): `field` names the
    /// property, `value` what the node holds.
    pub fn vocabulary_violation(message: String, node_id: &str, field: &str, value: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "vocabulary_violation",
            serde_json::json!({ "node_id": node_id, "field": field, "value": value }),
        )
    }

    /// A revision's node has no classification value, and the KB requires one
    /// (ADR-113 Amendment 7, `classification_required`).
    pub fn classification_missing(message: String, node_id: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "classification_missing",
            serde_json::json!({ "node_id": node_id }),
        )
    }

    /// The caller is not on the KB's reviewer list (ADR-113 D3).
    pub fn not_reviewer(message: String) -> Self {
        Self::kinded(-32603, message, "not_reviewer", serde_json::json!({}))
    }

    /// The caller is an author of the revision (ADR-113 D3). The soft block:
    /// `acknowledgeable` says the same call with the acknowledgement and an
    /// `override_reason` passes it.
    pub fn author_cannot_approve(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "author_cannot_approve",
            serde_json::json!({ "acknowledgeable": true }),
        )
    }

    /// The revision's authors cannot be established (ADR-113 A3); a soft
    /// block, as [`McpError::author_cannot_approve`].
    pub fn authors_unknown(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "authors_unknown",
            serde_json::json!({ "acknowledgeable": true }),
        )
    }

    /// The KB's `forbid_self_approval` policy (ADR-124 D5): the hard refusal,
    /// for an author and for authors that cannot be established, which no
    /// acknowledgement lifts. It keeps the kind `author_cannot_approve`, so a
    /// client that knows only the kind still works. A second constructor of an
    /// existing kind, so not in `every_kinded_error`.
    pub fn self_approval_forbidden(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "author_cannot_approve",
            serde_json::json!({ "acknowledgeable": false, "policy": "forbid_self_approval" }),
        )
    }

    /// The presenting key was revoked when its binding was removed (ADR-098
    /// Amendment 5): refused on every route and session until the daemon's
    /// operator unrevokes it.
    pub fn key_revoked(message: String) -> Self {
        Self::kinded(-32603, message, "key_revoked", serde_json::json!({}))
    }

    /// The caller is not a person; an agent never acts (ADR-113 D3, C3).
    pub fn agent_forbidden(message: String) -> Self {
        Self::kinded(-32603, message, "agent_forbidden", serde_json::json!({}))
    }

    /// The act needs a second factor and the operator has configured no
    /// accepted `amr` value, so no sign-in can have one (ADR-113 E8).
    pub fn second_factor_unconfigured(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "second_factor_unconfigured",
            serde_json::json!({}),
        )
    }

    /// The caller's sign-in shows none of the accepted second factors
    /// (ADR-113 B7, E8): `accepted_amr` is what would satisfy it.
    pub fn mfa_required(message: String, accepted_amr: Vec<String>) -> Self {
        Self::kinded(
            -32603,
            message,
            "mfa_required",
            serde_json::json!({ "accepted_amr": accepted_amr }),
        )
    }

    /// The caller signed in longer ago than `max_age` seconds, or the token
    /// says nothing of when (ADR-113 C4, E8): sign in again and retry.
    pub fn reauthentication_required(
        message: String,
        max_age: u64,
        auth_time: Option<u64>,
    ) -> Self {
        let mut data = serde_json::json!({ "max_age": max_age });
        if let Some(t) = auth_time {
            data["auth_time"] = serde_json::json!(t);
        }
        Self::kinded(-32603, message, "reauthentication_required", data)
    }

    /// A set cannot enter into force until every member is approved
    /// (ADR-113 D4).
    pub fn set_incomplete(message: String, missing: Vec<String>) -> Self {
        Self::kinded(
            -32603,
            message,
            "set_incomplete",
            serde_json::json!({ "missing": missing }),
        )
    }

    /// Under `approval_record: signed_pdf`, entry into force waits for every
    /// member's signed PDF (ADR-113 E3, O19).
    pub fn signed_pdf_required(message: String, missing: Vec<String>) -> Self {
        Self::kinded(
            -32603,
            message,
            "signed_pdf_required",
            serde_json::json!({ "missing": missing }),
        )
    }

    /// ADR-113 D6: the source a rendered PDF declares is not the revision's
    /// frozen source (`expected`).
    pub fn source_mismatch(message: String, expected: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "source_mismatch",
            serde_json::json!({ "expected": expected }),
        )
    }

    /// ADR-113 B1: the revision already holds a current attachment of this
    /// kind, with other bytes (`current`). A wrong one is annulled first.
    pub fn attachment_exists(message: String, current: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "attachment_exists",
            serde_json::json!({ "current": current }),
        )
    }

    /// ADR-113 B2: a revision attachment must be a PDF (`application/pdf`,
    /// bytes starting `%PDF-`).
    pub fn attachment_type(message: String) -> Self {
        Self::kinded(-32603, message, "attachment_type", serde_json::json!({}))
    }

    /// ADR-113 B7: the KB requires an approval to name the revision's
    /// current rendered PDF, and it has none.
    pub fn rendered_pdf_required(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "rendered_pdf_required",
            serde_json::json!({}),
        )
    }

    /// ADR-113 B7: the approval named another rendered PDF than the
    /// revision's current one (`current`).
    pub fn rendered_pdf_mismatch(message: String, current: &str) -> Self {
        Self::kinded(
            -32603,
            message,
            "rendered_pdf_mismatch",
            serde_json::json!({ "current": current }),
        )
    }

    /// A blob route on a daemon whose attachments are off
    /// (`oauth.attachments_enabled = false`). A daemon-wide setting, nothing
    /// about any KB (#1029).
    pub fn attachments_disabled(message: String) -> Self {
        Self::kinded(
            -32601,
            message,
            "attachments_disabled",
            serde_json::json!({}),
        )
    }

    /// The daemon failed (storage, decode, persistence). Not a decision about
    /// the caller; retrying may succeed.
    /// ADR-120 D5: the activity record could not take the request's event in
    /// time, so nothing of its answer is sent. Retry after `Retry-After`.
    pub fn activity_record_unavailable(message: String) -> Self {
        Self::kinded(
            -32603,
            message,
            "activity_record_unavailable",
            serde_json::json!({}),
        )
    }

    pub fn internal_fault(message: String) -> Self {
        Self::kinded(-32603, message, "internal", serde_json::json!({}))
    }
}

/// Every `data.kind` the daemon's KB surfaces return. Documented in
/// `docs/DAEMON_ADMIN.md`; a daemon test fails if that table and this list
/// disagree.
pub const ERROR_KINDS: &[&str] = &[
    "invalid_params",
    "quota_exceeded",
    "kb_id_owned_by_another",
    "not_member",
    "role_forbidden",
    "transport_forbidden",
    "replication_restricted",
    "kb_not_found",
    "collection_unavailable",
    "node_not_in_kb",
    "ambiguous_anchor",
    "epoch_fenced",
    "signature_invalid",
    "signature_required",
    "kb_read_only",
    "kb_withdrawn",
    "not_author",
    "rebirth_unverified",
    "doc_unavailable",
    "doc_kb_mismatch",
    "doc_not_found",
    "tenant_quota_exceeded",
    "too_many_open_docs",
    "credential_in_url",
    "awareness_not_owned",
    "too_many_tickets",
    "ticket_invalid",
    "issuer_not_supported",
    "invalid_token",
    "protocol_unsupported",
    "origin_not_allowed",
    "update_too_large",
    "request_too_large",
    "invalid_field",
    "cannot_remove_owner",
    "signer_unavailable",
    "subject_not_member",
    "not_authenticated",
    "not_operator",
    "self_issue_disabled",
    "no_content_anchor",
    "kb_query_unavailable",
    "e2e_unsupported",
    "history_holds_plaintext",
    "group_required",
    "challenge_invalid",
    "challenge_mismatch",
    "proof_invalid",
    "binding_conflict",
    "too_many_challenges",
    "identity_not_bound",
    "blob_missing",
    "blob_hash_mismatch",
    "attachment_too_many_pixels",
    "attachment_undecodable",
    "attachment_unsupported",
    "upload_timeout",
    "attachment_busy",
    "review_not_enabled",
    "published_view_only",
    "stale_version",
    "invalid_transition",
    "not_approver",
    "unknown_request",
    "unknown_revision",
    "unknown_code",
    "revisions_hold_plaintext",
    "doc_code_taken",
    "performer_not_person",
    "group_performer_required",
    "vocabulary_violation",
    "classification_missing",
    "not_reviewer",
    "author_cannot_approve",
    "authors_unknown",
    "agent_forbidden",
    "key_revoked",
    "set_incomplete",
    "signed_pdf_required",
    "activity_record_unavailable",
    "source_mismatch",
    "attachment_exists",
    "attachment_type",
    "rendered_pdf_required",
    "rendered_pdf_mismatch",
    "attachments_disabled",
    "internal",
    "in_bin",
    "not_in_bin",
    "retention_not_elapsed",
    "purged",
    "bin_holds_plaintext",
];

/// JSON-RPC 2.0's "Invalid params". See [`McpError::invalid_params`].
pub const INVALID_PARAMS: i64 = -32602;

/// An update was refused: it would grow a document past the daemon's size
/// limit (ADR-109 D6). See [`McpError::document_too_large`].
pub const DOCUMENT_TOO_LARGE: i64 = -32006;

/// `kb/share` refused: the id already belongs to a different owner (ADR-105 D5).
///
/// Named so both sides reference one constant — the daemon raises it and the
/// editor branches on it to decide whether re-minting is safe. A magic number
/// duplicated at those two sites is precisely the kind of drift that turns a
/// recovery path into a silent no-op.
pub const KB_ID_OWNED_BY_ANOTHER: i64 = -32005;

/// MCP initialize result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: String,
    pub capabilities: ServerCapabilities,
    pub server_info: serde_json::Value,
    /// Optional server→client guidance surfaced to the model by compliant
    /// clients (part of the MCP spec's `initialize` response; previously
    /// unimplemented here — structurally absent, not just unset). Caller-
    /// supplied (e.g. `McpServer::with_instructions`) since this crate is
    /// intentionally transport-generic with no KB/editor knowledge of its
    /// own — see `mae_ai::guidance` for the content this typically carries
    /// (a designated guidance KB + registered KB names).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

/// Server capabilities declaration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerCapabilities {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<serde_json::Value>,
}

/// Tool definition for MCP tools/list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    /// The tool's permission tier ("ReadOnly"/"Write"/"Shell"/"Privileged"),
    /// as a plain string so this crate doesn't need to depend on `mae-ai`'s
    /// `PermissionTier` type. `None` for a tool with no declared tier
    /// (callers should treat that the same as an unknown/untiered tool, not
    /// as evidence it's safe). Added after a real incident: without this,
    /// `tools/list` transmitted no tier information at all, so every
    /// external client (`mae-agent` included) silently treated every tool as
    /// the default `Write` tier regardless of its real tier -- meaning a
    /// Shell-tier tool like `shell_exec` was never distinguishable from a
    /// Write-tier one by any client-side permission gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
    /// Standard MCP tool annotations (readOnlyHint et al.), which clients
    /// like VS Code's Copilot agent mode use to skip the confirmation
    /// dialog on safe reads. `None` when the caller has no declared
    /// permission tier for this tool to derive annotations from (ADR-050 D2
    /// -- callers must derive these mechanically from `PermissionTier`, never
    /// hand-author them per tool, to avoid drift across 700+ tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<ToolAnnotations>,
}

/// MCP-standard tool annotations (see the MCP tool-annotations spec).
/// `title` is a display-friendly name distinct from `ToolInfo::name`; the
/// three `*_hint` fields are advisory hints, not security guarantees --
/// server-side enforcement (`PermissionPolicy`/`kb_access`) is the actual
/// boundary regardless of what a client does with these hints (see ADR-051).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// True if the tool never mutates editor/KB/filesystem state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    /// True if the tool may perform a destructive update (irreversible or
    /// hard to undo). Only meaningful when `read_only_hint` is false/absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    /// True if calling the tool repeatedly with the same arguments has no
    /// additional effect beyond the first call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    /// True if the tool interacts with entities *outside* MAE and the user's
    /// own machine state (the open internet, an arbitrary shell, a remote
    /// service); false if it provably touches only local, in-process or
    /// local-process state. Per the MCP spec the default when absent is
    /// `true` (assume open world), so `None` leaves the client on that
    /// conservative default rather than asserting a closed world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

/// Result of a tool call.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallResult {
    pub content: Vec<ContentItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

/// A content item in a tool result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentItem {
    #[serde(rename = "type")]
    pub content_type: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `data` is new on the wire: absent when unset (an old client sees
    /// exactly what it saw before), and an error without it still parses.
    #[test]
    fn error_data_is_optional_on_the_wire() {
        let plain = serde_json::to_value(McpError::internal_error("x".into())).unwrap();
        assert_eq!(plain, serde_json::json!({"code": -32603, "message": "x"}));
        let old: McpError = serde_json::from_str(r#"{"code":-32603,"message":"x"}"#).unwrap();
        assert!(old.data.is_none());

        let refused =
            serde_json::to_value(McpError::document_too_large("big".into(), 11, 10)).unwrap();
        assert_eq!(refused["code"], DOCUMENT_TOO_LARGE);
        assert_eq!(refused["data"]["kind"], "quota_exceeded");
        assert_eq!(
            (
                refused["data"]["size"].as_u64(),
                refused["data"]["limit"].as_u64()
            ),
            (Some(11), Some(10))
        );
    }

    /// Every kinded constructor, so the test below can hold [`ERROR_KINDS`]
    /// to what is actually produced — in both directions.
    fn every_kinded_error() -> Vec<McpError> {
        let m = || "m".to_string();
        vec![
            McpError::invalid_params("p", m()),
            McpError::document_too_large(m(), 2, 1),
            McpError::kb_id_owned_by_another(m()),
            McpError::not_member(m()),
            McpError::role_forbidden(m(), Some("editor")),
            McpError::transport_forbidden(m(), "p2p"),
            McpError::replication_restricted(m()),
            McpError::kb_not_found(m()),
            McpError::collection_unavailable(m()),
            McpError::node_not_in_kb(m()),
            McpError::ambiguous_anchor(m(), &["n1".to_string(), "n2".to_string()]),
            McpError::epoch_fenced(m(), 9, Some(3)),
            McpError::signature_invalid(m()),
            McpError::signature_required(m()),
            McpError::kb_read_only(m()),
            McpError::kb_withdrawn(m()),
            McpError::not_author(m()),
            McpError::rebirth_unverified(m()),
            McpError::doc_unavailable(m()),
            McpError::doc_kb_mismatch(m()),
            McpError::doc_not_found(m()),
            McpError::tenant_quota_exceeded(m()),
            McpError::too_many_open_docs(m(), 1),
            McpError::credential_in_url(m()),
            McpError::awareness_not_owned(m()),
            McpError::too_many_tickets(m(), 8),
            McpError::ticket_invalid(m()),
            McpError::issuer_not_supported(m()),
            McpError::invalid_token(m()),
            McpError::protocol_unsupported(m()),
            McpError::origin_not_allowed(m()),
            McpError::update_too_large(m(), 2, 1),
            McpError::request_too_large(m(), 2, 1),
            McpError::invalid_field("title", m()),
            McpError::cannot_remove_owner(m()),
            McpError::signer_unavailable(m()),
            McpError::subject_not_member(m()),
            McpError::not_authenticated(m()),
            McpError::not_operator(m()),
            McpError::self_issue_disabled(m()),
            McpError::no_content_anchor(m()),
            McpError::kb_query_unavailable(m()),
            McpError::e2e_unsupported(m()),
            McpError::history_holds_plaintext(m()),
            McpError::group_required(m()),
            McpError::challenge_invalid(m()),
            McpError::challenge_mismatch(m()),
            McpError::proof_invalid(m()),
            McpError::binding_conflict(m(), "subject"),
            McpError::too_many_challenges(m(), 4),
            McpError::identity_not_bound(m()),
            McpError::blob_missing(m()),
            McpError::blob_hash_mismatch(m()),
            McpError::attachment_too_many_pixels(m(), 1),
            McpError::attachment_undecodable(m()),
            McpError::attachment_unsupported(m()),
            McpError::upload_timeout(m()),
            McpError::attachment_busy(m(), 10),
        ]
        .into_iter()
        .chain(review_kinded_errors())
        .chain(bin_kinded_errors())
        .collect()
    }

    /// ADR-113's kinds, in `ERROR_KINDS` order, from `review_not_enabled` on.
    fn review_kinded_errors() -> Vec<McpError> {
        let m = || "m".to_string();
        vec![
            McpError::review_not_enabled(m()),
            McpError::published_view_only(m()),
            McpError::stale_version(m(), "n", "v"),
            McpError::invalid_transition(m(), "in_force", "withdraw", None),
            McpError::not_approver(m()),
            McpError::unknown_request(m()),
            McpError::unknown_revision(m()),
            McpError::unknown_code(m()),
            McpError::revisions_hold_plaintext(m()),
            McpError::doc_code_taken(m(), "n"),
            McpError::performer_not_person(m(), "SHA256:x"),
            McpError::group_performer_required(m(), "approvers", "SHA256:x"),
            McpError::vocabulary_violation(m(), "n", "classification", "secret"),
            McpError::classification_missing(m(), "n"),
            McpError::not_reviewer(m()),
            McpError::author_cannot_approve(m()),
            McpError::authors_unknown(m()),
            McpError::agent_forbidden(m()),
            McpError::key_revoked(m()),
            McpError::set_incomplete(m(), vec!["r".into()]),
            McpError::signed_pdf_required(m(), vec!["r".into()]),
            McpError::activity_record_unavailable(m()),
            McpError::source_mismatch(m(), "s"),
            McpError::attachment_exists(m(), "c"),
            McpError::attachment_type(m()),
            McpError::rendered_pdf_required(m()),
            McpError::rendered_pdf_mismatch(m(), "c"),
            McpError::attachments_disabled(m()),
            McpError::internal_fault(m()),
        ]
    }

    /// ADR-125's kinds, in `ERROR_KINDS` order, after ADR-113's.
    fn bin_kinded_errors() -> Vec<McpError> {
        let m = || "m".to_string();
        vec![
            McpError::in_bin(m(), 1, Some(2)),
            McpError::not_in_bin(m()),
            McpError::retention_not_elapsed(m(), 3),
            McpError::purged(m(), 4),
            McpError::bin_holds_plaintext(m()),
        ]
    }

    #[test]
    fn error_kinds_are_exactly_the_kinds_the_constructors_produce() {
        let produced: Vec<String> = every_kinded_error()
            .iter()
            .map(|e| {
                let data = e.data.as_deref().expect("a kinded error carries data");
                data["kind"].as_str().expect("kind is a string").to_string()
            })
            .collect();
        let listed: Vec<String> = ERROR_KINDS.iter().map(|k| k.to_string()).collect();
        assert_eq!(
            produced, listed,
            "ERROR_KINDS must list every constructor, in order"
        );
        let unique: std::collections::BTreeSet<_> = listed.iter().collect();
        assert_eq!(unique.len(), listed.len(), "a kind is listed twice");
        for k in ERROR_KINDS {
            assert!(
                k.starts_with(|c: char| c.is_ascii_lowercase())
                    && k.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{k} is not snake_case"
            );
        }
    }

    /// Extra fields ride next to `kind`, and an unknown caller epoch is absent
    /// rather than a misleading `null` or `0`.
    #[test]
    fn kinded_errors_carry_their_extra_fields() {
        let fenced = McpError::epoch_fenced("f".into(), 7, None);
        let d = fenced.data.as_deref().unwrap();
        assert_eq!(d["current_epoch"], 7);
        assert!(d.get("caller_epoch").is_none(), "{d}");
        let fenced = McpError::epoch_fenced("f".into(), 7, Some(2));
        assert_eq!(fenced.data.as_deref().unwrap()["caller_epoch"], 2);

        let role = McpError::role_forbidden("r".into(), None);
        assert!(role.data.as_deref().unwrap().get("required").is_none());
        let owned = McpError::kb_id_owned_by_another("o".into());
        assert_eq!(
            owned.code, KB_ID_OWNED_BY_ANOTHER,
            "the code is what the editor keys on"
        );
        assert_eq!(owned.message, "o");
    }

    #[test]
    fn test_serialize_initialize_result() {
        let result = InitializeResult {
            protocol_version: PROTOCOL_VERSION.to_string(),
            capabilities: ServerCapabilities {
                tools: Some(serde_json::json!({})),
            },
            server_info: serde_json::json!({
                "name": "mae-editor",
                "version": "0.3.0",
            }),
            instructions: None,
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("protocolVersion"));
        assert!(json.contains("2025-11-25"));
    }

    #[test]
    fn initialize_result_omits_instructions_field_when_none() {
        // Backward compat: older clients parsing this response must see no
        // instructions field at all when unset, not `"instructions":null`.
        let result = InitializeResult {
            protocol_version: PROTOCOL_VERSION.to_string(),
            capabilities: ServerCapabilities { tools: None },
            server_info: serde_json::json!({}),
            instructions: None,
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(!json.contains("instructions"));
    }

    #[test]
    fn initialize_result_round_trips_instructions_when_present() {
        let result = InitializeResult {
            protocol_version: PROTOCOL_VERSION.to_string(),
            capabilities: ServerCapabilities { tools: None },
            server_info: serde_json::json!({}),
            instructions: Some("Consult KB 'dev-practices' first.".to_string()),
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"instructions\":\"Consult KB 'dev-practices' first.\""));
        let round_tripped: InitializeResult = serde_json::from_str(&json).unwrap();
        assert_eq!(
            round_tripped.instructions.as_deref(),
            Some("Consult KB 'dev-practices' first.")
        );
    }

    #[test]
    fn test_deserialize_tool_call() {
        let json = r#"{
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "read_buffer",
                "arguments": {"buffer_index": 0}
            }
        }"#;
        let req: JsonRpcRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.method, "tools/call");
        let params = req.params.unwrap();
        assert_eq!(params["name"], "read_buffer");
    }

    #[test]
    fn test_tool_definition_to_mcp_schema() {
        let tool = ToolInfo {
            name: "read_buffer".to_string(),
            description: "Read buffer contents".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "buffer_index": {"type": "integer"}
                }
            }),
            permission: None,
            annotations: None,
        };
        let json = serde_json::to_value(&tool).unwrap();
        assert_eq!(json["name"], "read_buffer");
        assert!(json["inputSchema"]["properties"]["buffer_index"].is_object());
    }

    #[test]
    fn negotiate_version_echoes_supported() {
        assert_eq!(negotiate_version("2025-11-25"), "2025-11-25");
        assert_eq!(negotiate_version("2024-11-05"), "2024-11-05");
        assert_eq!(negotiate_version("2025-06-18"), "2025-06-18");
        assert_eq!(negotiate_version("2025-03-26"), "2025-03-26");
    }

    #[test]
    fn negotiate_version_unknown_returns_latest() {
        assert_eq!(negotiate_version("9999-01-01"), PROTOCOL_VERSION);
        assert_eq!(negotiate_version("2023-01-01"), PROTOCOL_VERSION);
    }

    #[test]
    fn tool_info_omits_annotations_when_none() {
        let tool = ToolInfo {
            name: "kb_search".to_string(),
            description: "Search the KB".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
            permission: None,
            annotations: None,
        };
        let json = serde_json::to_string(&tool).unwrap();
        assert!(!json.contains("annotations"));
    }

    #[test]
    fn tool_info_serializes_annotations_as_camel_case() {
        let tool = ToolInfo {
            name: "kb_search".to_string(),
            description: "Search the KB".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
            permission: Some("ReadOnly".to_string()),
            annotations: Some(ToolAnnotations {
                title: None,
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: None,
            }),
        };
        let json = serde_json::to_value(&tool).unwrap();
        assert_eq!(json["annotations"]["readOnlyHint"], true);
        assert_eq!(json["annotations"]["destructiveHint"], false);
        assert_eq!(json["annotations"]["idempotentHint"], true);
        // `title` was None -- must be structurally absent, not `null`, so a
        // strict client doesn't choke on an unexpected null string field.
        assert!(!json["annotations"]
            .as_object()
            .unwrap()
            .contains_key("title"));
    }
}
