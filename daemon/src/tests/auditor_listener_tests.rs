//! ADR-117 D9 (a) over the real HTTPS listener: real identity-provider tokens,
//! the real binding table, and the activity record the auditor's read lands in.

use mae_daemon::identity_binding::{BoundBy, Selector};
use mae_daemon::oauth_self_issue::PrincipalKind;
use mae_daemon::sign_in::{SecondFactorRule, StepUpRule};
use mae_mcp::identity::Identity;
use serde_json::{json, Value};

use super::activity_listener_tests::{record_settings, Harness};
use super::identity_binding_listener_tests::op;

const ISS: &str = "https://idp.test";
const GROUP: &str = "mae-auditors";

fn bind_person(h: &Harness, sub: &str, fingerprint: &str) {
    h.bindings
        .bind(ISS, sub, fingerprint, BoundBy::Admin, &op(), 1)
        .unwrap();
    let who = Selector::Subject {
        issuer: ISS.into(),
        subject: sub.into(),
    };
    h.bindings
        .set_kind(&who, PrincipalKind::Person, &op(), 2)
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_record_tells_an_auditors_read_from_the_owners() {
    let h = Harness::new(Some(record_settings(|_| {}))).await;
    h.store
        .set_signer(std::sync::Arc::new(Identity::generate("signer")));
    h.store.set_step_up_rule(StepUpRule {
        rule: SecondFactorRule {
            amr: vec!["mfa".into()],
            acr: Vec::new(),
        },
        ..StepUpRule::default()
    });
    h.store.set_audit_groups(vec![GROUP.into()]);
    let auditor = Identity::generate("auditor").fingerprint();
    bind_person(&h, "auditor", &auditor);
    bind_person(&h, "owner", &h.owner.fingerprint());
    let on = json!({"review_enabled": true});
    mae_daemon::review::operator_set_policy(&h.store, "kb-a", &on, "test")
        .await
        .unwrap();

    let claims = json!({"groups": [GROUP], "amr": ["pwd", "mfa"]});
    let auditor_token = h.idp_token("auditor", claims.clone());
    let owner_token = h.idp_token("owner", claims);
    let params = json!({"kb_id": "kb-a"});
    for token in [&auditor_token, &owner_token] {
        let r = h.rpc(Some(token), "kb/review.events", params.clone()).await;
        assert_eq!(r.status, 200);
    }

    let reads: Vec<Value> = h
        .bodies()
        .into_iter()
        .filter(|e| e["route"] == "kb/review.events")
        .collect();
    assert_eq!(reads.len(), 2, "{reads:#?}");
    for e in &reads {
        assert_eq!(e["outcome"]["result"], "ok", "{e}");
        assert_eq!(e["kind"], "read");
        assert_eq!(e["kb_id"], "kb-a");
    }
    assert_eq!(reads[0]["detail"], json!({"role": "auditor"}));
    assert_eq!(reads[0]["principal"]["id"], json!(auditor));
    assert_eq!(reads[1]["detail"], Value::Null, "the owner's read");

    // A refused auditor is still recorded as one, also when the KB does not
    // exist. (One refusal: the record coalesces later ones of the same kind.)
    let p = json!({"kb_id": "no-such-kb"});
    h.rpc(Some(&auditor_token), "kb/review.events", p).await;
    let e = h
        .bodies()
        .into_iter()
        .rfind(|e| e["route"] == "kb/review.events")
        .unwrap();
    assert_eq!(e["kb_id"], "no-such-kb", "{e}");
    assert_eq!(e["outcome"]["result"], "refused", "{e}");
    assert_eq!(e["detail"], json!({"role": "auditor"}), "{e}");
}
