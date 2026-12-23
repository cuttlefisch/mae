//! ADR-113 Amendment 7, the paths its first tests left open: the old value
//! K4 compares against, the queues showing a lowering's extra act, entry into
//! force after the list changed, the vocabulary node itself (K5), and K1's
//! one value. Each test names the declared mutant it kills
//! (`mutants/review-classification.toml`).

use std::sync::Arc;

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, signed_in, NOW};
use super::attach_tests::{pdf, put, with_blobs};
use super::classification_tests::{
    approve, approve_as, approve_list, classified, history_len, marking, owner_approver, publish,
    refusal, revision_id, submit, write, KEY, VOCAB,
};
use super::my_pending_tests::mine;
use super::*;
use crate::oauth_self_issue::PrincipalKind;

/// The owner as a listed reviewer, who performs a lowering's `reviewed`.
fn reviewer(env: &Env) -> ValidatedPrincipal {
    signed_in(&env.owner, &["reviewers"], PrincipalKind::Person)
}

async fn review(env: &Env, revision: &str) {
    let p = json!({"kb_id": KB, "revision_id": revision, "act": "reviewed"});
    as_(env, &reviewer(env), "kb/review.act", p).await.unwrap();
}

/// Whether approving `node`'s next revision waits for a review: requested,
/// then approve tried once. The revision is left open.
async fn waits_for_review(env: &Env, node: &str) -> (bool, String) {
    let id = revision_id(&submit(env, node).await.unwrap());
    let r = approve(env, &id).await;
    if let Err(e) = &r {
        assert_eq!(kind(e), "invalid_transition", "{e:?}");
    }
    (r.is_err(), id)
}

/// K4, finding 1: a predecessor approved with classification off has no
/// recorded value. Its frozen source is read instead; when that cannot say
/// which value it held (the key written twice), the change counts as a
/// lowering. A predecessor that held no value lowers nothing. Kills
/// `null-marking-not-lowering` and `unknown-prior-not-lowering`.
#[tokio::test]
async fn a_predecessor_with_no_recorded_value_is_judged_from_its_frozen_source() {
    let env = super::env().await;
    let editor = env.editor.clone();
    policy(
        &env,
        json!({"in_force_on_approval": true, "vocabulary_node": VOCAB,
            "classification_lowering_acts": ["reviewed"]}),
    )
    .await;
    approve_list(&env, "public internal restricted").await;
    // Classification off: approved, nothing recorded.
    write(&env, "n1", &editor, KEY, Some("restricted")).await;
    write(&env, "n2", &editor, KEY, Some("restricted")).await;
    write(&env, "n2", &editor, "Classification", Some("public")).await;
    for n in ["n1", "n2"] {
        publish(&env, n).await;
        assert_eq!(marking(&env, n).await, Value::Null, "{n}: nothing recorded");
    }
    classified(&env, json!({})).await;
    // n1 from restricted to public: a lowering, read from the source.
    write(&env, "n1", &editor, KEY, Some("public")).await;
    let (waits, id) = waits_for_review(&env, "n1").await;
    assert!(waits, "restricted to public is a lowering");
    review(&env, &id).await;
    approve(&env, &id).await.unwrap();
    // n2's source held two values: unknown, so even the top value waits.
    write(&env, "n2", &editor, "Classification", None).await;
    write(&env, "n2", &editor, KEY, Some("restricted")).await;
    let (waits, _) = waits_for_review(&env, "n2").await;
    assert!(waits, "a predecessor whose value is unknown");

    // A predecessor that held no value, approved with classification off:
    // nothing to lower.
    let env = super::env().await;
    let editor = env.editor.clone();
    policy(
        &env,
        json!({"in_force_on_approval": true, "vocabulary_node": VOCAB,
            "classification_lowering_acts": ["reviewed"]}),
    )
    .await;
    approve_list(&env, "public internal restricted").await;
    publish(&env, "n1").await;
    classified(&env, json!({})).await;
    write(&env, "n1", &editor, KEY, Some("public")).await;
    let (waits, _) = waits_for_review(&env, "n1").await;
    assert!(!waits, "no value before: not a lowering");
}

