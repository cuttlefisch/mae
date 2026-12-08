//! `kb/review.in_force` (C10), and a request ending when its set enters
//! force, on every path that puts one in force (gap found on the client's
//! compliance path: such a request stayed in `pending` for good).

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, requested, NOW};
use super::fixture_shape_tests::{assert_shape, example_result, fixture, refusal};
use super::*;

/// The request's end reason, as stored.
async fn end_reason(env: &Env, rq: &str) -> Option<String> {
    let rq = rq.to_string();
    env.store
        .review_read(move |c| crate::review::store::request(c, KB, &rq))
        .await
        .unwrap()
        .expect("the request")
        .end_reason
}

/// The request ids `kb/review.pending` lists, as the editor sees them.
async fn pending_ids(env: &Env) -> Vec<String> {
    let p = call(env, &env.editor, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    p["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["request_id"].as_str().unwrap().to_string())
        .collect()
}

/// `rq` entered force: it is ended as `in_force` and no longer pending.
pub(super) async fn assert_ended_by_force(env: &Env, rq: &str) {
    assert_eq!(end_reason(env, rq).await.as_deref(), Some("in_force"));
    assert!(
        !pending_ids(env).await.iter().any(|p| p == rq),
        "{rq} still pending after entering force"
    );
}

/// The signed-PDF path ends the request too, and the master list carries
/// the second member's signed PDF (`sha`) as its record.
pub(super) async fn assert_signed_set_listed(env: &Env, rq: &str, sha: &str) {
    assert_ended_by_force(env, rq).await;
    let list = call(env, &env.viewer, "kb/review.in_force", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(list["rows"][1]["signed_pdf_sha256"], json!(sha), "{list}");
    assert_eq!(list["rows"][1]["approval_record"], json!("signed_pdf"));
}

async fn approve(env: &Env, rev: &str) -> Value {
    as_(
        env,
        &approver(env),
        "kb/review.approve",
        json!({"kb_id": KB, "revision_id": rev}),
    )
    .await
    .unwrap()
}

async fn enter(env: &Env, rq: &str) {
    as_(
        env,
        &approver(env),
        "kb/review.enter_into_force",
        json!({"kb_id": KB, "request_id": rq, "effective_at": NOW}),
    )
    .await
    .unwrap();
}

/// Kills: entering force without ending the request (on either path here;
/// the signed-PDF path is checked in `attach_tests`).
#[tokio::test]
async fn entering_force_ends_the_request_on_the_act_and_on_approval() {
    let env = env().await;
    policy(&env, json!({})).await;
    let (rq, revs) = requested(&env, &["n1"]).await;
    approve(&env, &revs[0]).await;
    // Approved and waiting: still pending, and still open.
    assert_eq!(pending_ids(&env).await, vec![rq.clone()]);
    assert_eq!(end_reason(&env, &rq).await, None);
    enter(&env, &rq).await;
    assert_ended_by_force(&env, &rq).await;

    policy(
        &env,
        json!({"in_force_on_approval": true, "reason": "Act is the record."}),
    )
    .await;
    let (rq2, revs2) = requested(&env, &["n2", "n3"]).await;
    approve(&env, &revs2[0]).await;
    assert_eq!(pending_ids(&env).await, vec![rq2.clone()]);
    let a = approve(&env, &revs2[1]).await;
    assert!(a["in_force_since"].is_string(), "{a}");
    assert_ended_by_force(&env, &rq2).await;
    assert!(pending_ids(&env).await.is_empty());
}

/// A request whose set entered force before the end was recorded (an older
/// daemon's rows) is not pending either, with no migration of the row.
/// Kills: `pending` reading the request's end alone.
#[tokio::test]
async fn a_request_already_in_force_on_an_older_daemon_is_not_pending() {
    let env = env().await;
    policy(&env, json!({})).await;
    let (rq, revs) = requested(&env, &["n1"]).await;
    approve(&env, &revs[0]).await;
    enter(&env, &rq).await;
    let id = rq.clone();
    env.store
        .review_write(move |c| {
            let mut st = c.prepare(
                "UPDATE kb_review_requests SET ended_at = NULL, end_reason = NULL \
                 WHERE request_id = ?1",
            )?;
            st.bind((1, id.as_str()))?;
            st.next()?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(end_reason(&env, &rq).await, None);
    assert!(pending_ids(&env).await.is_empty());
    // A request still open beside it is listed.
    let (open, _) = requested(&env, &["n2"]).await;
    assert_eq!(pending_ids(&env).await, vec![open]);
}

/// `requested_by` is the requester's label as a member, never a principal.
#[tokio::test]
async fn pending_names_the_requester_by_label() {
    let env = env().await;
    policy(&env, json!({})).await;
    requested(&env, &["n1"]).await;
    let p = call(&env, &env.editor, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(p["requests"][0]["requested_by"], json!({"label": "editor"}));
    assert!(
        !p.to_string().contains(&env.editor),
        "a principal leaked: {p}"
    );
}

/// Every in-force document once, as the reader sees it, page by page:
/// codes, frozen titles, numbers, labels; nothing in review; one row per
/// node after a supersession. Kills: a page without its cursor, a row for
/// a revision not in force, principals for labels.
#[tokio::test]
async fn in_force_lists_each_document_in_force_once_to_a_reader() {
    let env = env().await;
    policy(&env, json!({})).await;
    for (n, code) in [("n1", "PRO-1"), ("n2", "PRO-2")] {
        call(
            &env,
            &env.owner,
            "kb/review.set_code",
            json!({"kb_id": KB, "node_id": n, "doc_code": code}),
        )
        .await
        .unwrap();
    }
    let (rq, revs) = requested(&env, &["n1", "n2"]).await;
    for r in &revs {
        approve(&env, r).await;
    }
    enter(&env, &rq).await;
    // n1 again (superseding), and n3 only in review.
    let (rq2, revs2) = requested(&env, &["n1"]).await;
    approve(&env, &revs2[0]).await;
    enter(&env, &rq2).await;
    requested(&env, &["n3"]).await;

    let f = fixture("in_force");
    let mut rows = Vec::new();
    let mut cursor = Value::Null;
    for page in 0.. {
        let mut p = json!({"kb_id": KB, "limit": 1});
        if !cursor.is_null() {
            p["cursor"] = cursor.clone();
        }
        let r = call(&env, &env.viewer, "kb/review.in_force", p)
            .await
            .unwrap();
        assert_shape("in_force", &example_result(&f, 0), &r);
        assert!(page < 3, "paging did not end: {r}");
        rows.extend(r["rows"].as_array().unwrap().iter().cloned());
        cursor = r["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert!(!rows.iter().any(|r| r.to_string().contains(&env.viewer)));
    let by_node: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r["node_id"].as_str().unwrap(),
                r["revision_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        by_node,
        vec![("n1", revs2[0].as_str()), ("n2", revs[1].as_str())]
    );
    let n1 = &rows[0];
    assert_eq!(n1["code"], json!("PRO-1"));
    assert_eq!(n1["title"], json!("Edited n1"));
    assert_eq!(n1["rev"], json!(1));
    assert_eq!(n1["state"], json!("in_force"));
    assert_eq!(n1["since"], json!(NOW));
    assert_eq!(n1["approver"], json!("viewer"));
    assert_eq!(n1["publisher"], json!("viewer"));
    assert_eq!(n1["imported"], json!(false));
    assert_eq!(n1["approval_record"], json!("act"));
}

/// Refusals: a non-member gets the fixture's one refusal (no oracle), and
/// a cursor this method did not issue is refused.
#[tokio::test]
async fn in_force_refuses_strangers_and_forged_cursors() {
    let env = env().await;
    policy(&env, json!({})).await;
    let f = fixture("in_force");
    let e = call(
        &env,
        &env.stranger,
        "kb/review.in_force",
        json!({"kb_id": KB}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        serde_json::to_value(&e).unwrap()["data"]["kind"],
        refusal(&f, "not a reader")["kind"]
    );
    for bad in [json!("zz"), json!(""), json!(7)] {
        let e = call(
            &env,
            &env.viewer,
            "kb/review.in_force",
            json!({"kb_id": KB, "cursor": bad}),
        )
        .await
        .unwrap_err();
        assert_eq!(kind(&e), "invalid_params", "{bad}");
    }
}

/// `who` relabelled `label` in the KB's collection, as a member added with
/// no label (the daemon then stores the fingerprint) or a careless label.
pub(super) async fn relabel(env: &Env, who: &str, label: &str, role: mae_sync::kb::Role) {
    let name = format!("kbc:{KB}");
    let state = env.store.encode_state(&name).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let update = coll.upsert_member(who, label, role);
    env.store
        .apply_update(&name, &update, None, Attribution::Principal("seed"))
        .await
        .unwrap();
}

/// A member with no label of its own carries its fingerprint as its label;
/// a reader is never shown it, nor a label holding any key. Kills: labels
/// passed through as stored (the review's leak).
#[tokio::test]
async fn a_label_that_is_or_holds_a_key_is_never_shown() {
    use mae_sync::kb::Role;
    let env = env().await;
    policy(&env, json!({})).await;
    relabel(&env, &env.editor, &env.editor, Role::Editor).await;
    let laptop = format!("laptop {}", fp("other"));
    relabel(&env, &env.viewer, &laptop, Role::Viewer).await;
    let (rq, revs) = requested(&env, &["n1"]).await;
    let p = call(&env, &env.editor, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(
        p["requests"][0]["requested_by"],
        json!({"label": null}),
        "{p}"
    );
    approve(&env, &revs[0]).await;
    enter(&env, &rq).await;
    let l = call(
        &env,
        &env.viewer,
        "kb/review.in_force",
        json!({"kb_id": KB}),
    )
    .await
    .unwrap();
    assert_eq!(l["rows"][0]["approver"], Value::Null, "{l}");
    assert_eq!(l["rows"][0]["publisher"], Value::Null, "{l}");
    for out in [p.to_string(), l.to_string()] {
        assert!(!out.contains("SHA256:"), "a key leaked: {out}");
    }
}

/// A page's two reads go by index: the publishers through the KB's
/// `enter_into_force` events only (once per page), and the in-force
/// revisions without walking every superseded one (the review's finding).
#[tokio::test]
async fn the_in_force_lookups_use_their_indexes() {
    let env = env().await;
    let plans = env
        .store
        .review_read(|c| {
            let plan = |sql: &str| -> Result<String, crate::storage::StorageError> {
                let mut st = c.prepare(format!("EXPLAIN QUERY PLAN {sql}"))?;
                let mut out = String::new();
                while st.next()? == sqlite::State::Row {
                    out.push_str(&st.read::<String, _>("detail")?);
                    out.push('\n');
                }
                Ok(out)
            };
            Ok((
                plan(
                    "SELECT actor, payload FROM kb_review_events
                     WHERE kb_id = 'k' AND kind = 'enter_into_force' ORDER BY seq",
                )?,
                plan(
                    "SELECT revision_id FROM kb_review_revisions
                     WHERE kb_id = 'k' AND state = 'in_force' AND node_id > ''
                     ORDER BY node_id LIMIT 5",
                )?,
            ))
        })
        .await
        .unwrap();
    assert!(plans.0.contains("idx_review_events_kind"), "{}", plans.0);
    assert!(
        plans.1.contains("idx_review_revisions_in_force"),
        "{}",
        plans.1
    );
}
