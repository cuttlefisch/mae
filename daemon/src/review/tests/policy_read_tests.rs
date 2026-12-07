//! `kb/review.policy`: the plain read of a KB's review policy. It records
//! nothing; who is on a list is the owner's to see (ADR-117 D1), so any other
//! member gets labels in the ids' place; and `you` agrees with what the acts
//! and the read surfaces do for the same sign-in.

use serde_json::{json, Value};

use super::act_tests::{requested, signed_in};
use super::draft_reader_tests::{estate, title_as};
use super::*;

/// Group ids distinctive enough to find in a response body.
const REVIEWERS: &str = "grp-quality-reviewers-7f3a";
const APPROVERS: &str = "grp-quality-approvers-91c2";

async fn read(env: &Env, who: &ValidatedPrincipal) -> Result<Value, McpError> {
    let p = json!({"kb_id": KB});
    crate::review::dispatch("kb/review.policy", &p, &env.store, who, limits()).await
}

/// The owner names two groups (one labelled) and a bound person.
async fn named(env: &Env) {
    call(
        env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB,
            "reviewers": [{"group": REVIEWERS}],
            "approvers": [{"group": APPROVERS}],
            "draft_readers": [{"member": env.viewer}],
            "group_labels": {REVIEWERS: "Quality reviewers"}}),
    )
    .await
    .unwrap();
}

/// The owner reads every id; the editor and the viewer read labels only, and
/// no key or group id appears anywhere in what they get. Kills showing the
/// ids to everyone, and dropping a label.
#[tokio::test]
async fn the_owner_sees_ids_and_every_other_member_sees_labels() {
    let env = estate().await;
    named(&env).await;

    let own = read(&env, &person(&env.owner)).await.unwrap();
    let p = &own["policy"];
    assert_eq!(
        p["reviewers"],
        json!([{"group": REVIEWERS, "label": "Quality reviewers"}])
    );
    assert_eq!(p["approvers"], json!([{"group": APPROVERS}]));
    assert_eq!(
        p["draft_readers"],
        json!([{"member": env.viewer, "label": "viewer"}])
    );
    assert_eq!(p["group_labels"], json!({REVIEWERS: "Quality reviewers"}));

    for who in [&env.editor, &env.viewer] {
        let r = read(&env, &person(who)).await.unwrap();
        let p = &r["policy"];
        assert_eq!(
            p["reviewers"],
            json!([{"group": null, "label": "Quality reviewers"}])
        );
        assert_eq!(p["approvers"], json!([{"group": null}]));
        assert_eq!(
            p["draft_readers"],
            json!([{"member": null, "label": "viewer"}])
        );
        assert!(p.get("group_labels").is_none());
        let body = r.to_string();
        let ids = [
            env.owner.as_str(),
            &env.editor,
            &env.viewer,
            REVIEWERS,
            APPROVERS,
        ];
        for secret in ids {
            assert!(!body.contains(secret), "{who} reads {secret}");
        }
    }
}

/// Reading is no act: the event chain is as long after any member's read as
/// before. Kills a read that goes through `set_policy`.
#[tokio::test]
async fn reading_the_policy_records_nothing() {
    let env = estate().await;
    named(&env).await;
    let before = verified_events(&env).await;
    for who in [&env.owner, &env.editor, &env.viewer] {
        read(&env, &person(who)).await.unwrap();
    }
    assert_eq!(verified_events(&env).await, before);
}

/// `owner_kind` says who owns the KB: a person here, this daemon for a KB its
/// own identity owns. Only the owner may set the policy, so on the daemon's
/// KB no member may. Kills a fixed `owner_kind`, and `may_set_policy` read
/// from anything but the role.
#[tokio::test]
async fn owner_kind_and_may_set_policy_follow_the_owner() {
    let env = env().await;
    let own = read(&env, &person(&env.owner)).await.unwrap();
    assert_eq!(own["owner_kind"], "person");
    assert_eq!(own["you"]["owner"], true);
    assert_eq!(own["you"]["may_set_policy"], true);
    let ed = read(&env, &person(&env.editor)).await.unwrap();
    assert_eq!(ed["you"]["may_set_policy"], false);

    const ORG: &str = "kb-org";
    let daemon = env.daemon.fingerprint();
    add_kb(&env.store, ORG, &daemon, &env.editor, &env.viewer).await;
    let p = json!({"kb_id": ORG});
    let r = crate::review::dispatch(
        "kb/review.policy",
        &p,
        &env.store,
        &person(&env.editor),
        limits(),
    )
    .await
    .unwrap();
    assert_eq!(r["owner_kind"], "daemon");
    assert_eq!(r["you"]["owner"], false);
    assert_eq!(r["you"]["may_set_policy"], false);
}

