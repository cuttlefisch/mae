//! `kb/review.by_code`: a code opens its document in force for everyone; a
//! draft only for a caller who may read drafts; a derogated revision when
//! nothing else applies. A code a reader may not see answers exactly as a
//! code that names nothing, and a non-member exactly as an unknown KB. Each
//! test names the guard it kills.

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, signed_in, NOW};
use super::fixture_shape_tests::{assert_refusal, assert_shape, example_result, fixture, refusal};
use super::published_view_tests::{approved, into_force};
use super::*;
use crate::oauth_self_issue::PrincipalKind;

async fn set_code(env: &Env, node: &str, code: &str) {
    call(
        env,
        &env.owner,
        "kb/review.set_code",
        json!({"kb_id": KB, "node_id": node, "doc_code": code}),
    )
    .await
    .unwrap();
}

async fn by(env: &Env, who: &ValidatedPrincipal, params: Value) -> Result<Value, McpError> {
    let mut p = json!({"kb_id": KB});
    p.as_object_mut()
        .unwrap()
        .extend(params.as_object().unwrap().clone());
    as_(env, who, "kb/review.by_code", p).await
}

async fn code(env: &Env, who: &ValidatedPrincipal, c: &str) -> Result<Value, McpError> {
    by(env, who, json!({"code": c})).await
}

/// The whole error, as the wire carries it: code, message and data.
fn wire(r: Result<Value, McpError>) -> String {
    serde_json::to_string(&r.expect_err("a refusal")).unwrap()
}

/// Review on; PRO-1 (n1) in force at rev 0 with a newer revision in
/// review; PRO-2 (n2) only in review; PRO-3 (n3) never requested.
async fn estate() -> Env {
    let env = env().await;
    policy(&env, json!({})).await;
    for (n, c) in [("n1", "PRO-1"), ("n2", "PRO-2"), ("n3", "PRO-3")] {
        set_code(&env, n, c).await;
    }
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    retitle(&env, "n1", "Working n1").await;
    retitle(&env, "n2", "Working n2").await;
    request(&env, &env.editor, &["n1", "n2"]).await.unwrap();
    // The working copy moves on past the revision in review.
    retitle(&env, "n2", "Newest n2").await;
    env
}

/// Kills: serving a draft (the working copy, an open revision) to a reader,
/// and preferring the draft over the revision in force for anyone.
#[tokio::test]
async fn in_force_first_for_everyone_and_drafts_only_for_who_may_read_them() {
    let env = estate().await;
    let (viewer, editor) = (person(&env.viewer), person(&env.editor));
    for who in [&viewer, &editor, &approver(&env)] {
        let r = code(&env, who, "PRO-1").await.unwrap();
        assert_eq!(r["view"], "in_force", "{r}");
        assert_eq!(r["title"], "Approved n1", "the frozen title: {r}");
        assert_eq!(r["revision"]["state"], "in_force");
        assert_eq!(r["revision"]["rev"], 0);
        assert_eq!(
            (&r["node_id"], &r["current_code"]),
            (&json!("n1"), &json!("PRO-1"))
        );
    }
    // An editor and a listed approver read drafts; the plain viewer does not.
    for who in [&editor, &approver(&env)] {
        let r = code(&env, who, "PRO-2").await.unwrap();
        assert_eq!(r["view"], "draft", "{r}");
        assert_eq!(r["title"], "Newest n2", "the working title: {r}");
        assert_eq!(r["revision"]["title"], "Working n2", "the frozen one: {r}");
        assert_eq!(r["revision"]["state"], "in_review");
        assert_eq!(r["revision"]["rev"], Value::Null, "numbered at approval");
        let r = code(&env, who, "PRO-3").await.unwrap();
        assert_eq!(
            (&r["view"], &r["revision"]),
            (&json!("draft"), &Value::Null)
        );
        assert_eq!(r["title"], "Title n3");
    }
    for c in ["PRO-2", "PRO-3"] {
        let e = code(&env, &viewer, c).await.unwrap_err();
        assert_eq!(e.data.as_deref().unwrap()["kind"], "unknown_code", "{c}");
    }
}

