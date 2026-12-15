//! ADR-053/Phase G (#382) adversarial + positive tests for `kb/query.*`.
//!
//! Tests at the `kb_query::dispatch` level (real `DocStore`, real crypto, real
//! principal strings) rather than driving a full live HTTPS+bearer-token round
//! trip end to end: the HTTP/TLS/JWT transport layer (`validate_bearer_token`,
//! `load_tls_config`, PRM metadata) is already covered by Phase F's own
//! adversarial suite (`daemon/src/oauth.rs`'s `#[cfg(test)] mod tests`) — this
//! file is scoped to the NEW security-relevant logic Phase G actually
//! introduces (encryption-aware branching, the Read-only access gate applied
//! to it, and the per-call caps), not re-proving the same transport mechanism
//! again. `handle_request` just JSON-serializes `dispatch`'s returned `Value`
//! into the HTTP body with no further transformation, so scanning that
//! `Value`'s serialized JSON for a secret substring is a faithful proxy for
//! "the raw HTTP response body" — the literal ADR-053 requirement.

use std::sync::Arc;

use mae_daemon::doc_store::DocStore;
use mae_daemon::storage::SqliteBackend;
use mae_mcp::identity::Identity;
use mae_sync::content_crypto::{wrap_public_for, wrap_to_member, ContentKey};
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use mae_sync::op_set;
use serde_json::json;

use mae_daemon::kb_query::{self, KbQueryLimits};

/// Every test write is attributed; the editor-record tests use their own.
const TEST_BY: mae_daemon::doc_editors::Attribution<'static> =
    mae_daemon::doc_editors::Attribution::Principal("test-editor");

pub(super) fn generous_limits() -> KbQueryLimits {
    KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 500,
        search_max_nodes: 500,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    }
}

pub(super) async fn fresh_doc_store() -> Arc<DocStore> {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    Arc::new(DocStore::new(backend, 500))
}

