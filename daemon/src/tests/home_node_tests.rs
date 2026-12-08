//! `home_node` in `kb/query.capabilities` (ADR-119 Amendment 2 B3, for the
//! browser client): the operator's declared home page, named only when it
//! reads for the caller, through the real `route_authenticated_request`.

use std::sync::Arc;

use mae_mcp::identity::Identity;
use mae_mcp::protocol::JsonRpcRequest;
use mae_sync::kb::Role;
use serde_json::json;

use super::kb_query_error_kind_tests::{config, principal};
use super::kb_query_tests::{fresh_doc_store, seed_unencrypted_kb};

const VIEWER: &str = "oauth:viewer@example.com";

async fn capabilities(
    store: &Arc<mae_daemon::doc_store::DocStore>,
    home: &[(&str, &str)],
    who: &str,
) -> serde_json::Value {
    let mut c = config(true);
    c.site_home = home
        .iter()
        .map(|(k, n)| (k.to_string(), n.to_string()))
        .collect();
    let rpc = JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id: json!(1),
        method: "kb/query.capabilities".to_string(),
        params: Some(json!({"kb_id": "kb1"})),
    };
    crate::oauth::route_authenticated_request(
        Some(rpc),
        &c,
        Some(store),
        &principal(who),
        &mae_daemon::quota::NoQuota,
    )
    .await
}

/// Named when the declared node reads; absent when none is declared, when
/// another KB's is, when the declared id is no node of this KB, and for a
/// caller the KB does not admit, whose refusal is unchanged. Kills dropping
/// the readability check, and reading the declaration by the wrong KB.
#[tokio::test]
async fn home_node_is_named_only_when_the_caller_can_open_it() {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Some((VIEWER, Role::Viewer));
    seed_unencrypted_kb(&store, &owner, "kb1", member, "n1", "Home", "B", &[]).await;

    let got = capabilities(&store, &[("kb1", "n1")], VIEWER).await;
    assert_eq!(got["result"]["home_node"], "n1", "{got}");

    for home in [
        &[][..],
        &[("kb2", "n1")][..],
        &[("kb1", "no-such-node")][..],
    ] {
        let got = capabilities(&store, home, VIEWER).await;
        assert!(got["result"].is_object(), "{got}");
        assert!(got["result"].get("home_node").is_none(), "{home:?}: {got}");
    }

    let stranger = "oauth:stranger@example.com";
    let declared = capabilities(&store, &[("kb1", "n1")], stranger).await;
    let none = capabilities(&store, &[], stranger).await;
    assert_eq!(
        declared, none,
        "a non-member's refusal says nothing of the home"
    );
    assert_eq!(
        declared["error"]["data"]["kind"], "not_member",
        "{declared}"
    );
}

/// The case the check exists for: a reader of a review-enabled KB has the
/// published view only (ADR-113 Amendment 5), so a home never published is
/// not named to it, while the owner, who has the working view, gets it.
/// Kills a check that reads the home in the working view, or one that asks
/// only whether the node exists.
#[tokio::test]
async fn an_unpublished_home_is_not_named_to_a_reader_of_a_reviewed_kb() {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Some((VIEWER, Role::Viewer));
    seed_unencrypted_kb(&store, &owner, "kb1", member, "n1", "Home", "B", &[]).await;
    let review = json!({"kb_id": "kb1", "review_enabled": true});
    let limits = mae_daemon::kb_query::KbQueryLimits::default();
    let by = principal(&owner.fingerprint());
    mae_daemon::review::dispatch("kb/review.set_policy", &review, &store, &by, limits)
        .await
        .unwrap();

    let got = capabilities(&store, &[("kb1", "n1")], VIEWER).await;
    assert!(got["result"].is_object(), "{got}");
    assert!(got["result"].get("home_node").is_none(), "{got}");
    let got = capabilities(&store, &[("kb1", "n1")], &owner.fingerprint()).await;
    assert_eq!(
        got["result"]["home_node"], "n1",
        "the owner's working view: {got}"
    );
}