/// Kills: any difference between a code a reader may not see and a code
/// that names nothing, and between a non-member and an unknown KB.
#[tokio::test]
async fn a_hidden_code_and_a_missing_one_answer_the_same_bytes() {
    let env = estate().await;
    let viewer = person(&env.viewer);
    let missing = wire(code(&env, &viewer, "PRO-99").await);
    for c in ["PRO-2", "PRO-3"] {
        assert_eq!(wire(code(&env, &viewer, c).await), missing, "{c}");
    }
    // A number pinned on a hidden code changes nothing.
    let pinned = wire(by(&env, &viewer, json!({"code": "PRO-99", "rev": 0})).await);
    assert_eq!(pinned, missing);
    for c in ["PRO-2", "PRO-3"] {
        for n in [0, 1, 9] {
            let got = wire(by(&env, &viewer, json!({"code": c, "rev": n})).await);
            assert_eq!(got, missing, "{c} rev {n}");
        }
    }
    assert!(missing.contains("unknown_code"), "{missing}");
    let stranger = person(&env.stranger);
    let outside = wire(code(&env, &stranger, "PRO-1").await);
    let nowhere = wire(
        as_(
            &env,
            &viewer,
            "kb/review.by_code",
            json!({"kb_id": "kb-nowhere", "code": "PRO-1"}),
        )
        .await,
    );
    assert_eq!(outside, nowhere);
    assert!(outside.contains("not_member"), "{outside}");
}

/// A draft reader, named by group, reads the draft; taken off the list, it
/// does not. Kills: ignoring the draft-read list, or reading it from
/// anything but the caller's sign-in.
#[tokio::test]
async fn the_draft_read_list_decides_for_a_reader() {
    let env = estate().await;
    call(
        &env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB, "draft_readers": [{"group": "staff"}]}),
    )
    .await
    .unwrap();
    let staff = signed_in(&env.viewer, &["staff"], PrincipalKind::Person);
    let r = code(&env, &staff, "PRO-2").await.unwrap();
    assert_eq!(r["view"], "draft", "{r}");
    // The same viewer without the group is a reader.
    let other = signed_in(&env.viewer, &["other"], PrincipalKind::Person);
    assert!(code(&env, &other, "PRO-2").await.is_err());
    // In force still comes first for the draft reader.
    assert_eq!(
        code(&env, &staff, "PRO-1").await.unwrap()["view"],
        "in_force"
    );
}

/// Kills: a number the node does not have, and loose parameter parsing.
#[tokio::test]
async fn a_pinned_revision_is_published_for_a_reader() {
    let env = estate().await;
    let viewer = person(&env.viewer);
    let r = by(&env, &viewer, json!({"code": "PRO-1", "rev": 0}))
        .await
        .unwrap();
    assert_eq!(
        (&r["view"], &r["revision"]["rev"]),
        (&json!("revision"), &json!(0))
    );
    assert_eq!(r["revision"]["state"], "in_force");
    let missing = wire(by(&env, &viewer, json!({"code": "PRO-1", "rev": 9})).await);
    assert!(missing.contains("unknown_revision"), "{missing}");
    for bad in [json!(-1), json!("1"), json!(1.5)] {
        let e = by(&env, &viewer, json!({"code": "PRO-1", "rev": bad})).await;
        assert_eq!(e.unwrap_err().data.as_deref().unwrap()["param"], "rev");
    }
    for bad in ["pro-1", "PRO-01", "PRO", "PRO-", "-1", "PRO-1-2", ""] {
        let e = code(&env, &viewer, bad).await.unwrap_err();
        assert_eq!(e.data.as_deref().unwrap()["param"], "code", "{bad:?}");
    }
}

/// A renumbered document answers to its old code too; a derogated one, with
/// nothing newer in force, is shown derogated to a reader and as a draft to
/// an editor. Kills: resolving through the node's current code only, and
/// hiding a published derogated revision.
#[tokio::test]
async fn an_old_code_and_a_derogated_document_still_resolve() {
    let env = estate().await;
    set_code(&env, "n1", "PRO-7").await;
    let viewer = person(&env.viewer);
    let r = code(&env, &viewer, "PRO-1").await.unwrap();
    assert_eq!(
        (&r["current_code"], &r["view"]),
        (&json!("PRO-7"), &json!("in_force"))
    );
    assert_eq!(code(&env, &viewer, "PRO-7").await.unwrap()["node_id"], "n1");

    let d = json!({"kb_id": KB, "node_id": "n1", "effective_at": NOW, "reason": "Retired."});
    as_(&env, &approver(&env), "kb/review.derogate", d)
        .await
        .unwrap();
    let r = code(&env, &viewer, "PRO-7").await.unwrap();
    assert_eq!(
        (&r["view"], &r["revision"]["state"]),
        (&json!("derogated"), &json!("derogated"))
    );
    assert_eq!(r["title"], "Approved n1");
    let r = code(&env, &person(&env.editor), "PRO-7").await.unwrap();
    assert_eq!(r["view"], "draft", "{r}");
}

