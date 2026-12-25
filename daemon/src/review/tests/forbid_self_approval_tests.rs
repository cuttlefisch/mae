//! ADR-124 D5 / ADR-113: the per-KB `forbid_self_approval` policy, a hard rule
//! over the soft block. Off (the default) an author may approve with an
//! acknowledgement and a reason; on, no acknowledgement applies, for authors
//! and for authors that cannot be established. Each test names the guard it
//! kills.

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, requested, signed_in, status, NOW};
use super::fixture_shape_tests::{fixture, refusal};
use super::*;
use crate::doc_editors::{Attribution, InternalWriter};
use crate::oauth_self_issue::PrincipalKind;

async fn count(env: &Env, table: &'static str) -> i64 {
    env.store
        .review_read(move |c| {
            let mut s = c.prepare(format!("SELECT COUNT(*) FROM {table}"))?;
            s.next()?;
            Ok(s.read::<i64, _>(0)?)
        })
        .await
        .unwrap()
}

fn acked(rev: &str) -> Value {
    json!({"kb_id": KB, "revision_id": rev, "acknowledge_self_approval": true,
        "acknowledge_unknown_authors": true, "override_reason": "Sole approver on duty."})
}

fn author(env: &Env) -> ValidatedPrincipal {
    signed_in(&env.editor, &["approvers"], PrincipalKind::Person)
}

async fn set_flag(env: &Env, on: bool) {
    let p = json!({"kb_id": KB, "forbid_self_approval": on});
    call(env, &env.owner, "kb/review.set_policy", p)
        .await
        .unwrap();
}

/// Kills a flag that defaults on, or that changes today's soft block.
#[tokio::test]
async fn with_the_flag_off_an_acknowledged_author_still_approves() {
    let env = env().await;
    policy(&env, json!({})).await;
    let r = call(&env, &env.owner, "kb/review.policy", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(r["policy"]["forbid_self_approval"], json!(false));
    let (_, revs) = requested(&env, &["n1"]).await;
    as_(&env, &author(&env), "kb/review.approve", acked(&revs[0]))
        .await
        .unwrap();
}

/// Kills an `author_gate` that still honours the acknowledgement under the
/// flag, and one that records before refusing.
#[tokio::test]
async fn with_the_flag_on_an_author_is_refused_even_acknowledged() {
    let env = env().await;
    policy(&env, json!({"forbid_self_approval": true})).await;
    let (_, revs) = requested(&env, &["n1"]).await;
    let (acts, events) = (
        count(&env, "kb_review_acts").await,
        count(&env, "kb_review_events").await,
    );
    let e = as_(&env, &author(&env), "kb/review.approve", acked(&revs[0]))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "author_cannot_approve");
    assert!(
        e.message.contains("forbids self-approval"),
        "message: {}",
        e.message
    );
    assert_eq!(count(&env, "kb_review_acts").await, acts);
    assert_eq!(count(&env, "kb_review_events").await, events);
    // The requester is an author even with no edit: the owner requests n3.
    let r = request(&env, &env.owner, &["n3"]).await.unwrap();
    let id = r["revisions"][0]["revision_id"]
        .as_str()
        .unwrap()
        .to_string();
    let owner = signed_in(&env.owner, &["approvers"], PrincipalKind::Person);
    let e = as_(&env, &owner, "kb/review.approve", acked(&id)).await;
    assert_eq!(err_kind(e), "author_cannot_approve");
}

/// Entry into force runs the same gate. Kills a flag read only by `approve`.
#[tokio::test]
async fn with_the_flag_on_entry_into_force_by_an_author_is_refused() {
    let env = env().await;
    policy(&env, json!({})).await;
    let (rq, revs) = requested(&env, &["n1"]).await;
    let p = json!({"kb_id": KB, "revision_id": revs[0]});
    as_(&env, &approver(&env), "kb/review.approve", p)
        .await
        .unwrap();
    set_flag(&env, true).await;
    let mut p = json!({"kb_id": KB, "request_id": rq, "effective_at": NOW});
    p["acknowledge_self_approval"] = json!(true);
    p["override_reason"] = json!("Sole approver on duty.");
    let r = as_(&env, &author(&env), "kb/review.enter_into_force", p).await;
    assert_eq!(err_kind(r), "author_cannot_approve");
    assert_eq!(status(&env, "n1").await["in_force"], Value::Null);
}