/// The groups a test caller may hold.
const GROUPS: [&str; 2] = ["grp-a", "grp-b"];

/// Every subset of `GROUPS`, as performer lists and as sign-in groups.
fn subsets() -> Vec<Vec<&'static str>> {
    (0..4u8)
        .map(|m| {
            (0..2)
                .filter(|i| m & (1 << i) != 0)
                .map(|i| GROUPS[i])
                .collect()
        })
        .collect()
}

fn as_list(gs: &[&str]) -> Value {
    json!(gs.iter().map(|g| json!({"group": g})).collect::<Vec<_>>())
}

/// `you.capacities` never disagrees with the gates: over every policy of the
/// two groups on the reviewer and approver lists (and the draft-read list)
/// and every caller (editor or viewer, person or agent, any groups), it holds
/// `approver` exactly when `approve` is not refused `not_approver`,
/// `reviewer` exactly when `act` is not refused `not_reviewer`, and, for
/// the viewer, `draft_reader` exactly when it reads a never-approved draft.
/// Kills each capacity decided by anything but its gate's own test.
#[tokio::test]
async fn you_agrees_with_what_the_acts_and_reads_do() {
    let env = estate().await;
    let (_, ids) = requested(&env, &["n3"]).await;
    let rev = &ids[0];
    let sets = subsets();
    for (i, lists) in sets.iter().enumerate() {
        let drafts = &sets[(i + 1) % sets.len()];
        call(
            &env,
            &env.owner,
            "kb/review.set_policy",
            json!({"kb_id": KB, "required_acts": ["reviewed", "approved"],
                "reviewers": as_list(lists), "approvers": as_list(&sets[(i + 2) % sets.len()]),
                "draft_readers": as_list(drafts)}),
        )
        .await
        .unwrap();
        for held in &sets {
            for kind_ in [PrincipalKind::Person, PrincipalKind::Agent] {
                for p in [&env.editor, &env.viewer] {
                    let who = signed_in(p, held, kind_);
                    agrees(&env, &who, rev, p == &env.viewer).await;
                }
            }
        }
    }
}

async fn agrees(env: &Env, who: &ValidatedPrincipal, rev: &str, viewer: bool) {
    let you = read(env, who).await.unwrap()["you"].clone();
    let has = |c: &str| you["capacities"].as_array().unwrap().contains(&json!(c));
    let refused = |r: Result<Value, McpError>, k: &str| matches!(&r, Err(e) if kind(e) == k);
    let p = json!({"kb_id": KB, "revision_id": rev});
    let approve = crate::review::dispatch("kb/review.approve", &p, &env.store, who, limits()).await;
    assert_eq!(
        has("approver"),
        !refused(approve, "not_approver") && who.kind == PrincipalKind::Person,
        "approver: {you}"
    );
    let mut a = p.clone();
    a["act"] = json!("reviewed");
    let act = crate::review::dispatch("kb/review.act", &a, &env.store, who, limits()).await;
    assert_eq!(
        has("reviewer"),
        !refused(act, "not_reviewer") && who.kind == PrincipalKind::Person,
        "reviewer: {you}"
    );
    if viewer {
        let reads = title_as(env, who, KB, "n2").await.is_ok();
        assert_eq!(has("draft_reader"), reads, "draft_reader: {you}");
    }
    assert!(!has("document_control"));
}

