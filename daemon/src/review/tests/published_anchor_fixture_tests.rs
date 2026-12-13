//! G2.1's wire contract for mae-web: `kb/query.get` answering a headline id,
//! in the working view and in the published view, next to
//! `kb-resolve/resolve.json`. Written from the real answers with
//! `MAE_BLESS_FIXTURES` set and compared whole after the values that differ
//! per run (times, the approver's fingerprint, the revision id, the version
//! hash) are replaced by named placeholders.
//!
//! What a client may rely on, each pinned below rather than read off the
//! file: `anchor` is present only when the id asked for is a headline id;
//! it then equals that id; and it is never the page's own id (`node_id`).

use serde_json::{json, Value};

use super::act_tests::policy;
use super::published_anchor_tests::{get_as, set_body};
use super::published_view_tests::{approved, into_force};
use super::*;

/// The keys whose values differ per run, and the placeholder each becomes.
const VOLATILE: [(&str, &str); 8] = [
    ("created_at", "<time>"),
    ("modified_at", "<time>"),
    ("at", "<time>"),
    ("approved_at", "<time>"),
    ("in_force_at", "<time>"),
    ("principal", "<fingerprint>"),
    ("revision_id", "<revision-id>"),
    ("version", "<version>"),
];

/// `v` with every volatile value that is set replaced by its placeholder.
fn stable(mut v: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    match VOLATILE.iter().find(|(name, _)| name == k) {
                        Some((_, ph)) if !x.is_null() => *x = json!(ph),
                        _ => walk(x),
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v
}

#[tokio::test]
async fn get_by_headline_id_answers_as_its_fixture_says() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-pub"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    let published = |id: &str| json!({"kb_id": KB, "node_id": id, "view": "published"});

    let working = get_as(&env, &env.editor, "sec-pub").await.unwrap();
    let in_published = call(&env, &env.editor, "kb/query.get", published("sec-pub"))
        .await
        .unwrap();
    let own = get_as(&env, &env.editor, "n1").await.unwrap();
    let own_published = call(&env, &env.editor, "kb/query.get", published("n1"))
        .await
        .unwrap();

    for (r, view) in [(&working, "working"), (&in_published, "published")] {
        assert_eq!(r["anchor"], json!("sec-pub"), "{view}: the id asked for");
        assert_eq!(r["node_id"], json!("n1"), "{view}: the page holding it");
        assert_ne!(r["anchor"], r["node_id"], "{view}: never the page's own id");
    }
    for (r, view) in [(&own, "working"), (&own_published, "published")] {
        assert!(r.get("anchor").is_none(), "{view}: a page's own id: {r}");
    }

    let fixture = json!({
        "description": "kb/query.get {kb_id, node_id[, view]} where node_id is a headline id \
            inside a page (a headline's :ID: property). The answer is the page holding it, with \
            `anchor` set to the id asked for: in the working view (a member's default) and with \
            view \"published\" (a reader's only view; the in-force revision, with `revision`). \
            Asked for a page's own id, the answer has no `anchor` key at all. kb/query.resolve \
            (kb-resolve/resolve.json) answers the same ids with {node_id, anchor}, anchor null for \
            a page's own id. Values that differ per run are placeholders: <time>, <fingerprint>, \
            <revision-id>, <version>.",
        "working": stable(working),
        "published": stable(in_published),
        "own_id_working_has_anchor": own.get("anchor").is_some(),
        "own_id_published_has_anchor": own_published.get("anchor").is_some(),
    });
    let path = format!(
        "{}/../docs/verification/fixtures/kb-resolve/get_headline.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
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
}