/// K4, finding 2: derogating the value in force, then approving a lower
/// one, is still a lowering: the old value is the one most recently in force.
/// Kills `prior-in-force-only`.
#[tokio::test]
async fn a_lowering_after_a_derogation_still_needs_the_stricter_policy() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal restricted").await;
    write(&env, "n1", &editor, KEY, Some("restricted")).await;
    publish(&env, "n1").await;
    let d = json!({"kb_id": KB, "node_id": "n1", "effective_at": NOW, "reason": "Withdrawn."});
    as_(&env, &approver(&env), "kb/review.derogate", d)
        .await
        .unwrap();
    write(&env, "n1", &editor, KEY, Some("public")).await;
    let (waits, id) = waits_for_review(&env, "n1").await;
    assert!(waits, "derogated restricted, then public");
    review(&env, &id).await;
    approve(&env, &id).await.unwrap();
    assert_eq!(marking(&env, "n1").await, json!("public"));
}

/// The capacities a `waiting_for` list names, in order.
fn capacities(w: &Value) -> Vec<String> {
    w.as_array()
        .unwrap()
        .iter()
        .map(|e| e["capacity"].as_str().unwrap().to_string())
        .collect()
}

/// K4, finding 3: a lowering's extra act shows wherever the acts it waits
/// for do: `status`, `pending`, and the reviewer's `my_pending`. A raise
/// shows only approval. Kills `status-hides-lowering`, `pending-hides-lowering`
/// and `my-pending-hides-lowering`.
#[tokio::test]
async fn a_lowering_shows_its_extra_act_in_every_queue() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal restricted").await;
    write(&env, "n1", &editor, KEY, Some("restricted")).await;
    write(&env, "n2", &editor, KEY, Some("public")).await;
    publish(&env, "n1").await;
    publish(&env, "n2").await;
    write(&env, "n1", &editor, KEY, Some("public")).await; // lowered
    write(&env, "n2", &editor, KEY, Some("internal")).await; // raised
    let lowered = revision_id(&submit(&env, "n1").await.unwrap());
    let raised = revision_id(&submit(&env, "n2").await.unwrap());
    for (node, want) in [("n1", vec!["review", "approve"]), ("n2", vec!["approve"])] {
        let s = call(
            &env,
            &env.owner,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node}),
        )
        .await
        .unwrap();
        assert_eq!(
            capacities(&s["in_review"]["waiting_for"]),
            want,
            "status {node}"
        );
    }
    let p = call(&env, &env.owner, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    for q in p["requests"].as_array().unwrap() {
        let rev = q["revisions"][0]["revision_id"].as_str().unwrap();
        let want = if rev == lowered {
            vec!["review", "approve"]
        } else {
            vec!["approve"]
        };
        assert_eq!(capacities(&q["waiting_for"]), want, "pending {rev}");
    }
    let m = mine(&env, &reviewer(&env), json!({})).await;
    let to_review: Vec<&str> = m["to_act"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["capacity"] == "review")
        .map(|e| e["revision_id"].as_str().unwrap())
        .collect();
    assert_eq!(to_review, vec![lowered.as_str()], "{m}");
    assert_ne!(lowered, raised);
}

/// Approve the vocabulary node's list `list` without needing it in force.
async fn approve_list_only(env: &Env, list: &str) {
    let editor = env.editor.clone();
    write(env, VOCAB, &editor, &format!("{KEY}_all"), Some(list)).await;
    let id = revision_id(&submit(env, VOCAB).await.unwrap());
    approve_as(env, &owner_approver(env), &id).await.unwrap();
}

