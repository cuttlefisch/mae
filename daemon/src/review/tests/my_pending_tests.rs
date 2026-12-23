//! ADR-117 D1: `kb/review.my_pending` through the dispatcher, on a real store
//! with real fingerprints. The oracle is the acts themselves: every entry the
//! lists offer is performed on a fresh copy of the same estate, and an entry
//! in `to_act` must succeed while one in `blocked` must be refused with its
//! reason's kind (and succeed once its acknowledgement is given). Each test
//! names the guard it kills.

use mae_sync::kb::Role;
use serde_json::{json, Value};

use super::act_tests::{as_, policy, requested, signed_in, NOW};
use super::attach_tests::{attach_rendered, pdf, put, rev_source, with_blobs};
use super::strength_act_tests::{configure, signed, strong};
use super::*;
use crate::oauth_self_issue::PrincipalKind;

pub(super) const GRP_REV: &str = "grp-rev-7f3a";
pub(super) const GRP_APP: &str = "grp-app-91c2";

/// The estate's people, each a real fingerprint with the groups its sign-in
/// carries. `rev` is the KB's viewer: a reader made a performer by its group.
pub(super) struct People {
    pub rev: ValidatedPrincipal,
    pub app: ValidatedPrincipal,
    pub both: ValidatedPrincipal,
    pub reader: ValidatedPrincipal,
    pub editor: ValidatedPrincipal,
    pub owner: ValidatedPrincipal,
    /// The attachment store's directory, kept for the estate's life.
    pub blobs: Option<tempfile::TempDir>,
}

pub(super) fn person_in(p: &str, groups: &[&str]) -> ValidatedPrincipal {
    signed_in(p, groups, PrincipalKind::Person)
}

/// `who` joins `kb` as `role`, as the owner's collection update would.
pub(super) async fn join(env: &Env, kb: &str, who: &str, role: Role) {
    let name = format!("kbc:{kb}");
    let state = env.store.encode_state(&name).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let update = coll.upsert_member(who, "member", role);
    let by = crate::doc_editors::Attribution::Principal("seed");
    env.store
        .apply_update(&name, &update, None, by)
        .await
        .unwrap();
}

/// Every one of `fps` bound as a person, so the owner may name it on a list
/// (ADR-117 D8).
fn bind_persons(env: &Env, fps: &[&String]) {
    use crate::identity_binding::{Actor, BindingStore, BoundBy, Selector};
    let table = BindingStore::open_memory().unwrap();
    let cli = Actor::Cli {
        os_user: "test".into(),
        command: "bind".into(),
    };
    for (i, f) in fps.iter().enumerate() {
        let sub = format!("sub-person-{i}");
        table
            .bind("https://idp.example", &sub, f, BoundBy::Admin, &cli, 1)
            .unwrap();
        let who = Selector::Fingerprint((*f).clone());
        table
            .set_kind(&who, PrincipalKind::Person, &cli, 2)
            .unwrap();
    }
    env.store.set_bindings(std::sync::Arc::new(table));
}

pub(super) async fn people(env: &Env) -> People {
    let (app, both, reader) = (fp("app"), fp("both"), fp("reader"));
    for p in [&app, &both, &reader] {
        join(env, KB, p, Role::Viewer).await;
    }
    bind_persons(env, &[&app, &both, &reader, &env.editor, &env.viewer]);
    People {
        rev: person_in(&env.viewer, &[GRP_REV]),
        app: person_in(&app, &[GRP_APP]),
        both: person_in(&both, &[GRP_REV, GRP_APP]),
        reader: person_in(&reader, &[]),
        editor: person_in(&env.editor, &[]),
        owner: person_in(&env.owner, &[]),
        blobs: None,
    }
}

/// Review on with a review before approval, the groups labelled.
pub(super) async fn two_step(env: &Env, extra: Value) {
    let mut p = json!({
        "required_acts": ["reviewed", "approved"],
        "reviewers": [{"group": GRP_REV}],
        "approvers": [{"group": GRP_APP}],
        "group_labels": {GRP_REV: "Reviewers", GRP_APP: "Approvers"},
    });
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    policy(env, p).await;
}

pub(super) async fn review(env: &Env, who: &ValidatedPrincipal, revision: &str) {
    let p = json!({"kb_id": KB, "revision_id": revision, "act": "reviewed"});
    as_(env, who, "kb/review.act", p).await.unwrap();
}

