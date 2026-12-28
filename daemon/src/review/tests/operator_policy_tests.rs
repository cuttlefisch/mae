//! `mae-daemon kb review set-policy` (`review::operator_set_policy`): the
//! review policy of a KB this daemon owns, set by the local operator. A seeded
//! KB has no person as its owner, so without it nobody could ever enable
//! review on one. Each test pins one rule against the listener's
//! `kb/review.set_policy`, which it must match except for who acts.

use serde_json::{json, Value};

use super::*;
use crate::review::operator_set_policy;

const OP_KB: &str = "kb-operated";

/// A KB the daemon itself owns, as a seed makes one.
async fn daemon_owned(env: &Env) {
    add_kb(
        &env.store,
        OP_KB,
        &env.daemon.fingerprint(),
        &env.editor,
        &env.viewer,
    )
    .await;
}

/// The chain's events of `kind`, each the signed record its line carries
/// (base64 JSON in `canonical`).
async fn policy_events(env: &Env, kb: &str) -> Vec<Value> {
    use base64::Engine as _;
    let all = crate::review::export_lines(&env.store, kb).await.unwrap();
    all.iter()
        .filter_map(|l| l["canonical"].as_str())
        .map(|c| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(c).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        })
        .filter(|e| e["kind"] == json!("policy_changed"))
        .collect()
}

#[tokio::test]
async fn the_operator_sets_a_daemon_owned_kbs_policy_and_is_recorded_as_the_operator() {
    let env = env().await;
    daemon_owned(&env).await;
    let p = json!({"kb_id": OP_KB, "review_enabled": true, "in_force_on_approval": true,
        "reviewers": [{"group": "reviewers"}], "approvers": [{"group": "approvers"}]});
    let out = operator_set_policy(&env.store, OP_KB, &p, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["review_enabled"], json!(true));
    assert_eq!(out["policy"]["in_force_on_approval"], json!(true));
    assert_eq!(out["policy"]["approvers"], json!([{"group": "approvers"}]));

    let ev = policy_events(&env, OP_KB).await;
    assert_eq!(ev.len(), 1, "{ev:?}");
    let actor = &ev[0]["actor"];
    assert_eq!(actor["principal"], json!("operator:local"));
    assert_eq!(actor["kind"], json!("operator"));
    assert_eq!(actor["os_user"], json!("alice"));
    assert_eq!(actor["sign_in"], Value::Null);

    // It takes effect: the KB's editor can now request a review.
    let state = env
        .store
        .encode_state(&mae_sync::kb_node_doc_name(OP_KB, "n1"))
        .await
        .unwrap();
    let version = KbNodeDoc::from_bytes(&state).unwrap().version();
    let req = json!({"kb_id": OP_KB, "nodes": [{"node_id": "n1", "version": version}],
        "reason": "first issue"});
    call(&env, &env.editor, "kb/review.request", req)
        .await
        .unwrap();

    // The same policy again changes nothing and records nothing.
    operator_set_policy(&env.store, OP_KB, &p, "alice")
        .await
        .unwrap();
    assert_eq!(policy_events(&env, OP_KB).await.len(), 1);
}