/// The answers keep `policy.json`'s shape: the owner's, an approver's who is
/// not the owner, and a stranger's refusal.
#[tokio::test]
async fn the_read_answers_in_its_fixtures_shape() {
    use super::fixture_shape_tests::{
        assert_refusal, assert_shape, data, example_result, fixture, refusal,
    };
    let env = estate().await;
    // The fixture's own ids: `group_labels`' keys are data the shape compares.
    let (reviewers, approvers) = ("quality-reviewers", "quality-approvers");
    call(
        &env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB,
            "reviewers": [{"group": reviewers}],
            "approvers": [{"group": approvers}],
            "draft_readers": [{"member": env.viewer}],
            "group_labels": {reviewers: "Quality reviewers", approvers: "Quality approvers"}}),
    )
    .await
    .unwrap();
    let f = fixture("policy");
    let own = read(&env, &person(&env.owner)).await.unwrap();
    assert_shape("policy (owner)", &example_result(&f, 0), &own);
    let approver = signed_in(&env.editor, &[approvers], PrincipalKind::Person);
    let theirs = read(&env, &approver).await.unwrap();
    assert_shape("policy (approver)", &example_result(&f, 1), &theirs);
    assert_eq!(theirs["you"]["capacities"], json!(["approver"]));
    let stranger = data(read(&env, &person(&env.stranger)).await);
    let expected = refusal(&f, "not a member, or no such KB");
    assert_refusal("policy", &expected, &stranger);
}

/// An entry with no label the daemon holds has no `label` at all, so the
/// client words it in its own language (mae-web, 2026-12-07): a group the
/// owner gave no label, and a named member whose stored label is its own
/// key. The key is still never shown. Kills a daemon-written fallback text.
#[tokio::test]
async fn an_entry_with_no_label_has_none() {
    let env = estate().await;
    named(&env).await;
    super::in_force_tests::relabel(&env, &env.viewer, &env.viewer, mae_sync::kb::Role::Viewer)
        .await;
    let r = read(&env, &person(&env.editor)).await.unwrap();
    assert_eq!(r["policy"]["approvers"], json!([{"group": null}]));
    assert_eq!(r["policy"]["draft_readers"], json!([{"member": null}]));
    assert!(!r.to_string().contains(env.viewer.as_str()));
    let own = read(&env, &person(&env.owner)).await.unwrap();
    assert_eq!(
        own["policy"]["draft_readers"],
        json!([{"member": env.viewer}])
    );
}

/// With review off no act or document-control method is served, so `you`
/// claims none, for the owner and for a listed approver alike; the owner may
/// still set the policy (how review is turned on). Kills capacities read
/// from the lists without the switch.
#[tokio::test]
async fn with_review_off_you_claims_no_capacity() {
    let env = env().await;
    call(
        &env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB, "review_enabled": false,
            "approvers": [{"group": APPROVERS}], "reviewers": [{"group": REVIEWERS}]}),
    )
    .await
    .unwrap();
    let own = read(&env, &person(&env.owner)).await.unwrap()["you"].clone();
    assert_eq!(own["capacities"], json!([]));
    assert_eq!(own["may_set_policy"], true);
    let listed = signed_in(&env.editor, &[APPROVERS, REVIEWERS], PrincipalKind::Person);
    assert_eq!(
        read(&env, &listed).await.unwrap()["you"]["capacities"],
        json!([])
    );
}

/// A group id or label shown to members carries no control or invisible
/// formatting character (a right-to-left override, a zero-width space) that
/// could make it read as another. Kills checking only the label, and only
/// control characters.
#[tokio::test]
async fn a_group_label_hides_nothing() {
    let env = env().await;
    for labels in [
        json!({REVIEWERS: "Quality\u{202E}sreweiver"}),
        json!({REVIEWERS: "Quality\u{200B}reviewers"}),
        json!({REVIEWERS: "Quality\nreviewers"}),
        json!({"grp\u{200B}x": "Quality reviewers"}),
        json!({"grp\u{7}x": "Quality reviewers"}),
    ] {
        let p = json!({"kb_id": KB, "group_labels": labels});
        let r = call(&env, &env.owner, "kb/review.set_policy", p).await;
        assert_eq!(err_kind(r), "invalid_params", "{labels}");
    }
    let fine = json!({"kb_id": KB, "group_labels": {REVIEWERS: "Revisores de calidad (ES)"}});
    call(&env, &env.owner, "kb/review.set_policy", fine)
        .await
        .unwrap();
}