/// Three one-node requests by the editor: n1 untouched, n2 reviewed by
/// `rev`, n3 reviewed by `both`.
pub(super) async fn estate() -> (Env, People) {
    let env = env().await;
    let p = people(&env).await;
    two_step(&env, json!({})).await;
    let mut revs = Vec::new();
    for n in NODES {
        revs.push(requested(&env, &[n]).await.1.remove(0));
    }
    review(&env, &p.rev, &revs[1]).await;
    review(&env, &p.both, &revs[2]).await;
    (env, p)
}

pub(super) async fn mine(env: &Env, who: &ValidatedPrincipal, params: Value) -> Value {
    as_(env, who, "kb/review.my_pending", params).await.unwrap()
}

/// `(doc of the node, capacity, reason or "")` for each entry of `list`.
fn summary(v: &Value, list: &str) -> Vec<(String, String, String)> {
    v[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let node = e["node_id"].as_str().unwrap_or("set").to_string();
            let cap = e["capacity"].as_str().unwrap_or("").to_string();
            let why = e["reason"].as_str().unwrap_or("").to_string();
            (node, cap, why)
        })
        .collect()
}

fn s(n: &str, c: &str, r: &str) -> (String, String, String) {
    (n.into(), c.into(), r.into())
}

/// Perform the act an entry names, with `extra` parameters.
async fn perform(
    env: &Env,
    who: &ValidatedPrincipal,
    e: &Value,
    extra: Value,
) -> Result<Value, McpError> {
    let method = e["method"].as_str().unwrap();
    let mut p = json!({"kb_id": e["kb_id"]});
    match method {
        "kb/review.act" => {
            p["revision_id"] = e["revision_id"].clone();
            p["act"] = json!("reviewed");
        }
        "kb/review.approve" => {
            // As a client does: name the revision's current rendered PDF, if any.
            let id = e["revision_id"].as_str().unwrap().to_string();
            let cur = env
                .store
                .review_read(move |c| crate::review::attach_store::current(c, &id, "rendered_pdf"))
                .await
                .unwrap();
            p["revision_id"] = e["revision_id"].clone();
            if let Some(a) = cur {
                p["rendered_pdf_sha256"] = json!(a.sha256);
            }
        }
        "kb/review.enter_into_force" => {
            p["request_id"] = e["request_id"].clone();
            p["effective_at"] = json!(NOW);
        }
        "kb/review.attach_signed_pdf" => {
            p["revision_id"] = e["revision_id"].clone();
            p["blob_sha256"] = json!(put(env, &pdf(e["revision_id"].as_str().unwrap())).await);
        }
        m => panic!("an entry names {m}"),
    }
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    as_(env, who, method, p).await
}

/// The kinds an act refuses with, for each reason a blocked entry gives.
fn refused_as(reason: &str) -> &'static [&'static str] {
    match reason {
        "already_acted" | "awaiting_prior_act" => &["invalid_transition"],
        "author_of_revision" => &["author_cannot_approve"],
        "authors_unknown" => &["authors_unknown"],
        "reauthentication_required" => &["reauthentication_required", "mfa_required"],
        "signed_pdf_required" => &["signed_pdf_required"],
        // With no rendered PDF there is none to name: the parameter is refused.
        "rendered_pdf_required" => &["rendered_pdf_required", "invalid_params"],
        "agent_forbidden" => &["agent_forbidden"],
        r => panic!("an unknown reason {r}"),
    }
}

/// Each entry of `who`'s lists, performed on a fresh `build()`: a `to_act`
/// entry succeeds; a blocked one is refused as its reason says, and with its
/// acknowledgement it then succeeds. Returns how many entries were checked.
pub(super) async fn agrees<F, Fut>(build: F, who: fn(&Env, &People) -> ValidatedPrincipal) -> usize
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = (Env, People)>,
{
    let (env, p) = build().await;
    let first = mine(&env, &who(&env, &p), json!({})).await;
    let count = |l: &str| first[l].as_array().unwrap().len();
    for (list, n) in [("to_act", count("to_act")), ("blocked", count("blocked"))] {
        for i in 0..n {
            let (env, p) = build().await;
            let w = who(&env, &p);
            let e = mine(&env, &w, json!({})).await[list][i].clone();
            let r = perform(&env, &w, &e, json!({})).await;
            if list == "to_act" {
                r.unwrap_or_else(|x| panic!("offered but refused {}: {e}", kind(&x)));
                continue;
            }
            let reason = e["reason"].as_str().unwrap();
            let got = err_kind(r);
            assert!(
                refused_as(reason).contains(&got.as_str()),
                "{reason} refused as {got}: {e}"
            );
            if let Some(ack) = e["acknowledge"].as_str() {
                let with = json!({ack: true, "override_reason": "Reviewed with the board."});
                perform(&env, &w, &e, with).await.unwrap();
            }
        }
    }
    count("to_act") + count("blocked")
}