#[tokio::test]
async fn a_kb_a_person_owns_is_refused_and_left_as_it_was() {
    let env = env().await;
    let p = json!({"kb_id": KB, "review_enabled": true});
    let e = operator_set_policy(&env.store, KB, &p, "alice")
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "role_forbidden");
    assert!(e.message.contains("not this daemon"), "{}", e.message);
    assert!(policy_events(&env, KB).await.is_empty());
    // and a KB that does not exist is not reported as one
    let gone = json!({"kb_id": "kb-nowhere", "review_enabled": true});
    assert!(
        operator_set_policy(&env.store, "kb-nowhere", &gone, "alice")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_e2e_kb_is_refused_as_the_listener_refuses_it() {
    let env = env().await;
    let mut coll = KbCollectionDoc::new_owned("kb-sealed", &env.daemon.fingerprint(), "daemon");
    coll.set_transport_policy(TransportPolicy::Hub);
    // The owner's signed switch (#1111: the flag alone is refused).
    let d = &env.daemon;
    let (fp, pk) = (d.fingerprint(), d.public().to_bytes());
    let _ = coll.author_e2e_genesis("kb-sealed", &fp, &d.secret_bytes(), &pk, vec![7; 80], 0);
    env.store
        .share_doc(
            "kbc:kb-sealed",
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    let p = json!({"kb_id": "kb-sealed", "review_enabled": true});
    let e = operator_set_policy(&env.store, "kb-sealed", &p, "alice")
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "e2e_unsupported");
}

/// The operator's input is judged by the listener's own validation: each bad
/// policy gets the same refusal from both, and nothing is written.
#[tokio::test]
async fn bad_input_gets_the_same_refusal_as_the_listener_gives_the_owner() {
    let env = env().await;
    daemon_owned(&env).await;
    let bad = [
        json!({"approval_record": "carved in stone"}),
        json!({"reviewers": "everyone"}),
        json!({"approvers": [{"member": "not-a-fingerprint"}]}),
        json!({"review_enabled": "yes"}),
        json!({"required_acts": ["dance"]}),
    ];
    for b in bad {
        let mut on_kb = b.clone();
        on_kb["kb_id"] = json!(KB);
        let owner = call(&env, &env.owner, "kb/review.set_policy", on_kb)
            .await
            .unwrap_err();
        let mut on_op = b.clone();
        on_op["kb_id"] = json!(OP_KB);
        let op = operator_set_policy(&env.store, OP_KB, &on_op, "alice")
            .await
            .unwrap_err();
        assert_eq!(
            (kind(&op), op.message.clone()),
            (kind(&owner), owner.message),
            "{b}"
        );
    }
    assert!(policy_events(&env, OP_KB).await.is_empty());
}

/// A KB this daemon owns is an organisation's, and its directory is the one
/// source of who may act or read drafts (owner, 2026-12-07): a named member on
/// any list is refused `group_performer_required`, naming the list, before the
/// person check, and nothing is recorded; the same lists in groups are
/// accepted. The listener's owner, on a KB a person owns, may still name
/// members. Kills dropping the rule, or applying it to a person's KB.
#[tokio::test]
async fn an_organisation_kb_names_groups_only() {
    let env = env().await;
    daemon_owned(&env).await;
    for list in ["reviewers", "approvers", "draft_readers"] {
        let p = json!({"kb_id": OP_KB, list: [{"group": "g"}, {"member": fp("someone")}]});
        let e = operator_set_policy(&env.store, OP_KB, &p, "alice")
            .await
            .unwrap_err();
        assert_eq!(kind(&e), "group_performer_required", "{list}");
        assert_eq!(e.data.as_deref().unwrap()["list"], json!(list));
    }
    assert!(
        policy_events(&env, OP_KB).await.is_empty(),
        "nothing recorded"
    );
    let groups = json!({"kb_id": OP_KB, "review_enabled": true,
        "reviewers": [{"group": "r"}], "approvers": [{"group": "a"}],
        "draft_readers": [{"group": "d"}]});
    let out = operator_set_policy(&env.store, OP_KB, &groups, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["draft_readers"], json!([{"group": "d"}]));
    assert_eq!(policy_events(&env, OP_KB).await.len(), 1);

    let named = json!({"kb_id": KB, "approvers": [{"member": fp("someone")}]});
    let e = call(&env, &env.owner, "kb/review.set_policy", named)
        .await
        .unwrap_err();
    assert_eq!(
        kind(&e),
        "performer_not_person",
        "a person's KB keeps named members"
    );
}

/// An operator act has no IdP sign-in to hold a second factor; switching the
/// requirement on (which binds the approvers) needs none from the operator,
/// but, as over the listener, only on a daemon that accepts one. Switching it
/// off is always open: it is how a KB left bound to none recovers.
#[tokio::test]
async fn the_operator_needs_no_second_factor_but_the_daemon_must_accept_one() {
    let env = env().await;
    daemon_owned(&env).await;
    let on = json!({"kb_id": OP_KB, "review_enabled": true, "approval_requires_mfa": true});
    let e = operator_set_policy(&env.store, OP_KB, &on, "alice")
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "second_factor_unconfigured");
    assert!(policy_events(&env, OP_KB).await.is_empty());

    // A KB already bound with nothing accepted (configuration changed since).
    env.store
        .review_write(|c| {
            let mut p = crate::review::store::policy(c, OP_KB)?;
            p.approval_requires_mfa = true;
            crate::review::store::put_policy(c, OP_KB, &p)
        })
        .await
        .unwrap();
    let off = json!({"kb_id": OP_KB, "approval_requires_mfa": false});
    let out = operator_set_policy(&env.store, OP_KB, &off, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["approval_requires_mfa"], json!(false));

    env.store.set_step_up_rule(crate::sign_in::StepUpRule {
        rule: crate::sign_in::SecondFactorRule {
            amr: vec!["mfa".into()],
            acr: Vec::new(),
        },
        max_age_secs: 300,
        every_person_act: false,
    });
    let out = operator_set_policy(&env.store, OP_KB, &on, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["approval_requires_mfa"], json!(true));
}