/// Build + share an UNENCRYPTED KB (`kb_id`) owned by `owner`, with `member`
/// admitted at `role` (unsigned `member_roles` field — sufficient for an
/// owned, un-anchored KB's `kb_access` role derivation), transport-exposed
/// over `Transport::Hub`, seeded with one real node (`node_id`/`title`/`body`
/// and any `links`).
#[allow(clippy::too_many_arguments)]
pub(super) async fn seed_unencrypted_kb(
    doc_store: &DocStore,
    owner: &Arc<Identity>,
    kb_id: &str,
    member: Option<(&str, Role)>,
    node_id: &str,
    title: &str,
    body: &str,
    links: &[String],
) {
    doc_store.set_signer(Arc::clone(owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    if let Some((principal, role)) = member {
        coll.upsert_member(principal, "member", role);
    }
    let _ = coll.add_node(node_id, title); // manifest entry -- list_nodes()/search()/graph() read this
    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();

    let mut node = KbNodeDoc::new(node_id, title, body, &[]);
    for link in links {
        let _ = node.add_link(link); // building via encode_state() below, not incrementally
    }
    doc_store
        .share_doc(
            &mae_sync::kb_node_doc_name(kb_id, node_id),
            &node.encode_state(),
            TEST_BY,
        )
        .await
        .unwrap();
}

/// As [`seed_unencrypted_kb`], but the KB is E2E-encrypted (a real signed
/// genesis + owner self-wrap via `author_e2e_genesis`, a real member admit +
/// wrap via `author_member_admit`) and the seeded node's content is REAL
/// sealed op-set ciphertext (`op_set::seal_op`/`merge`), not a plaintext
/// `KbNodeDoc`. Returns the `ContentKey` so a test can decrypt as the member
/// would.
#[allow(clippy::too_many_arguments)]
pub(super) async fn seed_e2e_kb(
    doc_store: &DocStore,
    owner: &Arc<Identity>,
    kb_id: &str,
    member_principal: &str,
    member: &Identity,
    node_id: &str,
    title: &str,
    body: &str,
) -> ContentKey {
    doc_store.set_signer(Arc::clone(owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);

    let owner_secret = owner.secret_bytes();
    let owner_pub = owner.public().to_bytes();
    let key = ContentKey::generate();
    let self_wrap = wrap_to_member(&key, &wrap_public_for(&owner_secret)).unwrap();
    coll.author_e2e_genesis(
        kb_id,
        &owner.fingerprint(),
        &owner_secret,
        &owner_pub,
        self_wrap,
        1000,
    );

    let member_secret = member.secret_bytes();
    let member_pub = member.public().to_bytes();
    let member_wrap_pub = wrap_public_for(&member_secret);
    let member_wrap = wrap_to_member(&key, &member_wrap_pub).unwrap();
    coll.author_member_admit(
        kb_id,
        member_principal,
        &member_pub,
        &member_wrap_pub,
        Role::Viewer,
        "member",
        member_wrap,
        &owner.fingerprint(),
        &owner_secret,
        &owner_pub,
        1001,
    );
    // A real E2E KB's manifest title is blanked (`blank_node_titles_delta`) --
    // the daemon never legitimately holds a plaintext title to put there.
    // Only the node_id is real, matching production behavior.
    let _ = coll.add_node(node_id, "");

    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();

    // Seal real content into a real op-set, exactly as an editing member would.
    let mut node = KbNodeDoc::new_with_client_id(node_id, "", "", &[], 7);
    let mut state: Vec<u8> = Vec::new();
    for plaintext in [
        node.encode_state(),
        node.set_title(title),
        node.set_body(body),
    ] {
        let (_op_id, outer) = op_set::seal_op(&state, &key, &plaintext, 7).unwrap();
        state = op_set::merge(&state, &outer).unwrap();
    }
    doc_store
        .share_doc(&mae_sync::kb_node_doc_name(kb_id, node_id), &state, TEST_BY)
        .await
        .unwrap();

    key
}

fn extract_result(v: Result<serde_json::Value, mae_mcp::protocol::McpError>) -> serde_json::Value {
    v.unwrap_or_else(|e| panic!("expected Ok, got error: {e:?}"))
}

// ---------------------------------------------------------------------------
// The required hostile-hub-operator adversarial test.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hostile_hub_operator_cannot_search_an_e2e_kb_for_plaintext() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let member_principal = "oauth:alice@example.com";
    let secret_title = "TOP SECRET PROJECT CODENAME NIGHTINGALE";
    let secret_body = "the launch date is classified and must never leak to the daemon operator";
    seed_e2e_kb(
        &doc_store,
        &owner,
        "secret-kb",
        member_principal,
        &member,
        "n1",
        secret_title,
        secret_body,
    )
    .await;

    // 1. kb/query.search must structurally refuse -- never silently return
    //    empty (which would be indistinguishable from "no matches").
    let search_result = kb_query::dispatch(
        "kb/query.search",
        &json!({"kb_id": "secret-kb", "query": "nightingale"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some(member_principal)),
        generous_limits(),
    )
    .await;
    assert!(
        search_result.is_err(),
        "server-side search on an E2E KB must be refused, not silently empty"
    );

    // 2. kb/query.get's raw response body must not contain the secret,
    //    byte-for-byte, anywhere -- the daemon literally cannot decrypt it.
    let get_result = extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": "secret-kb", "node_id": "n1"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_principal)),
            generous_limits(),
        )
        .await,
    );
    let wire_bytes = serde_json::to_string(&get_result).unwrap();
    assert!(
        !wire_bytes.contains(secret_title),
        "the wire response must never contain the plaintext title: {wire_bytes}"
    );
    assert!(
        !wire_bytes.contains(secret_body),
        "the wire response must never contain the plaintext body: {wire_bytes}"
    );
    assert_eq!(get_result["encryption"], "e2e");
    assert!(
        get_result.get("ciphertext_b64").is_some(),
        "an E2E get must return opaque ciphertext, not plaintext fields"
    );

    // 3. kb/query.graph must report node existence only, no edges (links are
    //    encrypted alongside title/body -- the daemon has no separate
    //    plaintext link registry to leak instead).
    let graph_result = extract_result(
        kb_query::dispatch(
            "kb/query.graph",
            &json!({"kb_id": "secret-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_principal)),
            generous_limits(),
        )
        .await,
    );
    assert_eq!(graph_result["edges"].as_array().unwrap().len(), 0);
    assert_eq!(graph_result["nodes"].as_array().unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// The genuine positive case a lazy-fetch client would exercise.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_member_can_decrypt_kb_query_get_and_cache_it_via_the_lazy_fetch_client() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let member_principal = "oauth:bob@example.com";
    let key = seed_e2e_kb(
        &doc_store,
        &owner,
        "team-kb",
        member_principal,
        &member,
        "n1",
        "Real Title",
        "real body content",
    )
    .await;

    let get_result = extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": "team-kb", "node_id": "n1"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_principal)),
            generous_limits(),
        )
        .await,
    );
    let ciphertext_b64 = get_result["ciphertext_b64"].as_str().unwrap();

    let client = crate::lazy_fetch_client::LazyFetchClient::new(50);
    let decrypted = client
        .decrypt_and_cache(member_principal, "n1", ciphertext_b64, &key)
        .expect("the real member key must open the fetched ciphertext");
    assert_eq!(decrypted.title, "Real Title");
    assert_eq!(decrypted.body, "real body content");

    let cached = client
        .get_cached(member_principal, "n1")
        .expect("must be a cache hit after decrypt_and_cache");
    assert_eq!(cached.title, "Real Title");
}

// ---------------------------------------------------------------------------
// Unencrypted-KB positive case + the search-cap adversarial test.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn thin_client_with_no_replica_reads_an_unencrypted_kb_it_has_viewer_access_to() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer_principal = "oauth:viewer@example.com";
    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "public-kb",
        Some((viewer_principal, Role::Viewer)),
        "n1",
        "Public Node",
        "public content mentioning rust",
        &["n2".to_string()],
    )
    .await;

    let caps = extract_result(
        kb_query::dispatch(
            "kb/query.capabilities",
            &json!({"kb_id": "public-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            generous_limits(),
        )
        .await,
    );
    assert_eq!(caps["encryption"], "none");
    assert_eq!(caps["searchable"], true);

    let get_result = extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": "public-kb", "node_id": "n1"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            generous_limits(),
        )
        .await,
    );
    assert_eq!(get_result["title"], "Public Node");
    assert_eq!(get_result["body"], "public content mentioning rust");

    let search_result = extract_result(
        kb_query::dispatch(
            "kb/query.search",
            &json!({"kb_id": "public-kb", "query": "rust"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            generous_limits(),
        )
        .await,
    );
    let results = search_result["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["id"], "n1");

    let graph_result = extract_result(
        kb_query::dispatch(
            "kb/query.graph",
            &json!({"kb_id": "public-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            generous_limits(),
        )
        .await,
    );
    // `[src, dst, rel, origin]`: the first two are what they always were. This
    // fixture's link is in the node document's `links` field (ADR-101's
    // structured edges), not in its text.
    let e = &graph_result["edges"][0];
    assert_eq!((&e[0], &e[1]), (&json!("n1"), &json!("n2")));
    assert_eq!(e[3], "structured");
}

#[tokio::test]
async fn unencrypted_kb_search_is_capped_and_cannot_full_dump() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer_principal = "oauth:viewer@example.com";

    // Seed the collection with far more nodes than the configured cap.
    doc_store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned("big-kb", &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(viewer_principal, "viewer", Role::Viewer);
    doc_store
        .share_doc("kbc:big-kb", &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    const N: usize = 40;
    for i in 0..N {
        let node = KbNodeDoc::new(&format!("n{i}"), "Matching Title", "matches the query", &[]);
        doc_store
            .share_doc(
                &mae_sync::kb_node_doc_name("big-kb", &format!("n{i}")),
                &node.encode_state(),
                TEST_BY,
            )
            .await
            .unwrap();
    }

    let tight_limits = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 10, // « N
        search_max_nodes: 10,
        max_search_results: 5,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let search_result = extract_result(
        kb_query::dispatch(
            "kb/query.search",
            &json!({"kb_id": "big-kb", "query": "matches", "limit": 100}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            tight_limits,
        )
        .await,
    );
    let results = search_result["results"].as_array().unwrap();
    assert!(
        results.len() <= 5,
        "result count must respect max_search_results even though every node matches: {results:?}"
    );
    let scanned = search_result["scanned"].as_u64().unwrap();
    assert!(
        scanned <= 10,
        "the server-side SCAN itself must be capped at max_scan_nodes, not just the \
         returned result count (a cap on results alone would still let 'search' full-dump \
         scan the whole KB) — got scanned={scanned}"
    );
}

/// Adversarial (QA-pass finding, principle #15): `max_body_bytes` is
/// documented and configured as a byte cap, but truncating via
/// `.chars().take(n)` could return up to `4 * max_body_bytes` bytes for
/// multi-byte UTF-8 content — silently defeating the cap's whole purpose
/// (bounding response size). Uses real 4-byte-per-character content (emoji),
/// not a cherry-picked ASCII value that would pass either way.
#[tokio::test]
async fn kb_query_get_body_cap_is_enforced_in_bytes_not_chars() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer_principal = "oauth:viewer@example.com";

    // 🎉 is 4 bytes in UTF-8; 100 of them is 400 bytes, well over the cap.
    let body: String = "🎉".repeat(100);
    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "emoji-kb",
        Some((viewer_principal, Role::Viewer)),
        "n1",
        "T",
        &body,
        &[],
    )
    .await;

    let tight_limits = KbQueryLimits {
        max_body_bytes: 10, // deliberately not a multiple of 4
        max_scan_nodes: 500,
        search_max_nodes: 500,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let result = extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": "emoji-kb", "node_id": "n1"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            tight_limits,
        )
        .await,
    );

    let returned_body = result["body"].as_str().unwrap();
    assert!(
        returned_body.len() <= 10,
        "returned body must never exceed max_body_bytes BYTES (got {} bytes for {:?}) — a \
         char-based truncation would silently return up to 4x this cap for emoji/multi-byte \
         content",
        returned_body.len(),
        returned_body
    );
    assert_eq!(result["body_truncated"], true);
}

/// Adversarial (QA-pass finding, principle #15): `graph` bounds the number
/// of NODES scanned via `max_scan_nodes`, but without a separate cap on the
/// total edge count, a small number of densely-linked "hub" nodes could
/// still produce a full-dump-sized response through the edges array alone.
#[tokio::test]
async fn kb_query_graph_edge_count_is_capped_even_from_a_single_densely_linked_hub_node() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer_principal = "oauth:viewer@example.com";

    doc_store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned("hub-kb", &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(viewer_principal, "viewer", Role::Viewer);
    let _ = coll.add_node("hub", "Hub");
    doc_store
        .share_doc("kbc:hub-kb", &coll.encode_state(), TEST_BY)
        .await
        .unwrap();

    // A single hub node linking to far more targets than the cap.
    const LINK_COUNT: usize = 200;
    let mut hub = KbNodeDoc::new("hub", "Hub", "links to everything", &[]);
    for i in 0..LINK_COUNT {
        let _ = hub.add_link(&format!("target-{i}"));
    }
    doc_store
        .share_doc("kbn:hub-kb:hub", &hub.encode_state(), TEST_BY)
        .await
        .unwrap();

    let tight_limits = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 20, // « LINK_COUNT
        search_max_nodes: 20,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let result = extract_result(
        kb_query::dispatch(
            "kb/query.graph",
            &json!({"kb_id": "hub-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(viewer_principal)),
            tight_limits,
        )
        .await,
    );

    let edges = result["edges"].as_array().unwrap();
    assert!(
        edges.len() <= 20,
        "edge count must be capped even when a single node contributes far more links than \
         max_scan_nodes — got {} edges from one hub node with {LINK_COUNT} real links",
        edges.len()
    );
    assert_eq!(result["edges_truncated"], true);
}

// ---------------------------------------------------------------------------
// Access-gate adversarial tests.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn non_member_is_denied_regardless_of_encryption() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let stranger_principal = "oauth:stranger@example.com";

    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "unenc-kb",
        None, // no member admitted at all
        "n1",
        "T",
        "B",
        &[],
    )
    .await;
    let unenc_result = kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": "unenc-kb", "node_id": "n1"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some(stranger_principal)),
        generous_limits(),
    )
    .await;
    assert!(
        unenc_result.is_err(),
        "a non-member must be denied on an unencrypted KB"
    );

    seed_e2e_kb(
        &doc_store,
        &owner,
        "enc-kb",
        "oauth:legit-member@example.com",
        &member,
        "n1",
        "T",
        "B",
    )
    .await;
    let enc_result = kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": "enc-kb", "node_id": "n1"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some(stranger_principal)),
        generous_limits(),
    )
    .await;
    assert!(
        enc_result.is_err(),
        "a non-member must be denied on an E2E KB too -- the gate fires before the \
         encryption branch, not as a side effect of it"
    );
}

#[tokio::test]
async fn kb_query_unreachable_when_disabled() {
    // Drives the real `oauth::route_authenticated_request` gating function
    // directly (extracted from `handle_request` specifically so this is
    // testable without a live HTTP connection) -- a valid, well-formed
    // kb/query.* JSON-RPC request must get a clear "disabled" error, DISTINCT
    // from "method not found", when `kb_query_enabled = false`, even with an
    // otherwise-valid principal and a real DocStore available.
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    seed_unencrypted_kb(&doc_store, &owner, "kb1", None, "n1", "T", "B", &[]).await;

    let config = crate::oauth::ResourceServerConfig {
        canonical_resource_uri: "https://mae.example.com/mcp".to_string(),
        principal_claim: "sub".to_string(),
        groups_claim: "groups".to_string(),
        allowed_groups: Vec::new(),
        person_groups: Vec::new().into(),
        jwks_url: "https://unused.example.com/jwks".to_string(),
        jwks_ca_file: None,
        issuer: None,
        kb_query_enabled: false,
        site_enabled: false,
        site_locale: "en-US".to_string(),
        site_hidden_namespaces: Vec::new(),
        site_home: std::collections::BTreeMap::new(),
        site_title: std::collections::BTreeMap::new(),
        site_components: Default::default(),
        max_request_body_bytes: 1_048_576,
        kb_query_max_body_bytes: 65_536,
        kb_query_max_scan_nodes: 500,
        kb_query_search_max_nodes: 500,
        kb_query_max_search_results: 20,
        kb_query_max_model_nodes: 20_000,
        kb_query_max_model_ports: 50_000,
        second_factor: Default::default(),
    };
    let principal = mae_mcp_test_principal("oauth:someone@example.com");
    let rpc = mae_mcp::protocol::JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: json!(1),
        method: "kb/query.capabilities".to_string(),
        params: Some(json!({"kb_id": "kb1"})),
    };

    let response = crate::oauth::route_authenticated_request(
        Some(rpc),
        &config,
        Some(&doc_store),
        &principal,
        &mae_daemon::quota::NoQuota,
    )
    .await;

    let error = response
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .expect("a disabled kb_query must return a JSON-RPC error, not a result");
    assert!(
        error.contains("disabled"),
        "expected a clear 'disabled' error distinct from 'method not found', got: {error}"
    );
    assert!(response.get("result").is_none());
}

/// Adversarial (QA-pass finding, principle #15): `kb_query_enabled=true` but
/// no `DocStore` exists to serve from (`collab.enabled=false`) is a
/// DISTINCT condition from "disabled" above and must get its own clear,
/// JSON-RPC-shaped error — not silently fall into the bare
/// unauthenticated-probe diagnostic (which has no `error`/`result` field at
/// all and would be indistinguishable from "no RPC body was sent").
#[tokio::test]
async fn kb_query_enabled_but_no_doc_store_gets_a_distinct_jsonrpc_error() {
    let config = crate::oauth::ResourceServerConfig {
        canonical_resource_uri: "https://mae.example.com/mcp".to_string(),
        principal_claim: "sub".to_string(),
        groups_claim: "groups".to_string(),
        allowed_groups: Vec::new(),
        person_groups: Vec::new().into(),
        jwks_url: "https://unused.example.com/jwks".to_string(),
        jwks_ca_file: None,
        issuer: None,
        kb_query_enabled: true,
        site_enabled: false,
        site_locale: "en-US".to_string(),
        site_hidden_namespaces: Vec::new(),
        site_home: std::collections::BTreeMap::new(),
        site_title: std::collections::BTreeMap::new(),
        site_components: Default::default(),
        max_request_body_bytes: 1_048_576,
        kb_query_max_body_bytes: 65_536,
        kb_query_max_scan_nodes: 500,
        kb_query_search_max_nodes: 500,
        kb_query_max_search_results: 20,
        kb_query_max_model_nodes: 20_000,
        kb_query_max_model_ports: 50_000,
        second_factor: Default::default(),
    };
    let principal = mae_mcp_test_principal("oauth:someone@example.com");
    let rpc = mae_mcp::protocol::JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: json!(7),
        method: "kb/query.capabilities".to_string(),
        params: Some(json!({"kb_id": "kb1"})),
    };

    let response = crate::oauth::route_authenticated_request(
        Some(rpc),
        &config,
        None,
        &principal,
        &mae_daemon::quota::NoQuota,
    )
    .await;

    let error = response
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .expect("kb_query_enabled=true with no DocStore must return a JSON-RPC error, not silently a bare diagnostic");
    assert!(
        error.contains("DocStore") || error.contains("collab"),
        "expected an error naming the actual cause (no DocStore / collab.enabled), got: {error}"
    );
    assert!(response.get("result").is_none());
    // Distinct from the "disabled" wording so an operator can tell the two
    // conditions apart.
    assert!(!error.contains("kb_query_enabled is false"));
}