/// Who acts on what, by the acts' own rules: a review nobody did is the
/// reviewers'; an approval waits for a review by someone else; one person
/// performs one act (`both` reviewed n3, so may not approve it). The editor
/// only waits. Kills: dropping a list (no entries), the outstanding test (a
/// done review offered again), `awaiting` counting the caller's own act, C3.
#[tokio::test]
async fn each_caller_sees_its_own_acts_by_the_acts_rules() {
    let (env, p) = estate().await;
    let both = mine(&env, &p.both, json!({})).await;
    assert_eq!(
        summary(&both, "to_act"),
        vec![s("n1", "review", ""), s("n2", "approve", "")]
    );
    assert_eq!(
        summary(&both, "blocked"),
        vec![
            s("n1", "approve", "awaiting_prior_act"),
            s("n3", "approve", "already_acted")
        ]
    );
    assert_eq!(both["blocked"][0]["awaiting"], json!(["reviewed"]));
    assert_eq!(both["kind"], "person");
    let rev = mine(&env, &p.rev, json!({})).await;
    assert_eq!(summary(&rev, "to_act"), vec![s("n1", "review", "")]);
    assert_eq!(summary(&rev, "blocked"), vec![]);
    let app = mine(&env, &p.app, json!({})).await;
    assert_eq!(
        summary(&app, "to_act"),
        vec![s("n2", "approve", ""), s("n3", "approve", "")]
    );
    assert_eq!(
        summary(&app, "blocked"),
        vec![s("n1", "approve", "awaiting_prior_act")]
    );
    assert_eq!(
        app["to_act"][0]["because"],
        json!({"via": "group", "group": GRP_APP, "label": "Approvers"})
    );
    let ed = mine(&env, &p.editor, json!({})).await;
    assert_eq!(
        summary(&ed, "to_act").len() + summary(&ed, "blocked").len(),
        0
    );
    let waits: Vec<_> = ed["waiting_on_others"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["as"].clone())
        .collect();
    assert_eq!(waits, vec![json!("requester"); 3]);
    assert_eq!(
        both["totals"],
        json!({"to_act": 2, "blocked": 2, "waiting_on_others": 0,
               "blocked_by_reason": {"awaiting_prior_act": 1, "already_acted": 1}})
    );
}

/// The lists agree with the acts for a reviewer, an approver, one who is
/// both, and an agent on the approvers' list. Kills any rule the lists hold
/// that the acts do not (and the reverse, wherever an entry exists).
#[tokio::test]
async fn every_entry_is_what_its_act_does() {
    let n = agrees(estate, |_, p| p.both.clone()).await
        + agrees(estate, |_, p| p.rev.clone()).await
        + agrees(estate, |_, p| p.app.clone()).await;
    assert_eq!(n, 4 + 1 + 3);
    let agent = |_: &Env, p: &People| signed_in(&p.app.principal, &[GRP_APP], PrincipalKind::Agent);
    assert_eq!(agrees(estate, agent).await, 3);
    let (env, p) = estate().await;
    let a = mine(&env, &agent(&env, &p), json!({})).await;
    assert_eq!(a["kind"], "agent");
    assert_eq!(a["to_act"], json!([]));
    assert!(summary(&a, "blocked")
        .iter()
        .all(|(_, _, r)| r == "agent_forbidden"));
}

/// The editor named on the approver list is an author of what it requested:
/// blocked, with the parameter that overrides it, which then works. Kills:
/// the author check dropped, or `because` naming a group for a named member.
#[tokio::test]
async fn an_author_is_blocked_with_its_acknowledgement() {
    async fn build() -> (Env, People) {
        let env = env().await;
        let p = people(&env).await;
        let named = json!({"required_acts": ["approved"],
            "approvers": [{"group": GRP_APP}, {"member": env.editor}]});
        two_step(&env, named).await;
        requested(&env, &["n1"]).await;
        (env, p)
    }
    let (env, p) = build().await;
    let ed = mine(&env, &p.editor, json!({})).await;
    assert_eq!(
        summary(&ed, "blocked"),
        vec![s("n1", "approve", "author_of_revision")]
    );
    assert_eq!(ed["blocked"][0]["acknowledge"], "acknowledge_self_approval");
    assert_eq!(ed["blocked"][0]["because"], json!({"via": "named"}));
    assert_eq!(agrees(build, |_, p| p.editor.clone()).await, 1);
}