/// An open request does not block a change, as it does not over the listener:
/// the request keeps the policy frozen into it.
#[tokio::test]
async fn an_open_request_does_not_block_a_change() {
    let env = env().await;
    daemon_owned(&env).await;
    let on = json!({"kb_id": OP_KB, "review_enabled": true, "approvers": [{"group": "a"}]});
    operator_set_policy(&env.store, OP_KB, &on, "alice")
        .await
        .unwrap();
    let state = env
        .store
        .encode_state(&mae_sync::kb_node_doc_name(OP_KB, "n2"))
        .await
        .unwrap();
    let version = KbNodeDoc::from_bytes(&state).unwrap().version();
    let req = json!({"kb_id": OP_KB, "nodes": [{"node_id": "n2", "version": version}],
        "reason": "issue"});
    call(&env, &env.editor, "kb/review.request", req)
        .await
        .unwrap();
    let change = json!({"kb_id": OP_KB, "approvers": [{"group": "b"}]});
    let out = operator_set_policy(&env.store, OP_KB, &change, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["approvers"], json!([{"group": "b"}]));
}

/// A running daemon takes the change on its operator socket (the CLI's live
/// path), records it the same way, and refuses the socket's own malformed input.
#[cfg(unix)]
#[tokio::test]
async fn a_running_daemon_takes_it_on_the_operator_socket() {
    let env = env().await;
    daemon_owned(&env).await;
    let dir = tempfile::tempdir().unwrap();
    let path = crate::operator_socket::path(dir.path());
    let listener = crate::operator_socket::bind(&path).await.unwrap();
    let server = tokio::spawn(crate::operator_socket::serve(
        listener,
        std::sync::Arc::clone(&env.store),
        Default::default(),
        None,
    ));
    let req = json!({"kb_id": OP_KB, "os_user": "bob",
        "policy": {"review_enabled": true, "approvers": [{"group": "approvers"}]}});
    let out = crate::operator_socket::request(&path, "review.set_policy", req)
        .await
        .unwrap()
        .expect("a daemon answers");
    assert_eq!(out["policy"]["review_enabled"], json!(true));
    let ev = policy_events(&env, OP_KB).await;
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!(ev[0]["actor"]["kind"], json!("operator"));
    assert_eq!(ev[0]["actor"]["os_user"], json!("bob"));

    let not_obj = json!({"kb_id": OP_KB, "os_user": "bob", "policy": "on"});
    let e = crate::operator_socket::request(&path, "review.set_policy", not_obj)
        .await
        .unwrap_err();
    assert!(e.contains("JSON object"), "{e}");
    let theirs = json!({"kb_id": KB, "os_user": "bob", "policy": {"review_enabled": true}});
    let e = crate::operator_socket::request(&path, "review.set_policy", theirs)
        .await
        .unwrap_err();
    assert!(e.contains("not this daemon"), "{e}");
    let anonymous = json!({"kb_id": OP_KB, "policy": {"review_enabled": false}});
    let e = crate::operator_socket::request(&path, "review.set_policy", anonymous)
        .await
        .unwrap_err();
    assert!(e.contains("os_user is required"), "{e}");
    // A name no login name can be (it would forge or spoof the record) is
    // refused like a missing one: the socket checks what the CLI sends.
    for forged in [
        "bob smith",
        "bob\u{202E}x",
        "operator:local",
        "bob\nkind=person",
    ] {
        let req = json!({"kb_id": OP_KB, "os_user": forged, "policy": {"review_enabled": false}});
        let e = crate::operator_socket::request(&path, "review.set_policy", req)
            .await
            .unwrap_err();
        assert!(e.contains("as a login name"), "{forged:?}: {e}");
    }
    assert_eq!(policy_events(&env, OP_KB).await.len(), 1, "nothing written");
    server.abort();
    let _ = server.await;
}

