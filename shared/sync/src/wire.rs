//! Canonical JSON-RPC wire-message builders for the collaborative sync protocol.
//!
//! These constructors are the **single source of truth** for the collab wire
//! messages, shared by the editor (`mae` emit path) and the daemon (and the
//! end-to-end tests). Centralising them here makes the class of bug behind
//! ADR-020 B-8 *structurally impossible*: `kb/node_update` was hand-rolled in the
//! editor's background task **without an `id`**, so the daemon classified it as a
//! fire-and-forget notification and dropped it before the apply+broadcast handler
//! — while a parallel hand-rolled *test* client sent the correct (id-bearing)
//! shape, so no test ever caught it. With one shared builder, production and tests
//! serialise identically, and a request that the daemon must apply + acknowledge
//! can never silently degrade into a notification again.
//!
//! Convention: a message the daemon must apply/persist and reply to is a **request**
//! (carries an `id`); a relay-only, fire-and-forget message (e.g. awareness) is a
//! **notification** (no `id`). The daemon's read loop routes no-`id` messages to the
//! notification handler, which only relays — so anything needing application MUST be
//! built here as a request.

use serde_json::{json, Value};

/// Build a `kb/node_update` JSON-RPC **request**.
///
/// Carries an `id`, so the daemon dispatches it to the request handler that runs
/// access control → `apply_update` (WAL) → `broadcast_except` to peers → replies
/// `{"applied": true}`. `update_b64` is the base64-encoded yrs update
/// (see [`crate::encoding::update_to_base64`]). The `node_id` is the bare KB node
/// id (e.g. `collabtest:overview`); the daemon namespaces it to `kb:<node_id>`.
pub fn kb_node_update_request(id: u64, kb_id: &str, node_id: &str, update_b64: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "kb/node_update",
        "params": {
            "kb_id": kb_id,
            "node_id": node_id,
            "update": update_b64,
        }
    })
}

/// ADR-037 Phase 3a: the owner editor's outbound collection-write request. `update_b64`
/// is an **owner-signed, opaque** collection delta (a signed membership op appended via
/// `KbCollectionDoc::append_signed_op`, or a `set_encryption` flip). The daemon stays
/// key-blind — it confirms owner authority (`kb_access(Manage)`) and stores+rebroadcasts
/// the bytes without inspecting them. The editor is otherwise a read-only collection
/// mirror; this is the only authoring path for an editor-owned KB's signed op-log.
pub fn kb_collection_op_request(id: u64, kb_id: &str, update_b64: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "kb/collection_op",
        "params": {
            "kb_id": kb_id,
            "update": update_b64,
        }
    })
}

/// As [`kb_node_update_request`], with the ADR-036 signed authorship header merged
/// into `params` — the editor's sign-on-push form. `header` is
/// [`crate::content_ops::SignedContentOp::header_params`]; the daemon parses it back
/// with `SignedContentOp::from_params`. The legacy (unsigned) path omits the header
/// and uses [`kb_node_update_request`]; the two are wire-compatible (the header
/// fields are purely additive, so an old daemon ignores them and an op without them
/// is treated as unsigned). Keeping this here — beside the parser's mirror in
/// `content_ops` — is what stops the editor and daemon ever disagreeing on the shape.
pub fn kb_node_update_request_signed(
    id: u64,
    kb_id: &str,
    node_id: &str,
    update_b64: &str,
    header: Value,
) -> Value {
    let mut req = kb_node_update_request(id, kb_id, node_id, update_b64);
    if let (Some(params), Some(h)) = (
        req.get_mut("params").and_then(|p| p.as_object_mut()),
        header.as_object(),
    ) {
        for (k, v) in h {
            params.insert(k.clone(), v.clone());
        }
    }
    req
}

/// Build a `kb/share` JSON-RPC **request** (owner shares all nodes of a KB).
///
/// `collection_state_b64` is the base64 `KbCollectionDoc` state; `nodes` is the
/// list of `(node_id, state_b64)` pairs. The node objects are built here with the
/// canonical `{ "id", "state" }` keys so the editor and tests can never disagree on
/// the field names.
pub fn kb_share_request(
    id: u64,
    kb_id: &str,
    name: &str,
    creator: &str,
    collection_state_b64: &str,
    nodes: &[(String, String)],
) -> Value {
    let nodes_json: Vec<Value> = nodes
        .iter()
        .map(|(node_id, state_b64)| json!({ "id": node_id, "state": state_b64 }))
        .collect();
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "kb/share",
        "params": {
            "kb_id": kb_id,
            "name": name,
            "creator": creator,
            "collection_state": collection_state_b64,
            "nodes": nodes_json,
        }
    })
}