async fn seed_edit(env: &Env, node: &str, client: u64) {
    let name = mae_sync::kb_node_doc_name(KB, node);
    let state = env.store.encode_state(&name).await.unwrap();
    let mut doc = KbNodeDoc::from_bytes_with_client_id(&state, client).unwrap();
    let up = doc.set_title("Seeded");
    env.store
        .apply_update(
            &name,
            &up,
            None,
            Attribution::Internal(InternalWriter::Seed),
        )
        .await
        .unwrap();
}

/// Off, an acknowledged unknown author is let through to a non-author
/// approver; on, it is refused with nothing recorded. Kills the unknown-author
/// acknowledgement being honoured under the flag.
#[tokio::test]
async fn with_the_flag_on_unknown_authors_are_refused_even_acknowledged() {
    let env = env().await;
    policy(&env, json!({})).await;
    seed_edit(&env, "n1", 781).await;
    seed_edit(&env, "n2", 782).await;
    let (_, revs) = requested(&env, &["n1", "n2"]).await;
    as_(&env, &approver(&env), "kb/review.approve", acked(&revs[1]))
        .await
        .unwrap();
    set_flag(&env, true).await;
    let (acts, events) = (
        count(&env, "kb_review_acts").await,
        count(&env, "kb_review_events").await,
    );
    let r = as_(&env, &approver(&env), "kb/review.approve", acked(&revs[0])).await;
    assert_eq!(err_kind(r), "author_cannot_approve");
    assert_eq!(count(&env, "kb_review_acts").await, acts);
    assert_eq!(count(&env, "kb_review_events").await, events);
}

/// Kills a flag that refuses everyone: a non-author approves normally.
#[tokio::test]
async fn a_non_author_approver_is_unaffected_by_the_flag() {
    let env = env().await;
    policy(&env, json!({"forbid_self_approval": true})).await;
    let (_, revs) = requested(&env, &["n1"]).await;
    let p = json!({"kb_id": KB, "revision_id": revs[0]});
    as_(&env, &approver(&env), "kb/review.approve", p)
        .await
        .unwrap();
}