/// A request's revision ids, in the order its nodes were named.
fn member_ids(r: &Value) -> Vec<String> {
    r["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["revision_id"].as_str().unwrap().to_string())
        .collect()
}

/// Finding 4: a value approved and then dropped from the list cannot enter
/// force, by `enter_into_force`, by the signed PDF that completes a set, or
/// by the approval that completes one. Kills `entry-unchecked`,
/// `signed-entry-unchecked` and `set-entry-unchecked`.
#[tokio::test]
async fn a_value_removed_from_the_list_cannot_enter_force() {
    // By the act: a set of two, only the second member's value dropped.
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    policy(&env, json!({"in_force_on_approval": false})).await;
    write(&env, "n1", &editor, KEY, Some("public")).await;
    write(&env, "n2", &editor, KEY, Some("internal")).await;
    let r = request(&env, &editor, &["n1", "n2"]).await.unwrap();
    for id in member_ids(&r) {
        approve(&env, &id).await.unwrap();
    }
    approve_list_only(&env, "public restricted").await;
    let f = json!({"kb_id": KB, "request_id": r["request_id"], "effective_at": NOW});
    let d = refusal(as_(&env, &approver(&env), "kb/review.enter_into_force", f).await);
    assert_eq!(
        (
            d["kind"].as_str(),
            d["node_id"].as_str(),
            d["value"].as_str()
        ),
        (Some("vocabulary_violation"), Some("n2"), Some("internal")),
        "{d}"
    );
    assert_eq!(marking(&env, "n1").await, Value::Null, "nothing in force");

    // By the signed PDF.
    let env = super::env().await;
    let editor = env.editor.clone();
    let _dir = with_blobs(&env);
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    policy(
        &env,
        json!({"approval_record": "signed_pdf", "reason": "The signed original."}),
    )
    .await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    let id = revision_id(&submit(&env, "n1").await.unwrap());
    approve(&env, &id).await.unwrap();
    approve_list_only(&env, "public restricted").await;
    let blob = put(&env, &pdf("signed")).await;
    let p = json!({"kb_id": KB, "revision_id": id, "blob_sha256": blob});
    let d = refusal(as_(&env, &approver(&env), "kb/review.attach_signed_pdf", p).await);
    assert_eq!(d["kind"], "vocabulary_violation", "{d}");
    assert_eq!(marking(&env, "n1").await, Value::Null, "nothing in force");

    // By the approval that completes a set.
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    write(&env, "n2", &editor, KEY, Some("public")).await;
    let r = request(&env, &editor, &["n1", "n2"]).await.unwrap();
    let ids = member_ids(&r);
    approve(&env, &ids[0]).await.unwrap();
    approve_list(&env, "public restricted").await;
    let d = refusal(approve(&env, &ids[1]).await);
    assert_eq!(
        (
            d["kind"].as_str(),
            d["node_id"].as_str(),
            d["value"].as_str()
        ),
        (Some("vocabulary_violation"), Some("n1"), Some("internal")),
        "{d}"
    );
    assert_eq!(marking(&env, "n1").await, Value::Null, "nothing in force");
}

/// Finding 5: `classification_required` cannot be turned on before the
/// vocabulary node has an approved list, and the vocabulary node itself, which
/// holds the list, is not checked. Kills `vocabulary-node-checked` and
/// `required-without-list`.
#[tokio::test]
async fn the_vocabulary_node_is_exempt_and_required_needs_a_list() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    let on = json!({"kb_id": KB, "classification_required": true});
    let d = refusal(call(&env, &env.owner, "kb/review.set_policy", on.clone()).await);
    assert_eq!(
        (d["kind"].as_str(), d["param"].as_str()),
        (Some("invalid_params"), Some("classification_required")),
        "{d}"
    );
    approve_list(&env, "public internal").await;
    call(&env, &env.owner, "kb/review.set_policy", on)
        .await
        .unwrap();
    // The vocabulary node holds no value, and one off its own list: both pass.
    approve_list(&env, "public internal restricted").await;
    write(&env, VOCAB, &editor, KEY, Some("unlisted")).await;
    approve_list(&env, "public internal restricted secret").await;
    assert_eq!(marking(&env, VOCAB).await, Value::Null, "nothing recorded");
    // Every other node still needs its value.
    assert_eq!(
        refusal(submit(&env, "n1").await)["kind"],
        "classification_missing"
    );
}

/// Finding 6, K1: a node holds the key once. Two spellings are refused even
/// when they agree, on a page and on the vocabulary node's `<KEY>_ALL`.
/// Kills `doubled-key-deduplicated` and `doubled-list-first-taken`.
#[tokio::test]
async fn a_key_written_twice_is_refused_even_with_one_value() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    write(&env, "n1", &editor, "CLASSIFICATION", Some("internal")).await;
    let d = refusal(submit(&env, "n1").await);
    assert_eq!(
        (d["kind"].as_str(), d["node_id"].as_str()),
        (Some("vocabulary_violation"), Some("n1")),
        "{d}"
    );
    let all = format!("{KEY}_all");
    write(&env, VOCAB, &editor, &all, Some("public internal")).await;
    write(
        &env,
        VOCAB,
        &editor,
        "Classification_ALL",
        Some("public internal secret"),
    )
    .await;
    let d = refusal(submit(&env, VOCAB).await);
    assert_eq!(
        (
            d["kind"].as_str(),
            d["node_id"].as_str(),
            d["field"].as_str()
        ),
        (
            Some("vocabulary_violation"),
            Some(VOCAB),
            Some(all.as_str())
        ),
        "{d}"
    );
}