/// Build a `kb/join` JSON-RPC **request** (member joins a shared KB, pulling state).
///
/// ADR-022: `node_svs` carries the member's per-node state vectors as
/// `(node_id, sv_b64)` pairs so the daemon can reply with an SV **diff** (only
/// the ops the member lacks) per node and the member can reconcile instead of
/// blindly adopting a full snapshot — the crash-safe (re)join path. When empty,
/// the `node_svs` key is omitted entirely, producing the exact pre-ADR-022 shape
/// so an older daemon (or a first-ever join with no local nodes) still gets full
/// state. The pairs use the canonical `{ "id", "sv" }` keys.
/// A paged `kb/join` (ADR-022 Amendment 1 E2): [`kb_join_request`] plus
/// `paged: true`, and `after` (the latest `next_after`) for every page but the
/// first. A daemon that predates paging ignores both and answers the whole KB
/// in one reply, with no `next_after`.
///
/// It also asks for the collection state once, in parts (Amendment 2,
/// `collection_paged`), and names what it holds of it in `collection_from`
/// once it holds a part. A daemon that predates that ignores both and puts
/// the whole collection state on every page, as before.
pub fn kb_join_page_request(
    id: u64,
    kb_id: &str,
    node_svs: &[(String, String)],
    after: Option<&str>,
    collection_from: Option<&crate::collection_paging::CollectionCursor>,
) -> Value {
    use crate::collection_paging::{COLLECTION_FROM, COLLECTION_PAGED};
    let mut req = kb_join_request(id, kb_id, node_svs);
    if let Some(p) = req.get_mut("params").and_then(|p| p.as_object_mut()) {
        p.insert("paged".to_string(), Value::Bool(true));
        p.insert(COLLECTION_PAGED.to_string(), Value::Bool(true));
        if let Some(a) = after {
            p.insert("after".to_string(), Value::String(a.to_string()));
        }
        if let Some(c) = collection_from {
            p.insert(COLLECTION_FROM.to_string(), c.to_json());
        }
    }
    req
}

/// Split a share's `(node_id, state_b64)` pairs into batches whose
/// `kb/share` requests each stay within `budget` bytes of node entries
/// (ADR-022 Amendment 1 E1). Greedy, in the given order; a batch always holds
/// at least one node, so a node larger than the budget goes alone (the daemon
/// answers it `request_too_large` rather than the client dropping it). An empty
/// share is one empty batch.
pub fn share_batches(nodes: &[(String, String)], budget: usize) -> Vec<Vec<(String, String)>> {
    let mut batches: Vec<Vec<(String, String)>> = vec![Vec::new()];
    let mut used = 0usize;
    for (id, state) in nodes {
        // `{"id":"…","state":"…"},` around the two strings.
        let cost = id.len() + state.len() + 24;
        let current = batches.last_mut().expect("never empty");
        if !current.is_empty() && used + cost > budget {
            batches.push(Vec::new());
            used = 0;
        }
        batches
            .last_mut()
            .expect("never empty")
            .push((id.clone(), state.clone()));
        used += cost;
    }
    batches
}

/// Build a `kb/node_fetch` JSON-RPC **request** — fetch a single node's
/// authoritative state so a fenced member can ADOPT it (drop its stale-epoch
/// divergence, ADR-023) and re-author. Reply carries `{ state, sv }` (base64).
pub fn kb_node_fetch_request(id: u64, kb_id: &str, node_id: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "kb/node_fetch",
        "params": { "kb_id": kb_id, "node_id": node_id },
    })
}

