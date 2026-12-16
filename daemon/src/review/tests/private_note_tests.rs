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

/// The four reads that answer about requests, codes and revisions rather
/// than nodes leave a private note out the same way: the pending list and
/// the caller's own queue drop its request (its neighbour's stays), and its
/// code and its revision id answer as ones that name nothing.
#[tokio::test]
async fn a_private_notes_requests_code_and_revisions_are_absent() {
    use super::act_tests::{approver, as_};
    let env = env().await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &["n1", "n2"]).await;
    into_force(&env, &rq).await;
    for (n, c) in [("n1", "PRO-1"), ("n2", "PRO-2")] {
        call(
            &env,
            &env.owner,
            "kb/review.set_code",
            json!({"kb_id": KB, "node_id": n, "doc_code": c}),
        )
        .await
        .unwrap();
    }
    let mut revs = Vec::new();
    for n in ["n1", "n2"] {
        retitle(&env, n, &format!("Draft {n}")).await;
        let r = request(&env, &env.editor, &[n]).await.unwrap();
        revs.push(
            r["revisions"][0]["revision_id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let (rev1, rev2) = (revs[0].clone(), revs[1].clone());
    let ask = |who: String, m: &'static str, p: Value| {
        let env = &env;
        async move {
            let r = if who == "approver" {
                as_(env, &approver(env), m, p).await
            } else {
                call(env, &who, m, p).await
            };
            match r {
                Ok(v) => v.to_string(),
                Err(e) => format!("ERR {} {}", kind(&e), e.message),
            }
        }
    };
    let pending = || ask(env.owner.clone(), "kb/review.pending", json!({"kb_id": KB}));
    let mine = || ask("approver".into(), "kb/review.my_pending", json!({}));
    let code = |c: &'static str| {
        ask(
            env.editor.clone(),
            "kb/review.by_code",
            json!({"kb_id": KB, "code": c}),
        )
    };
    let revision = |r: String| {
        ask(
            env.editor.clone(),
            "kb/query.get",
            json!({"kb_id": KB, "revision": r}),
        )
    };

    for (what, text) in [("pending", pending().await), ("my_pending", mine().await)] {
        assert!(
            text.contains(&rev1) && text.contains(&rev2),
            "{what} before: {text}"
        );
    }
    assert!(
        !code("PRO-2").await.starts_with("ERR"),
        "the code opens n2 while public"
    );
    assert!(
        !revision(rev2.clone()).await.starts_with("ERR"),
        "its revision is read while public"
    );

    make_private(&env, "n2").await;
    for (what, text) in [("pending", pending().await), ("my_pending", mine().await)] {
        assert!(
            text.contains(&rev1),
            "{what}: the neighbour's request stays: {text}"
        );
        assert!(
            !text.contains(&rev2) && !text.contains("\"n2\""),
            "{what}: {text}"
        );
    }
    assert_eq!(
        code("PRO-2").await,
        code("PRO-404").await,
        "a code that names nothing"
    );
    let unknown = revision("rev-never".into()).await;
    assert!(unknown.starts_with("ERR"), "{unknown}");
    assert_eq!(
        revision(rev2).await,
        unknown,
        "a revision id that names nothing"
    );
    assert!(
        !revision(rev1).await.starts_with("ERR"),
        "the neighbour's is still read"
    );
}

/// Stated limit: a review request holding a note that turns private after
/// it was made answers "no such request" to everyone, its requester and its
/// approvers included, so it cannot be withdrawn or acted on until the mark
/// is removed; then it can.
#[tokio::test]
async fn a_request_whose_note_turns_private_is_unknown_until_the_mark_is_removed() {
    use super::act_tests::{approver, as_};
    let env = env().await;
    policy(&env, json!({})).await;
    retitle(&env, "n2", "Draft").await;
    let r = request(&env, &env.editor, &["n2"]).await.unwrap();
    let rq = r["request_id"].as_str().unwrap().to_string();
    let withdraw = |rq: String| json!({"kb_id": KB, "request_id": rq, "reason": "r"});
    let ask = |who: &'static str, p: Value| {
        let env = &env;
        async move {
            let r = match who {
                "approver" => as_(env, &approver(env), "kb/review.withdraw", p).await,
                _ => call(env, &env.editor, "kb/review.withdraw", p).await,
            };
            match r {
                Ok(v) => format!("OK {v}"),
                Err(e) => format!("ERR {} {}", kind(&e), e.message),
            }
        }
    };

    make_private(&env, "n2").await;
    for who in ["requester", "approver"] {
        let private = ask(who, withdraw(rq.clone())).await;
        let missing = ask(who, withdraw("rq-never".into())).await;
        assert!(
            private.starts_with("ERR unknown_request"),
            "{who}: {private}"
        );
        assert_eq!(private, missing, "{who}: as a request that does not exist");
    }

    let editor = env.editor.clone();
    edit_with(&env.store, KB, "n2", &editor, |d| d.set_tags(&[])).await;
    let r = ask("requester", withdraw(rq)).await;
    assert!(
        r.starts_with("OK"),
        "public again, its requester withdraws it: {r}"
    );
}