/// The writer judges an organisation's lists again on the row it holds, not
/// only on the gate's earlier read: a row another change left holding a named
/// member (here put there directly, as a concurrent write would) refuses a
/// change that does not touch the lists, rather than carrying the member
/// forward. On a person's KB the same row is no refusal. Kills the writer
/// trusting the gate's snapshot.
#[tokio::test]
async fn the_writer_judges_an_organisations_lists_on_the_row_it_holds() {
    let env = env().await;
    daemon_owned(&env).await;
    let row = crate::review::store::Policy {
        approvers: vec![crate::review::store::Performer::Member(fp("someone"))],
        ..Default::default()
    };
    let kb = OP_KB.to_string();
    env.store
        .review_write(move |c| {
            crate::review::store::put_policy(c, &kb, &row).map(Ok::<(), McpError>)
        })
        .await
        .unwrap()
        .unwrap();
    for (org, refused) in [(true, true), (false, false)] {
        let (signer, op) = (Arc::clone(&env.daemon), env.store.step_up_rule());
        let params = json!({"kb_id": OP_KB, "review_enabled": true});
        let actor = crate::review::methods::PolicyActor::Operator {
            os_user: "alice".into(),
        };
        let kb = OP_KB.to_string();
        let r = env
            .store
            .review_write(move |c| {
                crate::review::methods::write_policy(
                    c,
                    &signer,
                    (&kb, &params, &actor, &op),
                    (org, 1),
                )
            })
            .await
            .unwrap();
        match r {
            Err(e) => assert!(
                refused && kind(&e) == "group_performer_required",
                "{org}: {e:?}"
            ),
            Ok(v) => assert!(!refused, "{org}: written {v}"),
        }
    }
}

/// The self-approval switch (ADR-124 D5) on a KB the daemon owns: no person
/// owns a seeded KB, so the operator is the one who turns it on, and off. The
/// person-only check belongs to the listener's `kb/review.set_policy`; this
/// path is the operator's own, recorded as the operator.
#[tokio::test]
async fn the_operator_turns_the_self_approval_switch_on_and_off_on_a_daemon_owned_kb() {
    let env = env().await;
    daemon_owned(&env).await;
    let on = json!({"kb_id": OP_KB, "forbid_self_approval": true});
    let out = operator_set_policy(&env.store, OP_KB, &on, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["forbid_self_approval"], json!(true));
    let read = call(
        &env,
        &env.editor,
        "kb/review.policy",
        json!({"kb_id": OP_KB}),
    )
    .await
    .unwrap();
    assert_eq!(read["policy"]["forbid_self_approval"], json!(true));
    let ev = policy_events(&env, OP_KB).await;
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!(ev[0]["actor"]["kind"], json!("operator"));

    let off = json!({"kb_id": OP_KB, "forbid_self_approval": false});
    let out = operator_set_policy(&env.store, OP_KB, &off, "alice")
        .await
        .unwrap();
    assert_eq!(out["policy"]["forbid_self_approval"], json!(false));
    assert_eq!(policy_events(&env, OP_KB).await.len(), 2);
}