/// Principle 16: the flag is the owner's. A non-owner member, a stranger, an
/// agent principal and an agent carrying the owner's own principal all fail,
/// and the stored policy is unchanged; the guard covers this flag only.
/// Kills a set_policy that lets any caller, or an agent, set the flag, or
/// that refuses an owner's other switches.
#[tokio::test]
async fn only_the_owner_sets_the_flag_never_an_agent() {
    let env = env().await;
    policy(&env, json!({})).await;
    let p = json!({"kb_id": KB, "forbid_self_approval": true});
    for who in [&env.editor, &env.viewer, &env.stranger] {
        let r = call(&env, who, "kb/review.set_policy", p.clone()).await;
        assert!(r.is_err(), "a non-owner set the flag");
    }
    let mut agent = person("agent:abcdef0123456789");
    agent.kind = PrincipalKind::Agent;
    let r = crate::review::dispatch("kb/review.set_policy", &p, &env.store, &agent, limits()).await;
    assert_eq!(
        err_kind(r),
        "agent_forbidden",
        "an agent principal set the flag"
    );
    let mut as_owner = person(&env.owner);
    as_owner.kind = PrincipalKind::Agent;
    let r =
        crate::review::dispatch("kb/review.set_policy", &p, &env.store, &as_owner, limits()).await;
    assert_eq!(
        err_kind(r),
        "agent_forbidden",
        "an agent with the owner's principal set the flag"
    );
    let off = json!({"kb_id": KB, "forbid_self_approval": false});
    let r = crate::review::dispatch(
        "kb/review.set_policy",
        &off,
        &env.store,
        &as_owner,
        limits(),
    )
    .await;
    assert_eq!(
        err_kind(r),
        "agent_forbidden",
        "an agent turned the flag off"
    );
    // The other switches keep today's rule (ADR-117 D6 is not built here).
    let other = json!({"kb_id": KB, "in_force_on_approval": false});
    crate::review::dispatch(
        "kb/review.set_policy",
        &other,
        &env.store,
        &as_owner,
        limits(),
    )
    .await
    .expect("the owner's other switches are unchanged by this flag");
    let read = call(&env, &env.owner, "kb/review.policy", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(read["policy"]["forbid_self_approval"], json!(false));
    // The owner can, and it is a policy_changed event.
    let r = call(&env, &env.owner, "kb/review.set_policy", p)
        .await
        .unwrap();
    assert_eq!(r["policy"]["forbid_self_approval"], json!(true));
    let ev = event_objects(&env).await;
    let last = ev
        .iter()
        .rev()
        .find(|e| e["kind"] == json!("policy_changed"))
        .unwrap();
    assert!(last["payload"].to_string().contains("forbid_self_approval"));
}

/// The actual rule, pinned: ADR-113 stamps only `approval_record` and
/// `in_force_on_approval` into a request, so the flag is read live at the act.
/// Turning it on binds a request already open; turning it off is the owner's
/// recorded loosening and lets the author through.
#[tokio::test]
async fn the_flag_is_read_live_not_frozen_into_the_request() {
    let env = env().await;
    policy(&env, json!({})).await;
    let (_, revs) = requested(&env, &["n1"]).await;
    set_flag(&env, true).await;
    let r = as_(&env, &author(&env), "kb/review.approve", acked(&revs[0])).await;
    assert_eq!(err_kind(r), "author_cannot_approve");
    set_flag(&env, false).await;
    as_(&env, &author(&env), "kb/review.approve", acked(&revs[0]))
        .await
        .unwrap();
}

/// The flag binds the acts that approve, never the safe direction: under it,
/// a revision whose authors are unknown can still be rejected and, once in
/// force, derogated, by the same acknowledgement today's soft rule asks for.
/// Kills a flag applied to reject or derogate.
#[tokio::test]
async fn with_the_flag_on_reject_and_derogate_still_go_through_for_unknown_authors() {
    let env = env().await;
    policy(&env, json!({})).await;
    seed_edit(&env, "n1", 791).await;
    seed_edit(&env, "n2", 792).await;
    // n2 is approved and put in force while the flag is off, in its own request.
    let (rq2, revs2) = requested(&env, &["n2"]).await;
    as_(&env, &approver(&env), "kb/review.approve", acked(&revs2[0]))
        .await
        .unwrap();
    let mut force = acked(&revs2[0]);
    force["request_id"] = json!(rq2);
    force["effective_at"] = json!(NOW);
    as_(&env, &approver(&env), "kb/review.enter_into_force", force)
        .await
        .unwrap();
    let (rq1, revs1) = requested(&env, &["n1"]).await;
    set_flag(&env, true).await;
    let mut reject = acked(&revs1[0]);
    reject["request_id"] = json!(rq1);
    reject["reason"] = json!("Not ready.");
    as_(&env, &approver(&env), "kb/review.reject", reject)
        .await
        .unwrap();
    let mut derogate = acked(&revs2[0]);
    derogate["node_id"] = json!("n2");
    derogate["reason"] = json!("Superseded.");
    derogate["effective_at"] = json!(NOW);
    as_(&env, &approver(&env), "kb/review.derogate", derogate)
        .await
        .unwrap();
}

/// A store an earlier release left has no `forbid_self_approval` column:
/// upgrading it adds the column with the switch off, and the KB's other
/// settings read back unchanged. Kills a migration that defaults it on, and
/// a policy writer that does not store it.
#[test]
fn a_store_from_an_earlier_release_upgrades_with_the_switch_off() {
    use crate::review::store;
    let c = sqlite::Connection::open(":memory:").unwrap();
    store::ensure_schema(&c).unwrap();
    let mut p = store::Policy {
        review_enabled: true,
        forbid_self_approval: true,
        ..store::Policy::default()
    };
    store::put_policy(&c, "kb-old", &p).unwrap();
    assert!(
        store::policy(&c, "kb-old").unwrap().forbid_self_approval,
        "the writer stores the switch"
    );
    // As an earlier release left it: the table without the column.
    c.execute("ALTER TABLE kb_review_policy DROP COLUMN forbid_self_approval")
        .unwrap();
    store::ensure_schema(&c).unwrap();
    let got = store::policy(&c, "kb-old").unwrap();
    assert!(
        !got.forbid_self_approval,
        "an upgraded KB starts with the switch off"
    );
    assert!(got.review_enabled, "the KB's other settings are kept");
    p.forbid_self_approval = false;
    store::put_policy(&c, "kb-old", &p).unwrap();
    assert!(!store::policy(&c, "kb-old").unwrap().forbid_self_approval);
}

/// The refusal's whole `data`, the part a client branches on.
fn data_of(r: Result<Value, McpError>) -> Value {
    let e = r.expect_err("a refusal");
    e.data.as_deref().expect("a kinded refusal").clone()
}

/// Both self-approval refusals, for an author and for unknown authors, under
/// each policy, tell a client in `data` whether an acknowledgement would lift
/// them, and the retry proves it: `acknowledgeable` is true exactly when the
/// acknowledged call succeeds. Kills a field left off, a field that says the
/// same under both policies, and one that promises a retry that is refused.
#[tokio::test]
async fn a_self_approval_refusal_says_whether_an_acknowledgement_lifts_it() {
    for (client, forbid, unknown) in [
        (801, false, false),
        (802, false, true),
        (803, true, false),
        (804, true, true),
    ] {
        let env = env().await;
        policy(&env, json!({ "forbid_self_approval": forbid })).await;
        let who = if unknown {
            seed_edit(&env, "n1", client).await;
            approver(&env)
        } else {
            author(&env)
        };
        let (_, revs) = requested(&env, &["n1"]).await;
        let plain = json!({"kb_id": KB, "revision_id": revs[0]});
        let expected = match (forbid, unknown) {
            (true, _) => json!({"kind": "author_cannot_approve", "acknowledgeable": false,
                "policy": "forbid_self_approval"}),
            (false, false) => json!({"kind": "author_cannot_approve", "acknowledgeable": true}),
            (false, true) => json!({"kind": "authors_unknown", "acknowledgeable": true}),
        };
        let first = data_of(as_(&env, &who, "kb/review.approve", plain).await);
        assert_eq!(first, expected, "forbid={forbid} unknown={unknown}");
        let case = match (forbid, unknown) {
            (true, _) => "forbid_self_approval: an author or unknown authors, acknowledged or not",
            (false, false) => "an author, not acknowledged",
            (false, true) => "the authors cannot be established, not acknowledged",
        };
        assert_eq!(first, refusal(&fixture("approve"), case), "fixture {case}");
        let retry = as_(&env, &who, "kb/review.approve", acked(&revs[0])).await;
        assert_eq!(
            first["acknowledgeable"],
            json!(retry.is_ok()),
            "forbid={forbid} unknown={unknown}: {retry:?}"
        );
        if forbid {
            assert_eq!(data_of(retry), expected, "the acknowledged retry");
        }
    }
}

/// The policy never binds a rejection, so there the refusal stays
/// acknowledgeable under it. Kills a field read from the KB's policy rather
/// than from the rule the act applies.
#[tokio::test]
async fn under_the_policy_a_rejection_refusal_is_still_acknowledgeable() {
    let env = env().await;
    policy(&env, json!({"forbid_self_approval": true})).await;
    let (rq, revs) = requested(&env, &["n1"]).await;
    let p = json!({"kb_id": KB, "revision_id": revs[0], "request_id": rq, "reason": "No."});
    let who = author(&env);
    let d = data_of(as_(&env, &who, "kb/review.reject", p.clone()).await);
    assert_eq!(
        d,
        json!({"kind": "author_cannot_approve", "acknowledgeable": true})
    );
    let mut ack = p;
    ack["acknowledge_self_approval"] = json!(true);
    ack["override_reason"] = json!("Sole approver on duty.");
    as_(&env, &who, "kb/review.reject", ack).await.unwrap();
}
