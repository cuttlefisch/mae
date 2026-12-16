//! `kb/query.*` is no oracle for which KB ids exist. To a signed-in caller
//! who is not a member, a KB that does not exist, one they are not a member
//! of, and one not shared over this transport are refused with one identical
//! error, from every method. A member keeps the distinct refusals, and the
//! operator (no principal) keeps `kb_not_found`.

use std::sync::Arc;

use mae_daemon::collab_handler::Caller;
use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query::{self, KbQueryLimits};
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use super::kb_query_tests::fresh_doc_store;
use super::site_tests::BY;

const MEMBER: &str = "member-fingerprint";
const STRANGER: &str = "stranger-fingerprint";

/// Every `kb/query` method about one KB.
const METHODS: &[&str] = &[
    "kb/query.agenda",
    "kb/query.capabilities",
    "kb/query.floor_model",
    "kb/query.get",
    "kb/query.graph",
    "kb/query.health",
    "kb/query.links",
    "kb/query.list",
    "kb/query.my_wrapped_key",
    "kb/query.neighborhood",
    "kb/query.resolve",
    "kb/query.revisions",
    "kb/query.search",
    "kb/query.titles",
];

/// A plaintext KB, shared over `transport` only, with `MEMBER` a viewer and
/// one node `n1`.
async fn kb(store: &DocStore, kb_id: &str, transport: TransportPolicy) {
    let owner = Arc::new(Identity::generate("owner"));
    store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(transport);
    coll.upsert_member(MEMBER, "m", Role::Viewer);
    let _ = coll.add_node("n1", "One");
    store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), BY)
        .await
        .unwrap();
    let node = KbNodeDoc::new("n1", "One", "Body.\n", &[]);
    let name = mae_sync::kb_node_doc_name(kb_id, "n1");
    store
        .share_doc(&name, &node.encode_state(), BY)
        .await
        .unwrap();
}

async fn estate() -> Arc<DocStore> {
    let store = fresh_doc_store().await;
    kb(&store, "kb-hub", TransportPolicy::Hub).await;
    kb(&store, "kb-mesh", TransportPolicy::P2p).await;
    store
}

/// Every parameter any method reads, so the gate is what answers.
fn params(kb_id: &str) -> Value {
    json!({"kb_id": kb_id, "node_id": "n1", "id": "n1", "query": "one", "q": "one",
           "ids": ["n1"], "target": "n1", "name": "One"})
}

/// The error `who` gets from `method` on `kb_id`, with the id written as
/// `<kb>` so answers about different KBs compare.
async fn refusal(store: &DocStore, method: &str, kb_id: &str, who: Option<&str>) -> Value {
    let caller = Caller::keyed(who);
    let p = params(kb_id);
    let r = kb_query::dispatch(method, &p, store, caller, KbQueryLimits::default());
    let e = r
        .await
        .expect_err(&format!("{method} on {kb_id} answered {who:?}"));
    let text = serde_json::to_string(&e).unwrap().replace(kb_id, "<kb>");
    serde_json::from_str(&text).unwrap()
}

fn kind(e: &Value) -> &str {
    e["data"]["kind"].as_str().unwrap_or("")
}

/// A stranger gets one answer about a missing KB, a KB they are not a member
/// of, and a KB not shared over the hub: kind, code, message and data, from
/// every method. Kills: answering `kb_not_found` for a missing KB, and
/// `transport_forbidden` to a non-member.
#[tokio::test]
async fn a_stranger_cannot_tell_a_missing_kb_from_one_they_cannot_read() {
    let store = estate().await;
    // The control: the KBs exist, and their member reads one, so the
    // answers compared below are the gate's, not an empty store's.
    let caller = Caller::keyed(Some(MEMBER));
    let p = params("kb-hub");
    let got = kb_query::dispatch("kb/query.get", &p, &store, caller, KbQueryLimits::default());
    assert_eq!(got.await.unwrap()["title"], "One");
    for method in METHODS {
        let missing = refusal(&store, method, "kb-missing", Some(STRANGER)).await;
        let hub = refusal(&store, method, "kb-hub", Some(STRANGER)).await;
        let mesh = refusal(&store, method, "kb-mesh", Some(STRANGER)).await;
        assert_eq!(kind(&hub), "not_member", "{method}: {hub}");
        assert_eq!(missing, hub, "{method}: a missing KB");
        assert_eq!(mesh, hub, "{method}: a KB not shared over the hub");
    }
}

/// The fold is for strangers only. A member keeps `transport_forbidden` on a
/// KB not shared over the hub, and the operator keeps `kb_not_found`. Kills:
/// folding for every caller, and refusing a member as a stranger.
#[tokio::test]
async fn a_member_and_the_operator_keep_the_distinct_refusals() {
    let store = estate().await;
    for method in METHODS {
        // The review gate answers every refusal alike, to members and the
        // operator too (`review::not_admitted`, pinned by
        // `review/tests/gate_tests.rs`), so it has no distinct refusal to keep.
        if *method == "kb/query.revisions" {
            continue;
        }
        let mesh = refusal(&store, method, "kb-mesh", Some(MEMBER)).await;
        assert_eq!(kind(&mesh), "transport_forbidden", "{method}: {mesh}");
        let missing = refusal(&store, method, "kb-missing", None).await;
        assert_eq!(kind(&missing), "kb_not_found", "{method}: {missing}");
    }
    // The positive control: the member reads the hub KB.
    let caller = Caller::keyed(Some(MEMBER));
    let p = params("kb-hub");
    let got = kb_query::dispatch("kb/query.get", &p, &store, caller, KbQueryLimits::default());
    assert_eq!(got.await.unwrap()["title"], "One");
}
