//! ADR-117 D9 (a): who the auditor is, and that the role opens
//! `kb/review.events` and nothing else. The attacker: someone holding part of
//! what makes an auditor (the group, a person binding, a second factor) but not
//! all of it, and an auditor reaching past the one read.

use mae_sync::kb::{Encryption, KbCollectionDoc, Transport, TransportPolicy};
use serde_json::{json, Value};

use super::*;
use crate::collab_handler::{kb_access, AccessDecision, Caller, KbOp};
use crate::sign_in::{SecondFactorRule, SignIn, StepUpRule};

const GROUP: &str = "mae-auditors";

/// The KB with review on, one event in its chain, and `[audit] groups` set.
async fn audited_env(groups: &[&str]) -> Env {
    let env = env().await;
    enable(&env).await;
    env.store.set_step_up_rule(StepUpRule {
        rule: SecondFactorRule {
            amr: vec!["mfa".into()],
            acr: vec!["strong".into()],
        },
        ..StepUpRule::default()
    });
    env.store
        .set_audit_groups(groups.iter().map(|g| g.to_string()).collect());
    env
}

/// A bound IdP person whose sign-in carried `groups` and `amr`. `auth_time` is
/// long past: the auditor needs no fresh second factor.
fn signed_in(p: &str, groups: &[&str], amr: &[&str]) -> ValidatedPrincipal {
    ValidatedPrincipal {
        sign_in: Some(SignIn {
            amr: amr.iter().map(|v| v.to_string()).collect(),
            auth_time: Some(1),
            groups: groups.iter().map(|g| g.to_string()).collect(),
            ..SignIn::default()
        }),
        ..person(p)
    }
}

fn auditor() -> ValidatedPrincipal {
    signed_in(&fp("auditor"), &["staff", GROUP], &["pwd", "mfa"])
}

async fn events(env: &Env, who: &ValidatedPrincipal) -> Result<Value, McpError> {
    let p = json!({"kb_id": KB});
    crate::review::dispatch("kb/review.events", &p, &env.store, who, limits()).await
}

#[tokio::test]
async fn an_auditor_reads_the_chain_of_a_kb_it_is_no_member_of() {
    let env = audited_env(&[GROUP]).await;
    let owners = events(&env, &person(&env.owner)).await.unwrap();
    let got = events(&env, &auditor()).await.unwrap();
    assert_eq!(got["events"], owners["events"]);
    assert_eq!(got["header"], owners["header"]);
    assert!(!got["events"].as_array().unwrap().is_empty());
    assert!(got["head"].is_object());
}

#[tokio::test]
async fn an_auditor_who_is_a_member_below_owner_reads_too() {
    let env = audited_env(&[GROUP]).await;
    let who = signed_in(&env.viewer, &[GROUP], &["mfa"]);
    events(&env, &who).await.unwrap();
}

/// A stranger and a viewer of the KB, each as `shape` leaves them, get the
/// refusals they got before there was an auditor.
async fn refused_as_before(groups: &[&str], shape: impl Fn(&str) -> ValidatedPrincipal) {
    let env = audited_env(groups).await;
    let stranger = shape(&env.stranger);
    assert_eq!(err_kind(events(&env, &stranger).await), "not_member");
    let viewer = shape(&env.viewer);
    assert_eq!(err_kind(events(&env, &viewer).await), "role_forbidden");
}

#[tokio::test]
async fn without_an_audit_group_in_the_token_there_is_no_auditor() {
    refused_as_before(&[GROUP], |p| {
        signed_in(p, &["staff", "Mae-Auditors"], &["mfa"])
    })
    .await;
}

#[tokio::test]
async fn a_group_the_daemon_does_not_name_grants_nothing() {
    refused_as_before(&["other-auditors"], |p| signed_in(p, &[GROUP], &["mfa"])).await;
}

#[tokio::test]
async fn an_empty_audit_list_grants_nothing() {
    refused_as_before(&[], |p| signed_in(p, &[GROUP, ""], &["mfa"])).await;
}

#[tokio::test]
async fn without_a_second_factor_at_sign_in_there_is_no_auditor() {
    refused_as_before(&[GROUP], |p| signed_in(p, &[GROUP], &["pwd"])).await;
}

/// `amr` is what counts (ADR-113 E8): an accepted `acr` value does not.
#[tokio::test]
async fn an_acr_value_is_not_the_second_factor() {
    refused_as_before(&[GROUP], |p| {
        let mut who = signed_in(p, &[GROUP], &["pwd"]);
        who.sign_in.as_mut().unwrap().acr = Some("strong".into());
        who
    })
    .await;
}

/// A binding that is not a person's, and an agent principal (ADR-118's
/// `agent:<id>`), whatever their claims say.
#[tokio::test]
async fn an_agent_is_never_an_auditor() {
    refused_as_before(&[GROUP], |p| {
        let mut who = signed_in(p, &[GROUP], &["mfa"]);
        who.kind = PrincipalKind::Agent;
        who
    })
    .await;
    let env = audited_env(&[GROUP]).await;
    let mut agent = signed_in(&fp("agent"), &[GROUP], &["mfa"]);
    agent.principal = "agent:9f2c".into();
    agent.kind = PrincipalKind::Agent;
    assert_eq!(err_kind(events(&env, &agent).await), "not_member");
}

