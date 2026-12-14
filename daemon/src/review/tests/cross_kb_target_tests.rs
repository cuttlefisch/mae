//! `targets` (B1) into a review-enabled KB: a target's title is what the
//! caller's own `get` of it returns, so a reader of that KB gets the
//! published title, never the draft, and a node never approved is
//! unreadable to it; a member asking a page's published view gets its
//! targets' published titles too.

use serde_json::{json, Value};

use super::draft_reader_tests::estate;
use super::*;

/// The KB whose page `p` links `n1` (published, with a newer draft) and
/// `n2` (never approved) of the review KB; the viewer and editor read it.
async fn linking(env: &Env) {
    let mut coll = KbCollectionDoc::new_owned("kb-links", &env.owner, "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(&env.viewer, "viewer", Role::Viewer);
    coll.upsert_member(&env.editor, "editor", Role::Viewer);
    let _ = coll.add_node("p", "Links");
    let by = Attribution::Principal("seed");
    env.store
        .share_doc("kbc:kb-links", &coll.encode_state(), by)
        .await
        .unwrap();
    let node = KbNodeDoc::new("p", "Links", "See [[id:n1]] and [[id:n2]].\n", &[]);
    let name = mae_sync::kb_node_doc_name("kb-links", "p");
    env.store
        .share_doc(&name, &node.encode_state(), by)
        .await
        .unwrap();
}

async fn get_as(env: &Env, who: &str, params: Value) -> Value {
    let p = person(who);
    let caller = crate::collab_handler::Caller::signed_in(&p);
    let got = kb_query::dispatch("kb/query.get", &params, &env.store, caller, limits());
    got.await.unwrap()
}

/// `draft_reader_tests::estate` retitles both nodes to a text starting so.
const DRAFT_MARK: &str = "Draft text only";

/// The viewer reads the review KB's published view: `n1` comes with its
/// approved title and `n2` is unreadable. Kills: a title from the working
/// copy, and a separate check that counts membership instead of `get`.
#[tokio::test]
async fn a_reader_of_a_review_kb_gets_published_titles_only() {
    let env = estate().await;
    linking(&env).await;
    let p = json!({"kb_id": "kb-links", "node_id": "p"});
    let got = get_as(&env, &env.viewer.clone(), p).await;
    let wire = serde_json::to_string(&got).unwrap();
    assert!(
        !wire.contains(DRAFT_MARK),
        "a draft left the daemon: {wire}"
    );
    assert_eq!(
        got["targets"],
        json!([
            {"id": "n1", "kb_id": KB, "readable": true, "title": "Approved n1"},
            {"id": "n2", "readable": false},
        ])
    );
}

/// The editor asking for the page's published view gets its targets in the
/// same view (`n1`'s approved title, not the draft it would get otherwise).
/// Kills: dropping `view` when reading a target.
#[tokio::test]
async fn a_members_published_view_reaches_its_targets() {
    let env = estate().await;
    linking(&env).await;
    let p = json!({"kb_id": "kb-links", "node_id": "p", "view": "published"});
    let got = get_as(&env, &env.editor.clone(), p).await;
    assert_eq!(got["targets"][0]["title"], json!("Approved n1"), "{got}");
}