pub fn kb_join_request(id: u64, kb_id: &str, node_svs: &[(String, String)]) -> Value {
    let mut params = json!({ "kb_id": kb_id });
    if !node_svs.is_empty() {
        let svs: Vec<Value> = node_svs
            .iter()
            .map(|(node_id, sv_b64)| json!({ "id": node_id, "sv": sv_b64 }))
            .collect();
        params["node_svs"] = Value::Array(svs);
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "kb/join",
        "params": params,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The regression guard for ADR-020 B-8: `kb/node_update` MUST be a request
    /// (carry an `id`) or the daemon silently drops it as a notification.
    #[test]
    fn kb_node_update_is_a_request_with_id() {
        let req = kb_node_update_request(42, "collabtest", "collabtest:overview", "AAEC");
        assert_eq!(
            req["id"], 42,
            "kb/node_update MUST carry an id (request, not notification) — \
             without it the daemon routes it to the notification sink and drops it"
        );
        assert_eq!(req["method"], "kb/node_update");
        assert_eq!(req["params"]["kb_id"], "collabtest");
        assert_eq!(req["params"]["node_id"], "collabtest:overview");
        assert_eq!(req["params"]["update"], "AAEC");
    }

    /// The signed builder (editor side) and `SignedContentOp::from_params` (daemon
    /// side) agree on the wire shape: a request built by `kb_node_update_request_
    /// signed` parses back into the identical op and still verifies. This is the
    /// editor↔daemon contract for ADR-036, enforced in one place.
    #[test]
    fn signed_node_update_builder_roundtrips_through_the_parser() {
        use crate::content_ops::{ContentOp, SignedContentOp};
        use ed25519_dalek::SigningKey;

        let secret = [7u8; 32];
        let pubkey = SigningKey::from_bytes(&secret).verifying_key().to_bytes();
        let author = crate::membership::fingerprint_of(&pubkey);
        let payload = b"\x00yrs-delta";
        let op = ContentOp {
            kb_id: "k".to_string(),
            node_id: "k:n".to_string(),
            base_sv: vec![1, 2, 3],
            author,
            epoch: 4,
            issued_at: 1_700_000_000,
        };
        let sig = op.sign(&secret, payload);
        let signed = SignedContentOp {
            op,
            payload: payload.to_vec(),
            sig,
            author_pubkey: pubkey,
        };

        let req = kb_node_update_request_signed(
            9,
            "k",
            "k:n",
            &crate::encoding::update_to_base64(payload),
            signed.header_params(),
        );
        assert_eq!(req["id"], 9, "still a request (carries an id)");
        let parsed = SignedContentOp::from_params(&req["params"], payload.to_vec())
            .expect("daemon parses the editor's signed request");
        assert_eq!(parsed, signed);
        assert!(parsed.verify_signed());
    }

    /// Every request-shaped builder here must carry a non-null `id` and a `method`.
    /// This is the mechanical net that catches a future "forgot the id" regression
    /// across the whole protocol surface.
    #[test]
    fn all_request_builders_carry_an_id() {
        let requests = [
            kb_node_update_request(1, "k", "k:n", "AAEC"),
            kb_share_request(
                2,
                "k",
                "name",
                "creator",
                "AAEC",
                &[("k:n".into(), "AAEC".into())],
            ),
            kb_join_request(3, "k", &[]),
        ];
        for req in requests {
            let method = req["method"].as_str().unwrap_or("<none>").to_string();
            assert!(
                req.get("id").is_some_and(|v| !v.is_null()),
                "request builder for method '{method}' must carry a non-null id"
            );
            assert_eq!(
                req["jsonrpc"], "2.0",
                "method '{method}' must be JSON-RPC 2.0"
            );
        }
    }

    /// ADR-022: `kb/join` omits `node_svs` when empty (exact pre-ADR-022 shape,
    /// backward-compatible) and emits the canonical `{id, sv}` objects otherwise.
    #[test]
    fn kb_join_request_node_svs_shape() {
        let empty = kb_join_request(1, "k", &[]);
        assert!(
            empty["params"].get("node_svs").is_none(),
            "empty node_svs must be omitted (backward-compat): {empty}"
        );

        let with = kb_join_request(2, "k", &[("k:n1".into(), "AAEC".into())]);
        let svs = with["params"]["node_svs"]
            .as_array()
            .expect("node_svs must be an array");
        assert_eq!(svs.len(), 1);
        assert_eq!(svs[0]["id"], "k:n1");
        assert_eq!(svs[0]["sv"], "AAEC");
    }
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    #[test]
    fn a_page_request_is_a_join_with_paged_and_after_only_when_given() {
        let first = kb_join_page_request(1, "k", &[], None, None);
        assert_eq!(first["params"]["paged"], true);
        assert_eq!(first["params"]["collection_paged"], true);
        assert!(first["params"].get("after").is_none());
        assert!(first["params"].get("collection_from").is_none());
        let cursor = crate::collection_paging::CollectionCursor {
            digest: "ab".into(),
            offset: 9,
        };
        let svs = [("n".into(), "sv".into())];
        let later = kb_join_page_request(2, "k", &svs, Some("n07"), Some(&cursor));
        assert_eq!(later["params"]["after"], "n07");
        assert_eq!(later["params"]["collection_from"]["digest"], "ab");
        assert_eq!(later["params"]["collection_from"]["offset"], 9);
        assert_eq!(later["params"]["node_svs"][0]["id"], "n");
        assert_eq!(later["method"], "kb/join");
    }

    #[test]
    fn share_batches_keep_every_node_in_order_and_each_batch_under_the_budget() {
        let nodes: Vec<(String, String)> = (0..20)
            .map(|i| (format!("n{i:02}"), "s".repeat(100 + 37 * i)))
            .collect();
        let budget = 1500;
        let batches = share_batches(&nodes, budget);
        assert!(batches.len() > 3);
        let flat: Vec<_> = batches.iter().flatten().cloned().collect();
        assert_eq!(flat, nodes, "every node, once, in order");
        for b in &batches {
            let cost: usize = b.iter().map(|(i, s)| i.len() + s.len() + 24).sum();
            assert!(
                cost <= budget || b.len() == 1,
                "{cost} over {budget} in a batch of {}",
                b.len()
            );
        }
        // Greedy: a batch closes only when the next node would not fit.
        for w in batches.windows(2) {
            let cost: usize = w[0].iter().map(|(i, s)| i.len() + s.len() + 24).sum();
            let (i, s) = &w[1][0];
            assert!(cost + i.len() + s.len() + 24 > budget);
        }
    }

    #[test]
    fn a_node_over_the_budget_goes_alone_and_an_empty_share_is_one_batch() {
        let nodes = vec![
            ("a".to_string(), "x".repeat(10)),
            ("big".to_string(), "y".repeat(5000)),
            ("c".to_string(), "z".repeat(10)),
        ];
        let batches = share_batches(&nodes, 1000);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[1], vec![nodes[1].clone()]);
        assert_eq!(
            share_batches(&[], 1000),
            vec![Vec::<(String, String)>::new()]
        );
    }
}