/// K5: the vocabulary node's revision is approved by the KB's vocabulary
/// approver. Until per-type policies exist that is the KB-wide approver list,
/// so a listed approver who is not the owner is offered it and approves it,
/// as a KB the daemon owns (no person as owner) needs; an agent never does.
#[tokio::test]
async fn a_listed_approver_approves_the_vocabulary_node() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    write(&env, VOCAB, &editor, &format!("{KEY}_all"), Some("public")).await;
    let id = revision_id(&submit(&env, VOCAB).await.unwrap());
    let offered = |m: &Value| {
        m["to_act"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["revision_id"] == json!(id) && e["capacity"] == "approve")
    };
    assert!(offered(&mine(&env, &approver(&env), json!({})).await));
    let owner_agent = signed_in(&env.owner, &["approvers"], PrincipalKind::Agent);
    assert_eq!(
        err_kind(approve_as(&env, &owner_agent, &id).await),
        "agent_forbidden"
    );
    approve(&env, &id).await.unwrap();
    write(&env, "n1", &editor, KEY, Some("public")).await;
    publish(&env, "n1").await;
    assert_eq!(marking(&env, "n1").await, json!("public"));
}

/// Finding 8: the list changes between `request`'s first check and its write
/// (paused inside the freeze); the check under the writer refuses. Kills
/// `request-writer-recheck-skipped`.
#[tokio::test]
async fn a_list_replaced_during_the_freeze_is_the_one_request_applies() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    write(&env, VOCAB, &editor, &format!("{KEY}_all"), Some("public")).await;
    let vocab = revision_id(&submit(&env, VOCAB).await.unwrap());
    let v = version(&env, "n1").await;
    let pause = env.store.pause_next(|p| &p.freeze);
    let store = Arc::clone(&env.store);
    let who = editor.clone();
    let asked = tokio::spawn(async move {
        let p = json!({"kb_id": KB, "nodes": [{"node_id": "n1", "version": v}], "reason": "r"});
        call_on(&store, &who, "kb/review.request", p).await
    });
    pause.reached.notified().await;
    approve_as(&env, &owner_approver(&env), &vocab)
        .await
        .unwrap();
    pause.proceed.notify_one();
    let d = refusal(asked.await.unwrap());
    assert_eq!(
        (d["kind"].as_str(), d["value"].as_str()),
        (Some("vocabulary_violation"), Some("internal")),
        "{d}"
    );
}

/// Finding 8, K5: an agent naming any classification field is refused,
/// whatever the value, including `null`, `false` and the empty list that
/// would turn a check off. Kills `agent-may-clear-classification`.
#[tokio::test]
async fn an_agent_cannot_clear_a_classification_field() {
    let env = super::env().await;
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal").await;
    policy(&env, json!({"classification_required": true})).await;
    let agent = signed_in(&env.owner, &[], PrincipalKind::Agent);
    for f in [
        "classification_key",
        "classification_required",
        "classification_lowering_acts",
        "vocabulary_node",
    ] {
        for v in [Value::Null, json!(false), json!([])] {
            let p = json!({"kb_id": KB, f: v});
            let r = as_(&env, &agent, "kb/review.set_policy", p).await;
            assert_eq!(err_kind(r), "agent_forbidden", "{f} = {v}");
        }
    }
    let p = call(&env, &env.owner, "kb/review.policy", json!({"kb_id": KB}))
        .await
        .unwrap()["policy"]
        .clone();
    assert_eq!(
        (
            &p["classification_key"],
            &p["classification_required"],
            &p["classification_lowering_acts"],
            &p["vocabulary_node"]
        ),
        (
            &json!(KEY),
            &json!(true),
            &json!(["reviewed"]),
            &json!(VOCAB)
        ),
        "{p}"
    );
}

