//! ADR-116 D7: the history reads (`list`, `get`, `diff`, `verify`) on the
//! HTTPS listener, through the real `route_authenticated_request`, gated as
//! on `/ws`; the writes are not served there.

use std::sync::Arc;

use mae_mcp::identity::Identity;
use mae_mcp::protocol::JsonRpcRequest;
use mae_sync::kb::history::VersionKind;
use mae_sync::kb::Role;
use serde_json::json;

use super::kb_query_error_kind_tests::{config, principal};
use super::kb_query_tests::{fresh_doc_store, seed_unencrypted_kb};

const VIEWER: &str = "oauth:viewer@example.com";

async fn call(
    store: &Arc<mae_daemon::doc_store::DocStore>,
    who: &str,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    let rpc = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: json!(1),
        method: method.to_string(),
        params: Some(params),
    };
    crate::oauth::route_authenticated_request(
        Some(rpc),
        &config(true),
        Some(store),
        &principal(who),
        &mae_daemon::quota::NoQuota,
    )
    .await
}

fn kind(v: &serde_json::Value) -> &str {
    v["error"]["data"]["kind"].as_str().unwrap_or("")
}

#[tokio::test]
async fn history_reads_are_served_over_https_and_writes_are_not() {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Some((VIEWER, Role::Viewer));
    seed_unencrypted_kb(&store, &owner, "kb1", member, "n1", "T", "B", &[]).await;
    let named = Some("v1".to_string());
    store
        .history_checkpoint("kb1", "n1", VersionKind::Named, named, None)
        .await
        .unwrap()
        .expect("a version");
    let node = json!({"kb_id": "kb1", "node_id": "n1"});

    let list = call(&store, VIEWER, "kb/history.list", node.clone()).await;
    assert_eq!(list["result"]["versions"][0]["name"], "v1", "{list}");
    let get = call(
        &store,
        VIEWER,
        "kb/history.get",
        json!({"kb_id": "kb1", "node_id": "n1", "seq": 1}),
    )
    .await;
    assert_eq!(get["result"]["content"]["title"], "T", "{get}");
    assert_eq!(get["result"]["verification"]["ok"], true, "{get}");
    let diff = json!({"kb_id": "kb1", "node_id": "n1", "from": 1, "to": 1});
    let diff = call(&store, VIEWER, "kb/history.diff", diff).await;
    assert!(diff["result"]["changes"].is_array(), "{diff}");
    let verify = call(&store, VIEWER, "kb/history.verify", json!({"kb_id": "kb1"})).await;
    assert!(verify.get("result").is_some(), "{verify}");

    let stranger = call(
        &store,
        "oauth:stranger@example.com",
        "kb/history.list",
        node.clone(),
    )
    .await;
    assert_eq!(kind(&stranger), "not_member", "{stranger}");

    let owner_fp = owner.fingerprint();
    for method in ["kb/history.checkpoint", "kb/history.rollback"] {
        let mut p = node.clone();
        p["name"] = json!("over https");
        let r = call(&store, &owner_fp, method, p).await;
        assert!(
            r.get("result").is_none(),
            "{method} is not served over HTTPS: {r}"
        );
    }
    assert_eq!(
        store.history_list("kb1", "n1").await.unwrap().len(),
        1,
        "nothing was written"
    );
}