/// With the KB forbidding self-approval (ADR-124 D5) the author's entry gives
/// the same reason and offers no acknowledgement, since none would pass, and
/// the act it names is still refused. Kills a list that offers the override
/// whatever the policy says.
#[tokio::test]
async fn with_self_approval_forbidden_an_author_is_offered_no_acknowledgement() {
    async fn build() -> (Env, People) {
        let env = env().await;
        let p = people(&env).await;
        let named = json!({"required_acts": ["approved"],
            "approvers": [{"group": GRP_APP}, {"member": env.editor}]});
        two_step(&env, named).await;
        let on = json!({"kb_id": KB, "forbid_self_approval": true});
        call(&env, &env.owner, "kb/review.set_policy", on)
            .await
            .unwrap();
        requested(&env, &["n1"]).await;
        (env, p)
    }
    let (env, p) = build().await;
    let ed = mine(&env, &p.editor, json!({})).await;
    assert_eq!(
        summary(&ed, "blocked"),
        vec![s("n1", "approve", "author_of_revision")]
    );
    assert_eq!(ed["blocked"][0]["acknowledge"], Value::Null, "{ed}");
    assert_eq!(agrees(build, |_, p| p.editor.clone()).await, 1);
}

/// C3 in `approve`: two reviewers review, and one of them may not then
/// approve, whatever the other did. Kills the check added to
/// `record_approval` (before it, `awaiting` saw the other's review and let
/// the approval through).
#[tokio::test]
async fn a_reviewer_never_also_approves() {
    let (env, p) = estate().await;
    let n1 = mine(&env, &p.rev, json!({})).await["to_act"][0]["revision_id"].clone();
    review(&env, &p.rev, n1.as_str().unwrap()).await;
    review(&env, &p.both, n1.as_str().unwrap()).await;
    let ask = json!({"kb_id": KB, "revision_id": n1});
    assert_eq!(
        err_kind(as_(&env, &p.both, "kb/review.approve", ask.clone()).await),
        "invalid_transition"
    );
    let both = mine(&env, &p.both, json!({})).await;
    assert!(summary(&both, "blocked").contains(&s("n1", "approve", "already_acted")));
    as_(&env, &p.app, "kb/review.approve", ask).await.unwrap();
}

/// Signed PDFs and a second factor: a two-member set approved under
/// `signed_pdf`, waiting for its PDFs. A strong sign-in attaches; entry into
/// force is blocked until both are in; a stale sign-in is blocked from all
/// three. Kills: the signed-PDF filter, `no_pdf`, `stale`, and the turn of
/// entry into force.
#[tokio::test]
async fn the_publish_turn_follows_the_pdfs_and_the_second_factor() {
    async fn build() -> (Env, People) {
        let env = env().await;
        let mut p = people(&env).await;
        p.blobs = Some(with_blobs(&env));
        let pdf_record = json!({"required_acts": ["approved"], "approval_record": "signed_pdf",
            "reason": "The board signs on paper."});
        two_step(&env, pdf_record).await;
        configure(&env);
        let on = json!({"kb_id": KB, "approval_requires_mfa": true});
        as_(
            &env,
            &strong(&env, &env.owner, &[]),
            "kb/review.set_policy",
            on,
        )
        .await
        .unwrap();
        let (_, ids) = requested(&env, &["n1", "n2"]).await;
        for id in ids {
            let a = json!({"kb_id": KB, "revision_id": id});
            as_(
                &env,
                &strong(&env, &p.app.principal, &[GRP_APP]),
                "kb/review.approve",
                a,
            )
            .await
            .unwrap();
        }
        (env, p)
    }
    let fresh = |env: &Env, p: &People| strong(env, &p.app.principal, &[GRP_APP]);
    let stale = |env: &Env, p: &People| signed(env, &p.app.principal, &[GRP_APP], &["mfa"], 10_000);
    let (env, p) = build().await;
    let v = mine(&env, &fresh(&env, &p), json!({})).await;
    assert_eq!(
        summary(&v, "to_act"),
        vec![s("n1", "publish", ""), s("n2", "publish", "")]
    );
    assert_eq!(
        summary(&v, "blocked"),
        vec![s("set", "publish", "signed_pdf_required")]
    );
    assert_eq!(v["blocked"][0]["revisions"].as_array().unwrap().len(), 2);
    let old = mine(&env, &stale(&env, &p), json!({})).await;
    assert_eq!(
        old["totals"]["blocked_by_reason"],
        json!({"reauthentication_required": 3})
    );
    assert_eq!(agrees(build, fresh).await, 3);
    assert_eq!(agrees(build, stale).await, 3);
    for e in v["to_act"].as_array().unwrap() {
        perform(&env, &fresh(&env, &p), e, json!({})).await.unwrap();
    }
    let v = mine(&env, &fresh(&env, &p), json!({})).await;
    assert_eq!(summary(&v, "to_act"), vec![s("set", "publish", "")]);
    assert!(v["to_act"][0]["turn_since"].is_string());
    perform(&env, &fresh(&env, &p), &v["to_act"][0], json!({}))
        .await
        .unwrap();
    assert_eq!(
        mine(&env, &fresh(&env, &p), json!({})).await["totals"]["to_act"],
        0
    );
}