/// K4 end to end: dropping the value is a lowering, and so is any change
/// from a value the list no longer holds. Kills `removal-not-lowering` and
/// `off-list-prior-not-lowering`.
#[tokio::test]
async fn dropping_the_value_or_leaving_an_unlisted_one_is_a_lowering() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal restricted").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    write(&env, "n2", &editor, KEY, Some("restricted")).await;
    publish(&env, "n1").await;
    publish(&env, "n2").await;
    write(&env, "n1", &editor, KEY, None).await;
    let (waits, id) = waits_for_review(&env, "n1").await;
    assert!(waits, "dropping internal");
    review(&env, &id).await;
    approve(&env, &id).await.unwrap();
    assert_eq!(marking(&env, "n1").await, Value::Null);

    approve_list(&env, "public internal").await;
    write(&env, "n2", &editor, KEY, Some("internal")).await;
    let (waits, _) = waits_for_review(&env, "n2").await;
    assert!(waits, "from restricted, no longer listed");
}

/// The open requests `kb/review.pending` lists.
async fn open_count(env: &Env) -> usize {
    let p = call(env, &env.owner, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    p["requests"].as_array().unwrap().len()
}

/// K2: the vocabulary node is requested on its own, so no page in its set is
/// judged against the list its revision replaces. Refused before anything is
/// frozen. Kills `vocabulary-node-in-a-set`.
#[tokio::test]
async fn the_vocabulary_node_is_requested_on_its_own() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    write(&env, VOCAB, &editor, &format!("{KEY}_all"), Some("public")).await;
    let before = (
        history_len(&env, VOCAB).await,
        history_len(&env, "n1").await,
    );
    for set in [[VOCAB, "n1"], ["n1", VOCAB]] {
        let d = refusal(request(&env, &editor, &set).await);
        assert_eq!(
            (d["kind"].as_str(), d["param"].as_str()),
            (Some("invalid_params"), Some("nodes")),
            "{set:?}: {d}"
        );
    }
    let after = (
        history_len(&env, VOCAB).await,
        history_len(&env, "n1").await,
    );
    assert_eq!(after, before, "nothing frozen");
    assert_eq!(open_count(&env).await, 0);
    request(&env, &editor, &[VOCAB]).await.unwrap();
}

/// K2: the vocabulary node re-pointed at a member while the set is being
/// frozen: the check under the writer refuses. Kills
/// `vocabulary-set-writer-unchecked`.
#[tokio::test]
async fn a_node_made_the_vocabulary_node_during_the_freeze_refuses_its_set() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    let nodes = json!([
        {"node_id": "n1", "version": version(&env, "n1").await},
        {"node_id": "n2", "version": version(&env, "n2").await},
    ]);
    let pause = env.store.pause_next(|p| &p.freeze);
    let store = Arc::clone(&env.store);
    let who = editor.clone();
    let asked = tokio::spawn(async move {
        let p = json!({"kb_id": KB, "nodes": nodes, "reason": "r"});
        call_on(&store, &who, "kb/review.request", p).await
    });
    pause.reached.notified().await;
    policy(&env, json!({"vocabulary_node": "n2"})).await;
    pause.proceed.notify_one();
    let d = refusal(asked.await.unwrap());
    assert_eq!(
        (d["kind"].as_str(), d["param"].as_str()),
        (Some("invalid_params"), Some("nodes")),
        "{d}"
    );
    assert_eq!(open_count(&env).await, 0);
}

/// K2: while a revision is in review, or approved and not yet in force,
/// neither `vocabulary_node` nor `classification_key` moves, so no pending
/// node is exempted or judged under another key. Kills
/// `vocabulary-repointed-while-open`.
#[tokio::test]
async fn the_key_and_vocabulary_node_stay_while_a_request_is_open() {
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    policy(&env, json!({"in_force_on_approval": false})).await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    let r = submit(&env, "n1").await.unwrap();
    let changes = [
        ("vocabulary_node", json!("n1")),
        ("vocabulary_node", Value::Null),
        ("classification_key", json!("marking")),
        ("classification_key", Value::Null),
    ];
    for state in ["in_review", "approved"] {
        for (field, value) in &changes {
            let p = json!({"kb_id": KB, *field: value});
            let d = refusal(call(&env, &env.owner, "kb/review.set_policy", p).await);
            assert_eq!(
                (d["kind"].as_str(), d["param"].as_str()),
                (Some("invalid_params"), Some(*field)),
                "{state} {field}={value}: {d}"
            );
        }
        // Their present values, and every other field, are still accepted.
        policy(
            &env,
            json!({"vocabulary_node": VOCAB, "classification_key": KEY,
                "classification_lowering_acts": []}),
        )
        .await;
        if state == "in_review" {
            approve(&env, &revision_id(&r)).await.unwrap();
        }
    }
    let f = json!({"kb_id": KB, "request_id": r["request_id"], "effective_at": NOW});
    as_(&env, &approver(&env), "kb/review.enter_into_force", f)
        .await
        .unwrap();
    for (field, value) in changes {
        policy(&env, json!({ field: value })).await;
    }
}

