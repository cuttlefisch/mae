//! G2.1: `kb/query.resolve {kb_id, node_id}` names the node an id stands for in a
//! seeded KB, by the node's own id or a headline id inside it, without its
//! content: `{node_id, anchor}`.
//!
//! The attacker's case: an id the caller may not see (a node of another KB
//! on this daemon, or a headline inside one) is answered exactly as an id no
//! node holds, and exactly as `kb/query.get` answers it; a caller refused the
//! KB is refused whatever the id.

use mae_mcp::identity::Identity;
use mae_mcp::protocol::McpError;
use serde_json::{json, Value};

use super::anchor_tests::{note, A, C};
use super::apply_tests::{fixture_repo, seeded, target, KB};
use crate::doc_store::DocStore;
use crate::kb_query::{self, KbQueryLimits};
use crate::seed::*;

const OTHER: &str = "other";

async fn call(
    store: &DocStore,
    who: &Identity,
    method: &str,
    kb: &str,
    id: &str,
) -> Result<Value, McpError> {
    let fp = who.fingerprint();
    kb_query::dispatch(
        method,
        &json!({"kb_id": kb, "node_id": id}),
        store,
        crate::collab_handler::Caller::keyed(Some(&fp)),
        KbQueryLimits::default(),
    )
    .await
}

async fn resolve(store: &DocStore, who: &Identity, kb: &str, id: &str) -> Result<Value, McpError> {
    call(store, who, "kb/query.resolve", kb, id).await
}

/// A refusal as a client sees it, its message without the id asked for, so
/// two refusals of different ids compare byte for byte.
fn bytes(e: &McpError, id: &str) -> String {
    serde_json::to_string(&serde_json::to_value(e).unwrap())
        .unwrap()
        .replace(id, "<id>")
}

/// A refusal's code and data: what a client acts on, and the fixture holds.
fn shape(e: &McpError) -> Value {
    let mut v = serde_json::to_value(e).unwrap();
    v.as_object_mut().unwrap().remove("message");
    v
}

/// KB `KB` holds A (headlines `step:1`, `step:2`); KB `OTHER`, owned by
/// someone else, holds C (headline `secret:1`).
async fn two_kbs() -> (std::sync::Arc<DocStore>, std::sync::Arc<Identity>, Identity) {
    let mine = vec![("notes/a.org", note(A, "Alpha", &["step:1", "step:2"]))];
    let (store, owner, _) = seeded(&fixture_repo(&mine)).await;
    let theirs = fixture_repo(&[("notes/c.org", note(C, "Secret Title", &["secret:1"]))]);
    let plan = theirs.plan("v1");
    let hash = plan.plan_hash().unwrap();
    let stranger = Identity::generate("stranger");
    let t = ApplyTarget {
        kb_id: OTHER,
        ..target(&stranger, &hash)
    };
    apply(&store, &plan, &t).await.unwrap();
    (store, owner, stranger)
}

/// A node's own id resolves to itself with no anchor; a headline id to the
/// node holding it, with the id as `anchor`; nothing else is in the answer
/// but `served`, the copy it names (ADR-113 Amendment 9 D3).
/// Kills: the anchor dropped from the answer (`anchor-dropped`).
#[tokio::test]
async fn an_id_resolves_to_its_node_and_a_headline_id_to_the_node_holding_it() {
    let (store, owner, _) = two_kbs().await;
    assert_eq!(
        resolve(&store, &owner, KB, A).await.unwrap(),
        json!({"node_id": A, "anchor": null, "served": "working"})
    );
    for step in ["step:1", "step:2"] {
        assert_eq!(
            resolve(&store, &owner, KB, step).await.unwrap(),
            json!({"node_id": A, "anchor": step, "served": "working"})
        );
    }
    let e = resolve(&store, &owner, KB, "nothing:here")
        .await
        .unwrap_err();
    assert_eq!(shape(&e)["data"]["kind"], "node_not_in_kb");
}

/// Missing and forbidden are one answer. In the caller's own KB, another
/// KB's node id and another KB's headline id are refused byte for byte as an
/// id no node holds, and as `kb/query.get` refuses each; in a KB the caller
/// may not read, every id is refused alike. No answer carries the other
/// KB's node or title. The four answers are mae-web's fixture.
#[tokio::test]
async fn missing_and_forbidden_ids_are_one_answer() {
    let (store, owner, stranger) = two_kbs().await;
    let missing = resolve(&store, &owner, KB, "nothing:here")
        .await
        .unwrap_err();
    for forbidden in [C, "secret:1"] {
        let e = resolve(&store, &owner, KB, forbidden).await.unwrap_err();
        assert_eq!(
            bytes(&e, forbidden),
            bytes(&missing, "nothing:here"),
            "{forbidden}"
        );
        let got = call(&store, &owner, "kb/query.get", KB, forbidden).await;
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::to_value(got.unwrap_err()).unwrap(),
            "{forbidden}: resolve and get refuse alike"
        );
        let text = serde_json::to_string(&serde_json::to_value(&e).unwrap()).unwrap();
        assert!(!text.contains("Secret Title"), "{text}");
    }
    let held = resolve(&store, &owner, OTHER, "secret:1")
        .await
        .unwrap_err();
    let none = resolve(&store, &owner, OTHER, "nothing:here")
        .await
        .unwrap_err();
    assert_eq!(shape(&held)["data"]["kind"], "not_member");
    assert_eq!(bytes(&held, "secret:1"), bytes(&none, "nothing:here"));
    // Its owner resolves it.
    let mine = resolve(&store, &stranger, OTHER, "secret:1").await.unwrap();
    assert_eq!(
        mine,
        json!({"node_id": C, "anchor": "secret:1", "served": "working"})
    );

    let fixture = json!({
        "description": "kb/query.resolve {kb_id, node_id} in the working view (a KB with review off, \
            such as a seeded mirror): a node id, a headline id inside a node, an id no node \
            holds, and an id the caller may not see (a node or headline of another KB on the \
            same daemon). The last two are one answer: the same code and data, and the same \
            message but for the id. A caller refused the KB gets that refusal whatever the id.",
        "node": resolve(&store, &owner, KB, A).await.unwrap(),
        "heading": resolve(&store, &owner, KB, "step:1").await.unwrap(),
        "missing": shape(&missing),
        "forbidden": shape(&resolve(&store, &owner, KB, "secret:1").await.unwrap_err()),
    });
    let path = format!(
        "{}/../docs/verification/fixtures/kb-resolve/resolve.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
    assert_eq!(fixture["missing"], fixture["forbidden"]);
}