/// Approving the member that completes a set entering into force on approval
/// is an act on the whole set, so `approve` checks the author over every
/// member: `both` edited n1 only, and is blocked from approving n2 once n1 is
/// approved. Kills `completes_on_approval` (the list would offer the act).
#[tokio::test]
async fn completing_a_set_checks_the_author_of_every_member() {
    async fn build() -> (Env, People) {
        let env = env().await;
        let p = people(&env).await;
        two_step(
            &env,
            json!({"required_acts": ["approved"], "in_force_on_approval": true}),
        )
        .await;
        edit_with(&env.store, KB, "n1", &p.both.principal, |d| {
            d.set_title("By both")
        })
        .await;
        let mut nodes = Vec::new();
        for n in ["n1", "n2"] {
            nodes.push(json!({"node_id": n, "version": version(&env, n).await}));
        }
        let ask = json!({"kb_id": KB, "nodes": nodes, "reason": "Together."});
        let r = call(&env, &env.editor, "kb/review.request", ask)
            .await
            .unwrap();
        let n1 = r["revisions"][0]["revision_id"].clone();
        let a = json!({"kb_id": KB, "revision_id": n1});
        as_(&env, &p.app, "kb/review.approve", a).await.unwrap();
        (env, p)
    }
    let (env, p) = build().await;
    let v = mine(&env, &p.both, json!({})).await;
    assert_eq!(
        summary(&v, "blocked"),
        vec![s("n2", "approve", "author_of_revision")]
    );
    assert_eq!(agrees(build, |_, p| p.both.clone()).await, 1);
}

/// A KB that requires the approval to bind a rendered PDF: the revision with
/// one is offered, the one without is blocked until it has one. Kills
/// `no_rendered` (the review's finding: `to_act` offered an approval
/// `approval_binds` refuses).
#[tokio::test]
async fn an_approval_waits_for_its_rendered_pdf_where_the_kb_requires_one() {
    async fn build() -> (Env, People) {
        let env = env().await;
        let mut p = people(&env).await;
        p.blobs = Some(with_blobs(&env));
        let on = json!({"required_acts": ["approved"], "approval_requires_rendered_pdf": true});
        two_step(&env, on).await;
        let n1 = requested(&env, &["n1"]).await.1.remove(0);
        requested(&env, &["n2"]).await;
        let blob = put(&env, &pdf("rendered n1")).await;
        let src = rev_source(&env, &n1).await;
        let editor = env.editor.clone();
        attach_rendered(&env, &editor, &n1, &blob, &src)
            .await
            .unwrap();
        (env, p)
    }
    let (env, p) = build().await;
    let v = mine(&env, &p.app, json!({})).await;
    assert_eq!(summary(&v, "to_act"), vec![s("n1", "approve", "")]);
    assert_eq!(
        summary(&v, "blocked"),
        vec![s("n2", "approve", "rendered_pdf_required")]
    );
    assert_eq!(agrees(build, |_, p| p.app.clone()).await, 2);
}