/// The refusal entry into force gives a lowering whose extra act is missing.
fn awaits_review(d: &Value) {
    assert_eq!(d["kind"], "invalid_transition", "{d}");
    assert_eq!(d["from"], "approved", "{d}");
}

/// K4 at entry into force: a revision that became a lowering after its
/// approval (the list reordered, or lowering acts newly set) does not enter
/// force without the act, by any of the three paths; requested again, it
/// takes the act and enters. Kills `entry-ignores-lowering-acts`.
#[tokio::test]
async fn a_revision_that_became_a_lowering_needs_its_act_to_enter_force() {
    // By the act: the list reordered after approval.
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal restricted").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    publish(&env, "n1").await;
    policy(&env, json!({"in_force_on_approval": false})).await;
    write(&env, "n1", &editor, KEY, Some("restricted")).await;
    let r = submit(&env, "n1").await.unwrap();
    approve(&env, &revision_id(&r)).await.unwrap();
    approve_list_only(&env, "public restricted internal").await;
    let f = json!({"kb_id": KB, "request_id": r["request_id"], "effective_at": NOW});
    let e = as_(&env, &approver(&env), "kb/review.enter_into_force", f).await;
    let message = e.as_ref().unwrap_err().message.clone();
    awaits_review(&refusal(e));
    assert!(
        message.contains("waiting for its reviewed act"),
        "{message}"
    );
    assert_eq!(marking(&env, "n1").await, json!("internal"));
    let w = json!({"kb_id": KB, "request_id": r["request_id"], "reason": "Now a lowering."});
    call(&env, &editor, "kb/review.withdraw", w).await.unwrap();
    let again = submit(&env, "n1").await.unwrap();
    review(&env, &revision_id(&again)).await;
    approve(&env, &revision_id(&again)).await.unwrap();
    let f = json!({"kb_id": KB, "request_id": again["request_id"], "effective_at": NOW});
    as_(&env, &approver(&env), "kb/review.enter_into_force", f)
        .await
        .unwrap();
    assert_eq!(marking(&env, "n1").await, json!("restricted"));

    // By the approval that completes a set: lowering acts newly set.
    let env = super::env().await;
    let editor = env.editor.clone();
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    publish(&env, "n1").await;
    write(&env, "n1", &editor, KEY, Some("public")).await;
    write(&env, "n2", &editor, KEY, Some("public")).await;
    let ids = member_ids(&request(&env, &editor, &["n1", "n2"]).await.unwrap());
    approve(&env, &ids[0]).await.unwrap();
    policy(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    awaits_review(&refusal(approve(&env, &ids[1]).await));
    assert_eq!(marking(&env, "n1").await, json!("internal"));

    // By the signed PDF.
    let env = super::env().await;
    let editor = env.editor.clone();
    let _dir = with_blobs(&env);
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    publish(&env, "n1").await;
    policy(
        &env,
        json!({"approval_record": "signed_pdf", "reason": "The signed original."}),
    )
    .await;
    write(&env, "n1", &editor, KEY, Some("public")).await;
    let id = revision_id(&submit(&env, "n1").await.unwrap());
    approve(&env, &id).await.unwrap();
    policy(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    let blob = put(&env, &pdf("signed")).await;
    let p = json!({"kb_id": KB, "revision_id": id, "blob_sha256": blob});
    awaits_review(&refusal(
        as_(&env, &approver(&env), "kb/review.attach_signed_pdf", p).await,
    ));
    assert_eq!(marking(&env, "n1").await, json!("internal"));
}