/// E12: the fixture is the contract.
#[tokio::test]
async fn by_code_answers_in_its_fixture_shape() {
    let env = estate().await;
    let f = fixture("by_code");
    let (viewer, editor) = (person(&env.viewer), person(&env.editor));
    let in_force = code(&env, &viewer, "PRO-1").await.unwrap();
    assert_shape("by_code in force", &example_result(&f, 0), &in_force);
    let draft = code(&env, &editor, "PRO-2").await.unwrap();
    assert_shape("by_code draft", &example_result(&f, 1), &draft);
    let bare = code(&env, &editor, "PRO-3").await.unwrap();
    assert_shape("by_code bare draft", &example_result(&f, 2), &bare);
    let pinned = by(&env, &viewer, json!({"code": "PRO-1", "rev": 0}))
        .await
        .unwrap();
    assert_shape("by_code pinned", &example_result(&f, 3), &pinned);
    let data = |r: Result<Value, McpError>| r.unwrap_err().data.as_deref().unwrap().clone();
    let cases = [
        (
            "no such code, or one the caller may not see (a reader asking for a draft-only code)",
            data(code(&env, &viewer, "PRO-2").await),
        ),
        (
            "a revision number the node lacks, or one not yet published, asked by a reader",
            data(by(&env, &viewer, json!({"code": "PRO-1", "rev": 9})).await),
        ),
        ("not a code", data(code(&env, &viewer, "pro 1").await)),
        (
            "unknown KB or non-member: the gate's one refusal",
            data(code(&env, &person(&env.stranger), "PRO-1").await),
        ),
    ];
    for (case, actual) in cases {
        assert_refusal(case, &refusal(&f, case), &actual);
    }
}

/// Review off: a member is refused `review_not_enabled`, a non-member still
/// the gate's `not_member`. Kills: answering with review off, and checking
/// the switch before membership (which would tell a stranger the KB exists).
#[tokio::test]
async fn review_off_is_refused_after_the_membership_check() {
    let env = env().await;
    let f = fixture("by_code");
    let e = code(&env, &person(&env.viewer), "PRO-1").await.unwrap_err();
    let case = "review is off for the KB";
    assert_refusal(case, &refusal(&f, case), e.data.as_deref().unwrap());
    let outside = wire(code(&env, &person(&env.stranger), "PRO-1").await);
    assert!(outside.contains("not_member"), "{outside}");
}

/// An approved revision not yet in force is the open revision of a draft,
/// with its rendered PDF in its own field; to a reader it is nothing yet,
/// by code or by number. Kills: leaving `approved` out of the open states,
/// serving it to a reader, and swapping the signed and rendered attachments.
#[tokio::test]
async fn an_approved_revision_is_a_draft_with_its_rendered_pdf() {
    use super::attach_tests::{attach_rendered, pdf, put, rev_source, with_blobs};
    let env = env().await;
    let _dir = with_blobs(&env);
    policy(&env, json!({})).await;
    set_code(&env, "n2", "PRO-2").await;
    approved(&env, &["n2"]).await;
    let editor = person(&env.editor);
    let r = code(&env, &editor, "PRO-2").await.unwrap();
    assert_eq!(
        (&r["view"], &r["revision"]["state"]),
        (&json!("draft"), &json!("approved"))
    );
    let rev = r["revision"]["revision_id"].as_str().unwrap().to_string();
    let src = rev_source(&env, &rev).await;
    let blob = put(&env, &pdf("rendering")).await;
    attach_rendered(&env, &env.editor, &rev, &blob, &src)
        .await
        .unwrap();
    let r = code(&env, &editor, "PRO-2").await.unwrap();
    assert_eq!(r["revision"]["rendered_pdf_sha256"], json!(blob));
    assert_eq!(r["revision"]["signed_pdf_sha256"], Value::Null);
    let viewer = person(&env.viewer);
    let e = code(&env, &viewer, "PRO-2").await.unwrap_err();
    assert_eq!(e.data.as_deref().unwrap()["kind"], "unknown_code");
    // Approval numbered it 0: pinned, a reader gets what a missing code
    // gets, and an editor the revision.
    let pin = |n: i64| json!({"code": "PRO-2", "rev": n});
    let missing = wire(code(&env, &viewer, "PRO-99").await);
    for n in [0, 9] {
        assert_eq!(wire(by(&env, &viewer, pin(n)).await), missing, "rev {n}");
    }
    let r = by(&env, &editor, pin(0)).await.unwrap();
    assert_eq!(
        (&r["view"], &r["revision"]["state"]),
        (&json!("revision"), &json!("approved"))
    );
}
