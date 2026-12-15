//! A private note is left out of every review read, and cannot be put to
//! review (`Gated::hides`, `crate::private_view`): each answers for it as for
//! a node that does not exist.

use serde_json::{json, Value};

use super::act_tests::policy;
use super::published_view_tests::{approved, into_force};
use super::*;

const MISSING: &str = "n-never";

async fn make_private(env: &Env, node: &str) {
    let editor = env.editor.clone();
    edit_with(&env.store, KB, node, &editor, |d| d.add_tag("private")).await;
}

/// `method` for `node`, the node's id taken out, as an editor asks it.
async fn answer(env: &Env, method: &str, node: &str) -> String {
    let p = match method {
        "kb/query.get" => json!({"kb_id": KB, "node_id": node, "view": "published"}),
        _ => json!({"kb_id": KB, "node_id": node}),
    };
    let r: Result<Value, McpError> = call(env, &env.editor, method, p).await;
    match r {
        Ok(v) => v.to_string(),
        Err(e) => format!("ERR {} {}", kind(&e), e.message),
    }
    .replace(&format!("'{node}'"), "'<id>'")
    .replace(&format!("\"{node}\""), "\"<id>\"")
}

#[tokio::test]
async fn a_private_note_is_absent_from_every_review_read() {
    let env = env().await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &["n1", "n2"]).await;
    into_force(&env, &rq).await;
    let methods = ["kb/query.get", "kb/review.status", "kb/query.revisions"];
    let mut before = Vec::new();
    for m in methods {
        before.push(answer(&env, m, "n2").await);
    }

    make_private(&env, "n2").await;
    for (m, was) in methods.iter().zip(&before) {
        let now = answer(&env, m, "n2").await;
        assert_ne!(&now, was, "{m}: the check is not vacuous");
        assert_eq!(
            now,
            answer(&env, m, MISSING).await,
            "{m}: as a missing node"
        );
    }

    let list = call(
        &env,
        &env.editor,
        "kb/query.list",
        json!({"kb_id": KB, "view": "published"}),
    )
    .await
    .unwrap()
    .to_string();
    assert!(
        list.contains("\"n1\"") && !list.contains("\"n2\""),
        "{list}"
    );
    let in_force = call(
        &env,
        &env.editor,
        "kb/review.in_force",
        json!({"kb_id": KB}),
    )
    .await
    .unwrap()
    .to_string();
    assert!(
        in_force.contains("\"n1\"") && !in_force.contains("\"n2\""),
        "{in_force}"
    );
    let hits = call(
        &env,
        &env.editor,
        "kb/query.search",
        json!({"kb_id": KB, "query": "Approved n2", "view": "published"}),
    )
    .await
    .unwrap()
    .to_string();
    assert!(!hits.contains("\"n2\""), "{hits}");
}

#[tokio::test]
async fn a_private_note_cannot_be_put_to_review() {
    let env = env().await;
    policy(&env, json!({})).await;
    retitle(&env, "n3", "A draft").await;
    make_private(&env, "n3").await;
    let r = request(&env, &env.editor, &["n3"]).await;
    let e = r.expect_err("refused");
    let missing = call(
        &env,
        &env.editor,
        "kb/review.request",
        json!({"kb_id": KB, "nodes": [{"node_id": MISSING, "version": "0"}], "reason": "x"}),
    )
    .await
    .expect_err("refused");
    assert_eq!(
        kind(&e),
        kind(&missing),
        "{} / {}",
        e.message,
        missing.message
    );
}