/// A self-issued token (an operator's, an agent's) is no sign-in, and a person
/// kind on it must not count.
#[tokio::test]
async fn a_self_issued_token_is_never_an_auditor() {
    refused_as_before(&[GROUP], |p| {
        let mut who = signed_in(p, &[GROUP], &["mfa"]);
        who.credential = Credential::SelfIssued;
        who
    })
    .await;
}

#[tokio::test]
async fn the_role_opens_no_write_no_content_and_no_other_read() {
    let env = audited_env(&[GROUP]).await;
    let who = auditor();
    events(&env, &who).await.unwrap();
    for (method, params) in [
        ("kb/review.set_policy", json!({"review_enabled": false})),
        (
            "kb/review.set_code",
            json!({"node_id": "n1", "code": "PRO-001"}),
        ),
        ("kb/review.request", json!({"node_ids": ["n1"]})),
        ("kb/review.status", json!({"node_id": "n1"})),
        ("kb/review.pending", json!({})),
        ("kb/review.policy", json!({})),
    ] {
        let mut p = params;
        p["kb_id"] = json!(KB);
        let got = crate::review::dispatch(method, &p, &env.store, &who, limits()).await;
        assert_eq!(err_kind(got), "not_member", "{method}");
    }
    for method in ["kb/query.get", "kb/query.search", "kb/query.revisions"] {
        let p = json!({"kb_id": KB, "node_id": "n1", "query": "Body"});
        let caller = Caller::signed_in(&who);
        let got = kb_query::dispatch(method, &p, &env.store, caller, limits()).await;
        assert_eq!(err_kind(got), "not_member", "{method}");
    }
    for op in [KbOp::Read, KbOp::Edit, KbOp::Manage] {
        let got = kb_access(&env.store, KB, Some(&who.principal), op, Transport::Hub).await;
        assert!(matches!(got, Ok(AccessDecision::Deny(_))), "{op:?}");
    }
}

/// The blocklist is the urgent removal: it stops an auditor as it stops a
/// member, on this KB only.
#[tokio::test]
async fn a_blocklisted_auditor_is_refused() {
    let env = audited_env(&[GROUP]).await;
    let who = auditor();
    events(&env, &who).await.unwrap();
    env.store
        .add_kb_block("another-kb", &who.principal)
        .await
        .unwrap();
    events(&env, &who).await.unwrap();
    env.store.add_kb_block(KB, &who.principal).await.unwrap();
    let (got, marked) = crate::audit::observed(events(&env, &who)).await;
    assert_eq!(err_kind(got), "not_member");
    assert!(marked, "a refused auditor is recorded as one");
    env.store.remove_kb_block(KB, &who.principal).await.unwrap();
    events(&env, &who).await.unwrap();
}

#[tokio::test]
async fn an_e2e_kb_refuses_the_auditor() {
    let env = audited_env(&[GROUP]).await;
    let kb = "kb-sealed";
    let mut coll = KbCollectionDoc::new_owned(kb, &env.owner, "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    let _ = coll.set_encryption(Encryption::E2e);
    env.store
        .share_doc(
            &format!("kbc:{kb}"),
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    for who in [auditor(), person(&env.owner)] {
        let p = json!({"kb_id": kb});
        let got = crate::review::dispatch("kb/review.events", &p, &env.store, &who, limits()).await;
        assert_eq!(err_kind(got), "e2e_unsupported");
    }
}

/// An empty name in the list (which startup refuses) matches no token group.
#[tokio::test]
async fn a_blank_audit_group_matches_no_token_group() {
    refused_as_before(&[""], |p| signed_in(p, &[""], &["mfa"])).await;
}

/// The KB's own state still applies: the auditor gets what the owner gets for
/// a KB that does not exist, has review off, or was withdrawn.
#[tokio::test]
async fn the_kbs_state_refuses_the_auditor_as_it_refuses_the_owner() {
    let env = audited_env(&[GROUP]).await;
    let who = auditor();
    let p = json!({"kb_id": "no-such-kb"});
    let got = crate::review::dispatch("kb/review.events", &p, &env.store, &who, limits()).await;
    assert_eq!(err_kind(got), "not_member");

    let off = json!({"kb_id": KB, "review_enabled": false});
    call(&env, &env.owner, "kb/review.set_policy", off)
        .await
        .unwrap();
    assert_eq!(err_kind(events(&env, &who).await), "review_not_enabled");

    env.store
        .set_kb_withdrawn(KB, true, "op", "audit test")
        .await
        .unwrap();
    assert_eq!(
        err_kind(events(&env, &person(&env.owner)).await),
        "not_member"
    );
    assert_eq!(err_kind(events(&env, &who).await), "not_member");
}

/// Only a call the role admitted is marked for the activity record.
#[tokio::test]
async fn only_a_read_under_the_role_is_marked_as_one() {
    let env = audited_env(&[GROUP]).await;
    let (got, marked) = crate::audit::observed(events(&env, &auditor())).await;
    assert!(got.is_ok() && marked);
    let owner = signed_in(&env.owner, &[GROUP], &["mfa"]);
    let (got, marked) = crate::audit::observed(events(&env, &owner)).await;
    assert!(got.is_ok() && !marked, "an owner reads as the owner");
    let stranger = person(&env.stranger);
    let (got, marked) = crate::audit::observed(events(&env, &stranger)).await;
    assert!(got.is_err() && !marked);
}