// ---------------------------------------------------------------------------
// ADR-067 Phase C: `kb/query.my_wrapped_key` narrow key delivery.
// ---------------------------------------------------------------------------

/// As [`seed_e2e_kb`], but admits a SECOND member too, returning both
/// members' `ContentKey`-wrap material so a test can assert one member's
/// endpoint response never leaks into another's.
#[allow(clippy::too_many_arguments)]
async fn seed_e2e_kb_two_members(
    doc_store: &DocStore,
    owner: &Arc<Identity>,
    kb_id: &str,
    member_a_principal: &str,
    member_a: &Identity,
    member_b_principal: &str,
    member_b: &Identity,
    node_id: &str,
) {
    doc_store.set_signer(Arc::clone(owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);

    let owner_secret = owner.secret_bytes();
    let owner_pub = owner.public().to_bytes();
    let key = ContentKey::generate();
    let self_wrap = wrap_to_member(&key, &wrap_public_for(&owner_secret)).unwrap();
    coll.author_e2e_genesis(
        kb_id,
        &owner.fingerprint(),
        &owner_secret,
        &owner_pub,
        self_wrap,
        1000,
    );

    for (i, (principal, member)) in [
        (member_a_principal, member_a),
        (member_b_principal, member_b),
    ]
    .into_iter()
    .enumerate()
    {
        let member_secret = member.secret_bytes();
        let member_pub = member.public().to_bytes();
        let member_wrap_pub = wrap_public_for(&member_secret);
        let member_wrap = wrap_to_member(&key, &member_wrap_pub).unwrap();
        coll.author_member_admit(
            kb_id,
            principal,
            &member_pub,
            &member_wrap_pub,
            Role::Viewer,
            "member",
            member_wrap,
            &owner.fingerprint(),
            &owner_secret,
            &owner_pub,
            1001 + i as u64,
        );
    }
    let _ = coll.add_node(node_id, "");
    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
}

#[tokio::test]
async fn my_wrapped_key_returns_only_the_requesting_members_own_key_never_anothers() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member_a = Identity::generate("alice");
    let member_b = Identity::generate("bob");
    let member_a_principal = "oauth:alice@example.com";
    let member_b_principal = "oauth:bob@example.com";
    seed_e2e_kb_two_members(
        &doc_store,
        &owner,
        "two-member-kb",
        member_a_principal,
        &member_a,
        member_b_principal,
        &member_b,
        "n1",
    )
    .await;

    let a_result = extract_result(
        kb_query::dispatch(
            "kb/query.my_wrapped_key",
            &json!({"kb_id": "two-member-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_a_principal)),
            generous_limits(),
        )
        .await,
    );
    let b_result = extract_result(
        kb_query::dispatch(
            "kb/query.my_wrapped_key",
            &json!({"kb_id": "two-member-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_b_principal)),
            generous_limits(),
        )
        .await,
    );

    assert_eq!(a_result["applicable"], true);
    assert_eq!(b_result["applicable"], true);
    let a_key = a_result["wrapped_key"]
        .as_str()
        .expect("member A must receive a real wrapped key");
    let b_key = b_result["wrapped_key"]
        .as_str()
        .expect("member B must receive a real wrapped key");
    assert_ne!(
        a_key, b_key,
        "each member's wrap is bound to their own X25519 wrap key -- they must \
         never be byte-identical"
    );

    // The real property: A's response body must not contain B's key material
    // anywhere, and vice versa -- not just "the top-level field differs."
    let a_wire = serde_json::to_string(&a_result).unwrap();
    let b_wire = serde_json::to_string(&b_result).unwrap();
    assert!(
        !a_wire.contains(b_key),
        "member A's response must never contain member B's wrapped key"
    );
    assert!(
        !b_wire.contains(a_key),
        "member B's response must never contain member A's wrapped key"
    );
}

#[tokio::test]
async fn my_wrapped_key_on_unencrypted_kb_reports_not_applicable() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member_principal = "oauth:carol@example.com";
    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "plain-kb",
        Some((member_principal, Role::Viewer)),
        "n1",
        "Title",
        "Body",
        &[],
    )
    .await;

    let result = extract_result(
        kb_query::dispatch(
            "kb/query.my_wrapped_key",
            &json!({"kb_id": "plain-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(member_principal)),
            generous_limits(),
        )
        .await,
    );

    assert_eq!(
        result["applicable"], false,
        "an unencrypted KB must get an explicit 'not applicable', never a \
         null/garbage wrapped_key a naive client might mistake for a real \
         (empty) key: {result:?}"
    );
    assert!(
        result.get("wrapped_key").is_none(),
        "no wrapped_key field at all when not applicable, not a null one: {result:?}"
    );
}

#[tokio::test]
async fn my_wrapped_key_non_member_gets_the_same_denial_shape_as_every_other_kb_query_method() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member_a = Identity::generate("alice");
    seed_e2e_kb(
        &doc_store,
        &owner,
        "members-only-kb",
        "oauth:alice@example.com",
        &member_a,
        "n1",
        "Title",
        "Body",
    )
    .await;

    let stranger_wrapped_key = kb_query::dispatch(
        "kb/query.my_wrapped_key",
        &json!({"kb_id": "members-only-kb"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some("oauth:total-stranger@example.com")),
        generous_limits(),
    )
    .await;
    let stranger_get = kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": "members-only-kb", "node_id": "n1"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some("oauth:total-stranger@example.com")),
        generous_limits(),
    )
    .await;

    // Both fail, and with the exact same message -- the new endpoint doesn't
    // introduce a distinguishable denial shape (which would let a stranger
    // learn something about the KB by comparing the two error strings) for
    // an identical non-member access-gate failure.
    assert!(stranger_wrapped_key.is_err());
    assert!(stranger_get.is_err());
    assert_eq!(
        stranger_wrapped_key.unwrap_err().message,
        stranger_get.unwrap_err().message,
        "my_wrapped_key's non-member denial must match every other kb/query \
         method's existing non-member-facing error shape (ADR-053 precedent), \
         not introduce a new, distinguishable one"
    );
}

/// Build a `ValidatedPrincipal` directly — this file tests below the JWT
/// layer (see the module doc), so a real signed token isn't needed to
/// exercise `route_authenticated_request`'s own gating logic.
fn mae_mcp_test_principal(principal: &str) -> crate::oauth::ValidatedPrincipal {
    crate::oauth::ValidatedPrincipal {
        principal: principal.to_string(),
        audience: vec!["https://mae.example.com/mcp".to_string()],
        expires_at: 9_999_999_999,
        issuer: String::new(),
        subject: String::new(),
        credential: mae_daemon::oauth_self_issue::Credential::SelfIssued,
        kind: mae_daemon::oauth_self_issue::PrincipalKind::Agent,
        sign_in: None,
    }
}

// ---------------------------------------------------------------------------
// D1 -- network-surface parity: links, neighborhood, titles.
//
// These four gaps (`LinksFrom`, `LinksTo`, `Neighborhood`, `IdTitlePairs`) were
// silent give-ups in `RemoteHubQueryLayer`: `Ok(Vec::new())` / `Ok(None)`, so a
// caller could not tell "this node has no backlinks" from "the surface cannot
// answer that". A QueryOnly member consequently had no backlinks and no graph
// view at all. C1's capability model made the gaps countable; these close four.
// ---------------------------------------------------------------------------

/// Seed a KB whose manifest holds several nodes, each with its own document.
///
/// `seed_unencrypted_kb` seeds exactly one node, which cannot exercise a
/// BACKLINK -- that needs a second node pointing at the first.
async fn seed_multi_node_kb(
    doc_store: &DocStore,
    owner: &Arc<Identity>,
    kb_id: &str,
    principal: &str,
    nodes: &[(&str, &str, &[&str])],
) {
    doc_store.set_signer(Arc::clone(owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(principal, "member", Role::Viewer);
    for (id, title, _) in nodes {
        let _ = coll.add_node(id, title);
    }
    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    for (id, title, links) in nodes {
        let mut node = KbNodeDoc::new(id, title, "body", &[]);
        for l in *links {
            let _ = node.add_link(l);
        }
        doc_store
            .share_doc(
                &mae_sync::kb_node_doc_name(kb_id, id),
                &node.encode_state(),
                TEST_BY,
            )
            .await
            .unwrap();
    }
}

fn wide_limits() -> KbQueryLimits {
    KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 500,
        search_max_nodes: 500,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    }
}

/// The capability that did not exist: backlinks.
///
/// A selective oracle -- it pins that `c` (which points at `b`) is found while
/// `a` (which `b` points at) is NOT. A test that only asserted "non-empty" would
/// pass on an implementation that returned every node in the KB.
#[tokio::test]
async fn links_reports_both_directions_and_does_not_confuse_them() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let principal = "oauth:viewer@example.com";
    seed_multi_node_kb(
        &doc_store,
        &owner,
        "link-kb",
        principal,
        &[("a", "A", &[]), ("b", "B", &["a"]), ("c", "C", &["b"])],
    )
    .await;

    let result = extract_result(
        kb_query::dispatch(
            "kb/query.links",
            &json!({"kb_id": "link-kb", "node_id": "b"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            wide_limits(),
        )
        .await,
    );

    let from: Vec<&str> = result["links_from"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let to: Vec<&str> = result["links_to"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(from, vec!["a"], "b links out to a");
    assert_eq!(to, vec!["c"], "c links in to b");
    assert!(
        !to.contains(&"a"),
        "a is b's TARGET, not its source -- reporting it as a backlink would invert the edge"
    );
}

/// The attacker's case for a capped scan: a truncated backlink list must SAY it
/// is truncated.
///
/// Silence here is not a partial answer, it is a wrong one -- an empty
/// `links_to` reads as "nothing links here", which is exactly the conclusion a
/// caller would act on.
#[tokio::test]
async fn a_truncated_backlink_scan_says_so_rather_than_reading_as_no_backlinks() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let principal = "oauth:viewer@example.com";

    // Many nodes, and the ONE that links to the target is seeded last so a
    // truncated scan is guaranteed to miss it.
    let mut spec: Vec<(String, String, Vec<String>)> = (0..60)
        .map(|i| (format!("n{i}"), format!("N{i}"), Vec::new()))
        .collect();
    spec.push(("target".into(), "Target".into(), Vec::new()));
    spec.push(("pointer".into(), "Pointer".into(), vec!["target".into()]));
    let borrowed: Vec<(&str, &str, Vec<&str>)> = spec
        .iter()
        .map(|(a, b, c)| {
            (
                a.as_str(),
                b.as_str(),
                c.iter().map(|s| s.as_str()).collect(),
            )
        })
        .collect();
    let as_slices: Vec<(&str, &str, &[&str])> = borrowed
        .iter()
        .map(|(a, b, c)| (*a, *b, c.as_slice()))
        .collect();
    seed_multi_node_kb(&doc_store, &owner, "cap-kb", principal, &as_slices).await;

    let tight = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 5, // « the node count
        search_max_nodes: 5,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let result = extract_result(
        kb_query::dispatch(
            "kb/query.links",
            &json!({"kb_id": "cap-kb", "node_id": "target", "direction": "to"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            tight,
        )
        .await,
    );
    assert_eq!(
        result["truncated"], true,
        "a scan that stopped at the cap MUST report it -- an unflagged empty backlink \
         list is indistinguishable from a node that genuinely has none"
    );
}

/// B4: a search ranks the whole KB up to its own bound, not the 500 the
/// other scans stop at. 620 nodes in id order, and the only match is the
/// last: the default limits find it, and only a bound below its position
/// misses it, saying so.
#[tokio::test]
async fn search_reaches_a_match_past_the_five_hundredth_node() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let principal = "oauth:viewer@example.com";
    const N: usize = 620;
    let spec: Vec<(String, String)> = (0..N)
        .map(|i| {
            let title = if i == N - 1 {
                "Quetzal tardío".to_string()
            } else {
                format!("Página {i}")
            };
            (format!("n{i:04}"), title)
        })
        .collect();
    let nodes: Vec<(&str, &str, &[&str])> = spec
        .iter()
        .map(|(id, t)| (id.as_str(), t.as_str(), &[][..]))
        .collect();
    seed_multi_node_kb(&doc_store, &owner, "big-search", principal, &nodes).await;
    let run = |limits: KbQueryLimits| {
        let store = &doc_store;
        async move {
            extract_result(
                kb_query::dispatch(
                    "kb/query.search",
                    &json!({"kb_id": "big-search", "query": "quetzal tardio"}),
                    store,
                    crate::collab_handler::Caller::keyed(Some(principal)),
                    limits,
                )
                .await,
            )
        }
    };
    let d = KbQueryLimits::default();
    assert!(
        d.max_scan_nodes < N,
        "the other scans' cap must sit below the match"
    );
    let found = run(d).await;
    assert_eq!(
        found["results"][0]["id"],
        format!("n{:04}", N - 1),
        "{found}"
    );
    assert_eq!(
        (found["scanned"].as_u64(), &found["truncated"]),
        (Some(N as u64), &json!(false))
    );
    let capped = run(KbQueryLimits {
        search_max_nodes: N - 1,
        ..d
    })
    .await;
    assert_eq!(capped["results"], json!([]), "{capped}");
    assert_eq!(capped["truncated"], true);
}

/// An E2E KB cannot answer this server-side, and must say so rather than
/// returning an empty list that looks like a real answer.
#[tokio::test]
async fn an_e2e_kb_refuses_links_explicitly_instead_of_returning_empty() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let principal = "oauth:member@example.com";
    seed_e2e_kb(
        &doc_store,
        &owner,
        "e2e-kb",
        principal,
        &member,
        "n1",
        "Secret",
        "secret body",
    )
    .await;

    let result = extract_result(
        kb_query::dispatch(
            "kb/query.links",
            &json!({"kb_id": "e2e-kb", "node_id": "n1"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            wide_limits(),
        )
        .await,
    );
    assert_eq!(result["encryption"], "e2e");
    assert!(
        result["unavailable_reason"].is_string(),
        "the refusal must be stated (ADR-037's key-blind daemon), not implied by emptiness"
    );
    assert_eq!(result["links_from"].as_array().unwrap().len(), 0);

    // an unknown direction is refused here as on any KB, never answered
    // with the empty lists above (ADR-125 Amendment 1: "in" read as "none")
    let err = kb_query::dispatch(
        "kb/query.links",
        &json!({"kb_id": "e2e-kb", "node_id": "n1", "direction": "in"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some(principal)),
        wide_limits(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err.data.as_ref().unwrap()["kind"],
        "invalid_params",
        "{err:?}"
    );
    assert_eq!(err.data.as_ref().unwrap()["param"], "direction", "{err:?}");
}

/// Node ids in the neighbourhood of `a` at a given depth, for `nb-kb`.
async fn neighborhood_ids(doc_store: &DocStore, principal: &str, depth: u64) -> Vec<String> {
    let v = extract_result(
        kb_query::dispatch(
            "kb/query.neighborhood",
            &json!({"kb_id": "nb-kb", "node_id": "a", "depth": depth}),
            doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            wide_limits(),
        )
        .await,
    );
    v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n[0].as_str().unwrap().to_string())
        .collect()
}

/// Depth is a multiplier on the most expensive operation the surface has, so it
/// is clamped -- and the clamp is asserted, not assumed.
#[tokio::test]
async fn neighborhood_walks_outward_and_clamps_depth() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let principal = "oauth:viewer@example.com";
    seed_multi_node_kb(
        &doc_store,
        &owner,
        "nb-kb",
        principal,
        &[
            ("a", "A", &["b"]),
            ("b", "B", &["c"]),
            ("c", "C", &["d"]),
            ("d", "D", &[]),
            ("far", "Far", &[]),
        ],
    )
    .await;

    let at_1 = neighborhood_ids(&doc_store, principal, 1).await;
    assert!(
        at_1.contains(&"b".to_string()),
        "depth 1 reaches b: {at_1:?}"
    );
    assert!(
        !at_1.contains(&"far".to_string()),
        "an unconnected node must never appear: {at_1:?}"
    );

    let at_2 = neighborhood_ids(&doc_store, principal, 2).await;
    assert!(
        at_2.contains(&"c".to_string()),
        "depth 2 reaches c: {at_2:?}"
    );
    assert!(
        at_2.len() > at_1.len(),
        "a deeper walk must see more, or the depth parameter is decorative"
    );

    // An absurd depth is clamped rather than honoured.
    assert!(
        neighborhood_ids(&doc_store, principal, 99).await.len() <= 5,
        "depth must be clamped -- it multiplies a full backlink scan per hop"
    );
}

/// The bulk endpoint whose absence `RemoteHubQueryLayer::id_title_pairs`
/// correctly refused to work around with an N+1 loop.
#[tokio::test]
async fn titles_returns_the_manifest_in_one_call_and_caps_it() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let principal = "oauth:viewer@example.com";
    seed_multi_node_kb(
        &doc_store,
        &owner,
        "t-kb",
        principal,
        &[("a", "Alpha", &[]), ("b", "Beta", &[]), ("zz", "Zeta", &[])],
    )
    .await;

    let all = extract_result(
        kb_query::dispatch(
            "kb/query.titles",
            &json!({"kb_id": "t-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            wide_limits(),
        )
        .await,
    );
    let pairs = all["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 3);
    assert!(
        pairs.iter().any(|p| p[0] == "a" && p[1] == "Alpha"),
        "titles must come back with their ids, not just ids: {pairs:?}"
    );

    // A prefix filter, and a cap that reports itself.
    let tight = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 1,
        search_max_nodes: 1,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let capped = extract_result(
        kb_query::dispatch(
            "kb/query.titles",
            &json!({"kb_id": "t-kb"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            tight,
        )
        .await,
    );
    assert_eq!(capped["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(
        capped["truncated"], true,
        "a capped listing must say so rather than looking like a complete KB"
    );
}

/// Access control is not bypassed by the new methods -- the whole point of
/// routing them through `load_gated`.
#[tokio::test]
async fn the_new_endpoints_refuse_a_non_member() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    seed_multi_node_kb(
        &doc_store,
        &owner,
        "priv-kb",
        "oauth:member@example.com",
        &[("a", "A", &["b"]), ("b", "B", &[])],
    )
    .await;

    for (method, params) in [
        (
            "kb/query.links",
            json!({"kb_id": "priv-kb", "node_id": "a"}),
        ),
        (
            "kb/query.neighborhood",
            json!({"kb_id": "priv-kb", "node_id": "a"}),
        ),
        ("kb/query.titles", json!({"kb_id": "priv-kb"})),
        ("kb/query.list", json!({"kb_id": "priv-kb"})),
    ] {
        let outcome = kb_query::dispatch(
            method,
            &params,
            &doc_store,
            crate::collab_handler::Caller::keyed(Some("oauth:stranger@example.com")),
            wide_limits(),
        )
        .await;
        assert!(
            outcome.is_err(),
            "{method} must refuse a principal with no membership"
        );
    }
}

// ---------------------------------------------------------------------------
// ADR-111 P1: search truncation is reported.
//
// `kb/query.search` scans at most `max_scan_nodes` nodes. Before this, a scan
// that stopped at the cap returned `{results, scanned}` with nothing saying
// the KB was larger than what was looked at -- so "no hits" from a partial
// scan read exactly like "no hits in this KB". `links`/`titles`/`agenda`/
// `health` already carried `truncated`; search was the odd one out.
// ---------------------------------------------------------------------------

/// Seed `n` nodes that ALL match `"needle"`, so every node the scan skips is a
/// hit the caller did not get -- truncation here genuinely hides results.
async fn seed_n_matching_nodes(doc_store: &DocStore, kb_id: &str, principal: &str, n: usize) {
    let owner = Arc::new(Identity::generate("owner"));
    let ids: Vec<String> = (0..n).map(|i| format!("m{i}")).collect();
    let spec: Vec<(&str, &str, &[&str])> = ids
        .iter()
        .map(|id| (id.as_str(), "needle title", &[] as &[&str]))
        .collect();
    seed_multi_node_kb(doc_store, &owner, kb_id, principal, &spec).await;
}

async fn search_with(
    doc_store: &DocStore,
    kb_id: &str,
    principal: &str,
    max_scan_nodes: usize,
    limit: usize,
) -> serde_json::Value {
    let limits = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes,
        search_max_nodes: max_scan_nodes,
        max_search_results: 1_000,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    extract_result(
        kb_query::dispatch(
            "kb/query.search",
            &json!({"kb_id": kb_id, "query": "needle", "limit": limit}),
            doc_store,
            crate::collab_handler::Caller::keyed(Some(principal)),
            limits,
        )
        .await,
    )
}

/// The attacker's case: a KB larger than the scan cap must SAY the answer is
/// partial. Several (size, cap) pairs, including both sides of the boundary
/// (`n == cap` is complete, `n == cap + 1` is not), so the flag cannot be
/// satisfied by a constant or by an off-by-one comparison.
#[tokio::test]
async fn a_search_that_stops_at_the_scan_cap_reports_truncated() {
    let principal = "oauth:viewer@example.com";
    for (n, cap, want_truncated) in [
        (7usize, 3usize, true),
        (5, 4, true),
        (5, 5, false),
        (4, 9, false),
        (12, 11, true),
    ] {
        let doc_store = fresh_doc_store().await;
        seed_n_matching_nodes(&doc_store, "cap-kb", principal, n).await;
        let result = search_with(&doc_store, "cap-kb", principal, cap, 1_000).await;
        let hits = result["results"].as_array().unwrap().len();
        assert_eq!(
            result["truncated"],
            json!(want_truncated),
            "n={n} cap={cap}: every node matches, so {hits} hit(s) of {n} is {} -- got {result}",
            if want_truncated {
                "partial"
            } else {
                "complete"
            }
        );
        assert_eq!(
            hits,
            n.min(cap),
            "n={n} cap={cap}: the flag must describe the real result"
        );
        assert_eq!(
            result["total"],
            json!(n),
            "n={n} cap={cap}: total is the manifest size"
        );
    }
}

/// A search ranks every node up to the cap, so its `limit` never ends the
/// scan: the page holds `limit` hits, `matched` counts them all, and
/// `next_offset` says where the rest start. Not truncated: the cap was not
/// reached, so nothing went unexamined.
#[tokio::test]
async fn a_search_examines_past_its_limit_and_pages_the_rest() {
    let principal = "oauth:viewer@example.com";
    let doc_store = fresh_doc_store().await;
    seed_n_matching_nodes(&doc_store, "big-kb", principal, 9).await;
    let result = search_with(&doc_store, "big-kb", principal, 20, 2).await;
    assert_eq!(result["results"].as_array().unwrap().len(), 2, "{result}");
    assert_eq!(
        result["scanned"],
        json!(9),
        "every node, not the first two: {result}"
    );
    assert_eq!(result["matched"], json!(9), "{result}");
    assert_eq!(result["next_offset"], json!(2), "{result}");
    assert_eq!(
        result["truncated"],
        json!(false),
        "the cap was not reached: {result}"
    );
}

// ---- Package I: kb/query.get carries ADR-093's typed fields and the whole body ----

/// Set schema-v2 fields on a seeded node through `KbNodeDoc`'s own setters,
/// applied as real updates (what an editor's edit would send).
async fn set_typed_fields(doc_store: &DocStore, kb_id: &str, node_id: &str) {
    let name = mae_sync::kb_node_doc_name(kb_id, node_id);
    let state = doc_store.encode_state(&name).await.unwrap();
    let mut node = KbNodeDoc::from_bytes(&state).unwrap();
    let props: std::collections::HashMap<String, String> = [
        ("ROLE".to_string(), "atom".to_string()),
        ("CUSTOM".to_string(), "x y".to_string()),
    ]
    .into_iter()
    .collect();
    for update in [
        node.set_kind(Some("concept")),
        node.set_todo_state(Some("TODO")),
        node.set_priority(Some("A")),
        node.set_aliases(&["First alias".to_string(), "Second".to_string()]),
        node.set_properties(&props),
    ] {
        doc_store
            .apply_update(&name, &update, None, TEST_BY)
            .await
            .unwrap();
    }
}

async fn get_as_viewer(
    doc_store: &DocStore,
    kb_id: &str,
    limits: KbQueryLimits,
) -> serde_json::Value {
    extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": kb_id, "node_id": "n1"}),
            doc_store,
            crate::collab_handler::Caller::keyed(Some("oauth:viewer@example.com")),
            limits,
        )
        .await,
    )
}

#[tokio::test]
async fn kb_query_get_returns_the_schema_v2_typed_fields() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer = Some(("oauth:viewer@example.com", Role::Viewer));
    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "typed-kb",
        viewer,
        "n1",
        "T",
        "body",
        &[],
    )
    .await;
    set_typed_fields(&doc_store, "typed-kb", "n1").await;

    let r = get_as_viewer(&doc_store, "typed-kb", KbQueryLimits::default()).await;
    assert_eq!(r["kind"], "concept");
    assert_eq!(r["todo_state"], "TODO");
    assert_eq!(r["priority"], "A");
    assert_eq!(r["aliases"], json!(["First alias", "Second"]));
    assert_eq!(r["properties"], json!({"ROLE": "atom", "CUSTOM": "x y"}));
    assert!(r["schema_v"].as_i64().unwrap() >= 2, "{r}");
    assert_eq!(
        (r["title"].as_str(), r["body"].as_str()),
        (Some("T"), Some("body"))
    );
}

/// A node that never set the typed fields reads them as absent (null, empty),
/// not as an error and not as invented defaults: ADR-093's tolerant reader.
#[tokio::test]
async fn kb_query_get_reads_unset_typed_fields_as_absent() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer = Some(("oauth:viewer@example.com", Role::Viewer));
    seed_unencrypted_kb(
        &doc_store,
        &owner,
        "plain-kb",
        viewer,
        "n1",
        "T",
        "body",
        &[],
    )
    .await;

    let r = get_as_viewer(&doc_store, "plain-kb", KbQueryLimits::default()).await;
    for field in ["kind", "todo_state", "priority"] {
        assert!(r[field].is_null(), "{field}: {r}");
    }
    assert_eq!(r["aliases"], json!([]));
    assert_eq!(r["properties"], json!({}));
    assert!(r["schema_v"].is_i64(), "{r}");
}

/// The default cap returns a node as large as the largest one measured in
/// real KBs (320 KB) whole. The old 64 KiB default truncated it, and a reader
/// refuses to render a truncated body.
#[tokio::test]
async fn kb_query_get_returns_a_large_real_sized_note_whole_by_default() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let viewer = Some(("oauth:viewer@example.com", Role::Viewer));
    let body = "one line of a long reference note\n".repeat(10_000); // 340,000 bytes
    seed_unencrypted_kb(&doc_store, &owner, "big-kb", viewer, "n1", "T", &body, &[]).await;

    let r = get_as_viewer(&doc_store, "big-kb", KbQueryLimits::default()).await;
    assert_eq!(r["body_truncated"], false);
    assert_eq!(r["body"].as_str().unwrap().len(), body.len());
}

// ---- kb/query.list: typed fields and a version per node, a page at a time ----

pub(super) const LIST_VIEWER: &str = "oauth:viewer@example.com";

/// A KB with nodes `n1`..`n{count}` (manifest and documents), plus manifest
/// entries in `dangling` that have no document.
pub(super) async fn seed_listed_kb(
    doc_store: &DocStore,
    kb_id: &str,
    count: usize,
    dangling: &[&str],
) {
    let owner = Arc::new(Identity::generate("owner"));
    doc_store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(LIST_VIEWER, "member", Role::Viewer);
    for i in 1..=count {
        let _ = coll.add_node(&format!("n{i}"), &format!("Node {i}"));
    }
    for id in dangling {
        let _ = coll.add_node(id, "listed, never written");
    }
    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    for i in 1..=count {
        let id = format!("n{i}");
        let node = KbNodeDoc::new(&id, &format!("Node {i}"), "body", &[]);
        doc_store
            .share_doc(
                &mae_sync::kb_node_doc_name(kb_id, &id),
                &node.encode_state(),
                TEST_BY,
            )
            .await
            .unwrap();
    }
}

async fn list_page(
    doc_store: &DocStore,
    kb_id: &str,
    after: Option<&str>,
    limit: u64,
    limits: KbQueryLimits,
) -> serde_json::Value {
    let mut params = json!({"kb_id": kb_id, "limit": limit});
    if let Some(a) = after {
        params["after"] = json!(a);
    }
    extract_result(
        kb_query::dispatch(
            "kb/query.list",
            &params,
            doc_store,
            crate::collab_handler::Caller::keyed(Some(LIST_VIEWER)),
            limits,
        )
        .await,
    )
}

async fn list_all(doc_store: &DocStore, kb_id: &str, limit: u64) -> Vec<serde_json::Value> {
    let (mut out, mut after) = (Vec::new(), None::<String>);
    for _ in 0..100 {
        let page = list_page(doc_store, kb_id, after.as_deref(), limit, wide_limits()).await;
        out.extend(page["nodes"].as_array().unwrap().iter().cloned());
        match page["next_after"].as_str() {
            Some(a) => after = Some(a.to_string()),
            None => return out,
        }
    }
    panic!("pagination did not end");
}

#[tokio::test]
async fn kb_query_list_pages_cover_every_node_once_in_order() {
    let doc_store = fresh_doc_store().await;
    seed_listed_kb(&doc_store, "list-kb", 5, &[]).await;
    let nodes = list_all(&doc_store, "list-kb", 2).await;
    let ids: Vec<&str> = nodes.iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["n1", "n2", "n3", "n4", "n5"]);
    assert!(nodes
        .iter()
        .all(|n| n["version"].is_string() && n["title"].is_string()));
    assert!(
        nodes.iter().all(|n| n.get("body").is_none()),
        "list must not carry bodies"
    );
}

/// A poll sees exactly what changed: after one node's TODO state changes,
/// only its version moves, and `get` reports the same version `list` does.
#[tokio::test]
async fn kb_query_list_versions_move_only_for_the_node_that_changed() {
    let doc_store = fresh_doc_store().await;
    seed_listed_kb(&doc_store, "poll-kb", 4, &[]).await;
    let before = list_all(&doc_store, "poll-kb", 10).await;

    let name = mae_sync::kb_node_doc_name("poll-kb", "n3");
    let mut n3 = KbNodeDoc::from_bytes(&doc_store.encode_state(&name).await.unwrap()).unwrap();
    let update = n3.set_todo_state(Some("DONE"));
    doc_store
        .apply_update(&name, &update, None, TEST_BY)
        .await
        .unwrap();

    let after = list_all(&doc_store, "poll-kb", 10).await;
    for (b, a) in before.iter().zip(&after) {
        let changed = b["version"] != a["version"];
        assert_eq!(
            changed,
            a["id"] == "n3",
            "{} version changed: {changed}",
            a["id"]
        );
    }
    assert_eq!(after[2]["todo_state"], "DONE");
    let got = extract_result(
        kb_query::dispatch(
            "kb/query.get",
            &json!({"kb_id": "poll-kb", "node_id": "n3"}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(LIST_VIEWER)),
            wide_limits(),
        )
        .await,
    );
    assert_eq!(got["version"], after[2]["version"]);
}

/// A manifest entry whose document cannot be read is reported, never
/// silently left out (a reader would take it as deleted).
#[tokio::test]
async fn kb_query_list_reports_a_listed_node_it_cannot_read() {
    let doc_store = fresh_doc_store().await;
    seed_listed_kb(&doc_store, "dangling-kb", 2, &["n9"]).await;
    let nodes = list_all(&doc_store, "dangling-kb", 10).await;
    let n9 = nodes.iter().find(|n| n["id"] == "n9").expect("n9 left out");
    assert_eq!(n9["unavailable"], true);
}

/// The page size is bounded by `max_scan_nodes`, whatever the client asks.
#[tokio::test]
async fn kb_query_list_page_size_is_capped_by_the_scan_limit() {
    let doc_store = fresh_doc_store().await;
    seed_listed_kb(&doc_store, "cap-kb", 5, &[]).await;
    let tight = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 2,
        search_max_nodes: 2,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let page = list_page(&doc_store, "cap-kb", None, 1000, tight).await;
    assert_eq!(page["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(page["next_after"], "n2");
}

/// A hub KB `kb_id` whose node documents are `nodes`' `Node::to_crdt_doc`,
/// as the editor's `kb_share` writes them.
async fn share_from_editor(
    doc_store: &DocStore,
    owner: &Arc<Identity>,
    kb_id: &str,
    nodes: &[mae_kb::Node],
) {
    doc_store.set_signer(Arc::clone(owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    for n in nodes {
        let _ = coll.add_node(&n.id, &n.title);
    }
    doc_store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    for n in nodes {
        doc_store
            .share_doc(
                &mae_sync::kb_node_doc_name(kb_id, &n.id),
                &n.to_crdt_doc().unwrap().encode_state(),
                TEST_BY,
            )
            .await
            .unwrap();
    }
}

/// The `(src, dst)` of each `[src, dst, …]` edge of a response.
fn edge_pairs(edges: &serde_json::Value) -> std::collections::BTreeSet<(String, String)> {
    edges
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e[0].as_str().unwrap().to_string(),
                e[1].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// #1119, the editor's path: a KB whose node documents come from
/// `Node::to_crdt_doc` (as `kb_share` writes them) serves the edges its text
/// declares, the same set the editor's store derives for the same nodes.
#[tokio::test]
async fn a_kb_shared_from_the_editor_serves_the_edges_its_text_declares() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let (a, b, c) = ("ed-a", "ed-b", "ed-c");
    let nodes = [
        mae_kb::Node::new(
            a,
            "A",
            mae_kb::NodeKind::Note,
            format!("See [[{b}|b]] and [[id:{c}][c]].\n"),
        ),
        mae_kb::Node::new(
            b,
            "B",
            mae_kb::NodeKind::Note,
            format!("Back to [[{a}]].\n"),
        ),
        mae_kb::Node::new(c, "C", mae_kb::NodeKind::Note, "Nothing.\n"),
    ];
    share_from_editor(&doc_store, &owner, "shared-kb", &nodes).await;
    let want: std::collections::BTreeSet<(String, String)> = nodes
        .iter()
        .flat_map(|n| mae_kb::node_edges(n, mae_kb::PropertyEdgeReading::Declared))
        .map(|l| (l.src, l.dst))
        .collect();
    assert_eq!(want.len(), 3, "fixture: three edges in the text");
    let fp = owner.fingerprint();
    let ask = |method: &'static str, params: serde_json::Value| {
        let (doc_store, fp) = (&doc_store, fp.clone());
        async move {
            extract_result(
                kb_query::dispatch(
                    method,
                    &params,
                    doc_store,
                    crate::collab_handler::Caller::keyed(Some(&fp)),
                    generous_limits(),
                )
                .await,
            )
        }
    };
    let graph = ask("kb/query.graph", json!({"kb_id": "shared-kb"})).await;
    assert_eq!(edge_pairs(&graph["edges"]), want);
    // Neighborhood: the same edges around A, both directions.
    let hood = ask(
        "kb/query.neighborhood",
        json!({"kb_id": "shared-kb", "node_id": a}),
    )
    .await;
    let around: std::collections::BTreeSet<(String, String)> = want
        .iter()
        .filter(|(s, d)| s == a || d == a)
        .cloned()
        .collect();
    assert_eq!(edge_pairs(&hood["edges"]), around);
}

/// ADR-121 T11b: the daemon cannot read an E2E KB's content, so it derives
/// no map from one; it says so rather than serving an empty model.
#[tokio::test]
async fn an_e2e_kb_refuses_a_floor_model() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let principal = "oauth:member@example.com";
    seed_e2e_kb(
        &doc_store,
        &owner,
        "e2e-kb",
        principal,
        &member,
        "n1",
        "Secret",
        "secret body",
    )
    .await;
    let e = kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": "e2e-kb"}),
        &doc_store,
        crate::collab_handler::Caller::keyed(Some(principal)),
        wide_limits(),
    )
    .await
    .unwrap_err();
    assert!(e.message.contains("end-to-end"), "{}", e.message);
}
