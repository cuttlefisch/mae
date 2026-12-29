//! ADR-113 Amendment 6: the draft-read grant, as Amendment 9 decides it per
//! node. One viewer on one review-enabled KB, holding a published node with a
//! newer draft (`n1`) and a node never approved (`n2`, with an attachment of
//! its own), is a reader, then a draft reader once the owner names it on
//! `draft_readers`, then a reader again once it is taken off. Only the list
//! changes between the phases, so each surface's answer about `n2` moves with
//! the list and nothing else, and `n1` stays published throughout. Writes
//! stay refused. A named entry is a bound person; a group entry is read from
//! the caller's sign-in at each read (owner, 2026-12-07), so it follows the
//! directory. `draft_reader_node_tests` holds the per-node attacker cases.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use super::act_tests::{policy, signed_in};
use super::published_view_tests::{approved, into_force};
use super::*;
use crate::collab_handler::tests::{dispatch_as, dispatch_signed_in, test_broadcaster};
use crate::identity_binding::{Actor, BindingStore, BoundBy, Selector};

/// What only the working copy says.
const DRAFT: &str = "Draft text only a draft reader sees";

/// The KB, with the viewer bound as a person (who alone may be named).
pub(super) async fn estate() -> Env {
    let env = env().await;
    bind_viewer(&env).await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    retitle(&env, "n1", DRAFT).await;
    retitle(&env, "n2", DRAFT).await;
    let pic = mae_sync::kb::AttachmentRef::new(draft_blob(), 10, "image/png").unwrap();
    let editor = env.editor.clone();
    edit_with(&env.store, KB, "n2", &editor, |d| {
        d.set_attachment("fig.png", &pic).unwrap()
    })
    .await;
    env
}

/// The blob only `n2`, never approved, references.
fn draft_blob() -> String {
    hex::encode([9u8; 32])
}

/// The viewer bound as a person, who alone may be named on a list.
pub(super) async fn bind_viewer(env: &Env) {
    let table = BindingStore::open_memory().unwrap();
    let cli = Actor::Cli {
        os_user: "test".into(),
        command: "bind".into(),
    };
    table
        .bind(
            "https://idp.example",
            "sub-viewer",
            &env.viewer,
            BoundBy::Admin,
            &cli,
            1,
        )
        .unwrap();
    table
        .set_kind(
            &Selector::Fingerprint(env.viewer.clone()),
            PrincipalKind::Person,
            &cli,
            2,
        )
        .unwrap();
    env.store.set_bindings(Arc::new(table));
}

async fn draft_readers(env: &Env, list: Value) -> Result<Value, McpError> {
    call(
        env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB, "draft_readers": list}),
    )
    .await
}

async fn collab(env: &Env, who: &str, method: &str, params: Value) -> Value {
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let r = dispatch_as(
        &env.store,
        &test_broadcaster(),
        None,
        Some(who),
        msg,
        &mut HashSet::new(),
    )
    .await;
    serde_json::to_value(&r).unwrap()
}

/// What the viewer gets on each surface the rule decides.
struct Seen {
    get_n1: String,
    get_n2: Result<String, String>,
    status_has_draft_flag: bool,
    joins_published_only: bool,
    fetch_n2: Value,
    draft_blob: bool,
}

async fn seen(env: &Env) -> Seen {
    let v = &env.viewer;
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let get = |id: &'static str| call(env, v, "kb/query.get", n(id));
    let title = |r: Result<Value, McpError>| r.map(|x| x["title"].as_str().unwrap().to_string());
    let status = call(env, v, "kb/review.status", n("n2")).await;
    let join = collab(env, v, "kb/join", json!({"kb_id": KB})).await;
    let fetch = collab(env, v, "kb/node_fetch", n("n2")).await;
    Seen {
        get_n1: title(get("n1").await).unwrap(),
        get_n2: title(get("n2").await).map_err(|e| kind(&e)),
        status_has_draft_flag: status.is_ok_and(|s| s["draft"].is_boolean()),
        joins_published_only: join["result"]["published_view_only"] == true,
        fetch_n2: fetch,
        draft_blob: crate::review::published::reader_may_fetch_blob(
            &env.store,
            KB,
            crate::collab_handler::Caller::keyed(Some(v)),
            &draft_blob(),
        )
        .await,
    }
}

/// The grant, on and off again, on every surface the rule decides. Kills
/// ignoring the list in `published_view::reader` (query, fetch, blobs) or in
/// `Gated::draft_reader` (review status), and dropping it on write.
#[tokio::test]
async fn the_list_alone_turns_a_reader_into_a_draft_reader_and_back() {
    let env = estate().await;
    let reader = seen(&env).await;
    assert_eq!(reader.get_n1, "Approved n1");
    assert_eq!(reader.get_n2, Err("node_not_in_kb".into()));
    assert!(!reader.status_has_draft_flag);
    assert!(reader.joins_published_only);
    let fetched = &reader.fetch_n2;
    assert_eq!(
        fetched["error"]["data"]["kind"], "node_not_in_kb",
        "{fetched}"
    );
    assert!(!reader.draft_blob);

    let set = draft_readers(&env, json!([{"member": env.viewer}]))
        .await
        .unwrap();
    assert_eq!(
        set["policy"]["draft_readers"],
        json!([{"member": env.viewer}])
    );
    let ev = event_objects(&env).await;
    assert_eq!(
        ev.last().unwrap()["payload"]["draft_readers"],
        json!([{"member": env.viewer}]),
        "the grant is an event in the chain"
    );
    let granted = seen(&env).await;
    assert_eq!(
        granted.get_n1, "Approved n1",
        "a node in force: the published copy, never its working one"
    );
    assert_eq!(
        granted.get_n2,
        Ok(DRAFT.to_string()),
        "a node never approved"
    );
    assert!(granted.status_has_draft_flag);
    assert!(granted.joins_published_only, "no CRDT to a draft reader");
    let fetched = &granted.fetch_n2["result"];
    assert_eq!(fetched["title"], DRAFT, "{fetched}");
    assert!(fetched.get("state").is_none(), "{fetched}");
    assert!(granted.draft_blob);

    draft_readers(&env, json!([])).await.unwrap();
    let again = seen(&env).await;
    assert_eq!(
        again.get_n1, "Approved n1",
        "off the list: back to published"
    );
    assert_eq!(again.get_n2, Err("node_not_in_kb".into()));
    assert!(!again.status_has_draft_flag && again.joins_published_only && !again.draft_blob);
    assert_eq!(again.fetch_n2["error"]["data"]["kind"], "node_not_in_kb");
}

/// A client opens a document link published-first (Q6): asked for the
/// published view, a draft reader gets the in-force revision where there is
/// one, and for a node never approved the same `node_not_in_kb` a missing node
/// gets, so only the working view, asked next, tells the draft apart.
#[tokio::test]
async fn a_draft_reader_asks_published_first_and_falls_back_to_the_draft() {
    let env = estate().await;
    draft_readers(&env, json!([{"member": env.viewer}]))
        .await
        .unwrap();
    let get = |id: &str, view: &str| {
        call(
            &env,
            &env.viewer,
            "kb/query.get",
            json!({"kb_id": KB, "node_id": id, "view": view}),
        )
    };
    let n1 = get("n1", "published").await.unwrap();
    assert_eq!(n1["title"], "Approved n1", "in force wins over the draft");
    let never = get("n2", "published").await.unwrap_err();
    let missing = get("n-none", "published").await.unwrap_err();
    assert_eq!(kind(&never), "node_not_in_kb");
    assert_eq!(kind(&missing), kind(&never));
    assert_eq!(
        never.message.replace("n2", "<id>"),
        missing.message.replace("n-none", "<id>"),
        "a node never approved answers as a missing one"
    );
    assert_eq!(get("n2", "working").await.unwrap()["title"], DRAFT);
    assert_eq!(
        kind(&get("n-none", "working").await.unwrap_err()),
        "node_not_in_kb"
    );
}

/// The grant is to read: a draft reader's edit is still refused for its role.
/// Kills a grant that also lifted the role gate.
#[tokio::test]
async fn a_draft_reader_still_cannot_write() {
    let env = estate().await;
    draft_readers(&env, json!([{"member": env.viewer}]))
        .await
        .unwrap();
    let update = mae_sync::encoding::update_to_base64(&[0u8, 0]);
    let r = collab(
        &env,
        &env.viewer,
        "kb/node_update",
        json!({"kb_id": KB, "node_id": "n1", "update": update}),
    )
    .await;
    assert_eq!(r["error"]["data"]["kind"], "role_forbidden", "{r}");
    let e = call(
        &env,
        &env.editor,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await
    .unwrap();
    assert_eq!(e["title"], DRAFT, "nothing was written over the draft");
}

/// A named entry is a bound person (G2): a member bound as no person, and a
/// non-fingerprint (an agent's principal), are each refused, recording
/// nothing. Kills leaving the list out of the person check.
#[tokio::test]
async fn named_entries_are_bound_people() {
    let env = estate().await;
    let before = event_objects(&env).await.len();
    let unbound = fp("someone");
    let e = draft_readers(&env, json!([{"member": unbound}]))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "performer_not_person");
    assert_eq!(e.data.as_deref().unwrap()["member"], json!(unbound));
    let agent = draft_readers(&env, json!([{"member": "agent:helper"}])).await;
    assert_eq!(err_kind(agent), "invalid_params");
    assert_eq!(event_objects(&env).await.len(), before, "nothing recorded");
    assert!(!seen(&env).await.status_has_draft_flag, "still a reader");
}

/// Only the owner sets the list. Kills a grant anyone could give themselves.
#[tokio::test]
async fn only_the_owner_grants_draft_reading() {
    let env = estate().await;
    for who in [&env.editor, &env.viewer] {
        let r = call(
            &env,
            who,
            "kb/review.set_policy",
            json!({"kb_id": KB, "draft_readers": [{"member": env.viewer}]}),
        )
        .await;
        assert_eq!(err_kind(r), "role_forbidden");
    }
    assert_eq!(seen(&env).await.get_n1, "Approved n1");
}

// ------------------------------------------------------------ by group

const GROUP: &str = "kb-draft-readers";

/// `kb/query.get`'s title for `who`, through `kb_query` as the HTTPS listener
/// calls it: with the sign-in's groups.
pub(super) async fn title_as(
    env: &Env,
    who: &ValidatedPrincipal,
    kb: &str,
    id: &str,
) -> Result<String, String> {
    let caller = crate::collab_handler::Caller::signed_in(who);
    let params = json!({"kb_id": kb, "node_id": id});
    kb_query::dispatch("kb/query.get", &params, &env.store, caller, limits())
        .await
        .map(|v| v["title"].as_str().unwrap().to_string())
        .map_err(|e| kind(&e))
}

/// What `who` gets on the surfaces a signed-in request reaches: the query,
/// the review status and the blob route.
async fn seen_as(
    env: &Env,
    who: &ValidatedPrincipal,
) -> (String, Result<String, String>, bool, bool) {
    let n2 = json!({"kb_id": KB, "node_id": "n2"});
    let status = crate::review::dispatch("kb/review.status", &n2, &env.store, who, limits()).await;
    let blob = crate::review::published::reader_may_fetch_blob(
        &env.store,
        KB,
        crate::collab_handler::Caller::signed_in(who),
        &draft_blob(),
    )
    .await;
    (
        title_as(env, who, KB, "n1").await.unwrap(),
        title_as(env, who, KB, "n2").await,
        status.is_ok_and(|s| s["draft"].is_boolean()),
        blob,
    )
}

/// A group on the list grants draft reading to a caller whose sign-in holds
/// it, decided at each read: the same person, with the group in one token and
/// not in the next (the directory removed them), reads drafts then published.
/// A token with no IdP sign-in (a daemon-issued one) holds no groups and reads
/// published. Kills dropping the group arm of `reads_drafts`, and
/// `Caller::signed_in` dropping the groups.
#[tokio::test]
async fn a_group_grant_follows_the_sign_in() {
    let env = estate().await;
    let set = draft_readers(&env, json!([{"group": GROUP}]))
        .await
        .unwrap();
    assert_eq!(set["policy"]["draft_readers"], json!([{"group": GROUP}]));

    let holds = signed_in(&env.viewer, &["staff", GROUP], PrincipalKind::Person);
    let (n1, n2, flag, blob) = seen_as(&env, &holds).await;
    assert_eq!(n1, "Approved n1", "in force: published, grant or not");
    assert_eq!(n2, Ok(DRAFT.to_string()));
    assert!(flag && blob, "every surface moves with the group");

    let removed = signed_in(&env.viewer, &["staff"], PrincipalKind::Person);
    let (n1, n2, flag, blob) = seen_as(&env, &removed).await;
    assert_eq!(n1, "Approved n1");
    assert_eq!(
        n2,
        Err("node_not_in_kb".into()),
        "out of the group: no draft"
    );
    assert!(!flag && !blob);

    let no_sign_in = person(&env.viewer);
    assert_eq!(
        seen_as(&env, &no_sign_in).await.1,
        Err("node_not_in_kb".into())
    );
}

/// A group grants nothing beyond the KB whose list names it: the same caller,
/// holding the group, is a reader of a second review-enabled KB. Kills a grant
/// read from anywhere but this KB's own policy.
#[tokio::test]
async fn a_group_grants_nothing_in_another_kb() {
    let env = estate().await;
    draft_readers(&env, json!([{"group": GROUP}]))
        .await
        .unwrap();
    const OTHER: &str = "kb-other";
    add_kb(&env.store, OTHER, &env.owner, &env.editor, &env.viewer).await;
    call(
        &env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": OTHER, "review_enabled": true}),
    )
    .await
    .unwrap();
    let holds = signed_in(&env.viewer, &[GROUP], PrincipalKind::Person);
    assert_eq!(
        title_as(&env, &holds, KB, "n2").await,
        Ok(DRAFT.to_string())
    );
    assert_eq!(
        title_as(&env, &holds, OTHER, "n2").await,
        Err("node_not_in_kb".into()),
        "never approved there, and no grant there"
    );
}

// ------------------------------------------------------------ sync session

/// A request on a sync session whose sign-in holds `groups`.
async fn collab_in(env: &Env, groups: &[String], method: &str, params: Value) -> Value {
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let r = dispatch_signed_in(
        &env.store,
        &test_broadcaster(),
        &env.viewer,
        groups,
        msg,
        &mut HashSet::new(),
    )
    .await;
    serde_json::to_value(&r).unwrap()
}

/// A sync session decides a group grant against its own sign-in's groups, on
/// the node fetch and the queries it carries; its join is a reader's either
/// way (Amendment 9 D5). Kills a session path that drops the groups
/// (`kb/node_fetch`, `kb/query` over collab).
#[tokio::test]
async fn a_sync_session_reads_drafts_by_its_sign_in_groups() {
    let env = estate().await;
    draft_readers(&env, json!([{"group": GROUP}]))
        .await
        .unwrap();
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    for (groups, draft) in [
        (vec![GROUP.to_string()], true),
        (vec!["staff".to_string()], false),
    ] {
        let join = collab_in(&env, &groups, "kb/join", json!({"kb_id": KB})).await;
        let fetch = collab_in(&env, &groups, "kb/node_fetch", n("n2")).await;
        let get = collab_in(&env, &groups, "kb/query.get", n("n2")).await;
        assert_eq!(
            join["result"]["published_view_only"], true,
            "{groups:?}: {join}"
        );
        if draft {
            assert_eq!(fetch["result"]["title"], DRAFT, "{fetch}");
            assert_eq!(get["result"]["title"], DRAFT, "{get}");
        } else {
            assert_eq!(fetch["error"]["data"]["kind"], "node_not_in_kb", "{fetch}");
            assert_eq!(get["error"]["data"]["kind"], "node_not_in_kb", "{get}");
        }
    }
}

/// A sync session holds no KB document of a KB its caller reads drafts of
/// (Amendment 9 D5), whether its sign-in holds the group or not: the delivery
/// gate refuses each delivery `published_view_only`, and re-authorization
/// closes the collection and every node document. Kills a draft reader's
/// session given the working copies by CRDT.
#[tokio::test]
async fn a_draft_readers_session_holds_no_kb_document() {
    use crate::collab_handler::delivery_gate::DeliveryGate;
    use crate::collab_handler::governor::{self, SessionGovernor};
    use crate::collab_handler::Caller;
    let env = estate().await;
    draft_readers(&env, json!([{"group": GROUP}]))
        .await
        .unwrap();
    let (gov, handle) = governor::governor(0, u64::MAX, vec![GROUP.to_string()]);
    let mut gate = DeliveryGate::new(Some(&env.viewer), mae_sync::kb::Transport::Hub)
        .with_groups(Some(gov.groups_cell()));
    let open = || -> HashSet<String> {
        [
            format!("kbc:{KB}"),
            mae_sync::kb_node_doc_name(KB, "n1"),
            mae_sync::kb_node_doc_name(KB, "n2"),
        ]
        .into_iter()
        .collect()
    };
    let reauthorize = |docs: &mut HashSet<String>| {
        let (_, groups) = SessionGovernor::sign_in_groups(Some(&gov));
        let viewer = env.viewer.clone();
        let store = env.store.clone();
        let mut d = std::mem::take(docs);
        async move {
            let caller = Caller {
                principal: Some(&viewer),
                groups: &groups,
            };
            let who = (1, caller, mae_sync::kb::Transport::Hub);
            let bc = test_broadcaster();
            let lost = governor::reauthorize_open_docs(&store, &bc, who, &mut d).await;
            (lost, d)
        }
    };
    for groups in [vec![GROUP.to_string()], vec!["staff".to_string()]] {
        handle.set_groups(groups.clone());
        assert_eq!(
            gate.refusal(&env.store, KB).await,
            Some("published_view_only"),
            "{groups:?}"
        );
        let (lost, kept) = reauthorize(&mut open()).await;
        assert!(kept.is_empty(), "{groups:?}: {kept:?}");
        assert_eq!(lost.len(), 3);
        assert!(
            lost.iter()
                .all(|(_, kb, why)| kb == KB && *why == "published_view_only"),
            "{lost:?}"
        );
    }
}

/// A service account (an IdP account not flagged a person) in a listed group
/// reads drafts like anyone in it: tools that help build documents (previews,
/// link checks, enrichment) see the work in progress (owner, 2026-12-07,
/// option A: a dedicated directory group on the same list). It never acts:
/// even in the reviewer and approver groups, both acts refuse it, and the
/// policy read gives it `draft_reader` alone. Kills a person check on draft
/// reading, and the acts' person check dropped.
#[tokio::test]
async fn a_service_account_in_a_listed_group_reads_drafts_and_never_acts() {
    const SVC: &str = "mae-svc-draft-readers";
    let env = estate().await;
    draft_readers(&env, json!([{"group": SVC}])).await.unwrap();
    let (_, ids) = super::act_tests::requested(&env, &["n3"]).await;
    let svc = signed_in(
        &env.viewer,
        &[SVC, "reviewers", "approvers"],
        PrincipalKind::Agent,
    );

    let (n1, n2, flag, blob) = seen_as(&env, &svc).await;
    assert_eq!(n1, "Approved n1");
    assert_eq!(n2, Ok(DRAFT.to_string()));
    assert!(
        flag && blob,
        "the status's draft flag and a draft-only blob, as any draft reader"
    );

    let p = json!({"kb_id": KB, "revision_id": ids[0]});
    let mut act = p.clone();
    act["act"] = json!("reviewed");
    for (m, params) in [("kb/review.approve", p), ("kb/review.act", act)] {
        let r = crate::review::dispatch(m, &params, &env.store, &svc, limits()).await;
        assert_eq!(err_kind(r), "agent_forbidden", "{m}");
    }
    let pol = json!({"kb_id": KB});
    let you = crate::review::dispatch("kb/review.policy", &pol, &env.store, &svc, limits())
        .await
        .unwrap()["you"]
        .clone();
    assert_eq!(you["capacities"], json!(["draft_reader"]));
}

/// A performer named by a directory group reads the revisions it is asked to
/// act on, as one named by key does: a viewer whose sign-in carries the
/// approvers group (and is on no draft-read list) gets a revision in review
/// by id and in its node's revision list. The same person without the group
/// gets the published view: the revision answers as unknown, and the node,
/// never published, as missing. A draft reader by group takes the same two
/// routes, and loses them with the group. Without this, `kb/review.pending` sends an
/// approver to a revision `kb/query.get` denies. Kills a performer check that
/// matches named members only, at either read.
#[tokio::test]
async fn a_group_performer_reads_the_revision_it_is_asked_to_act_on() {
    let env = estate().await;
    let (_, ids) = super::act_tests::requested(&env, &["n3"]).await;
    let read = |who: ValidatedPrincipal, method: &'static str, params: Value| {
        let env = &env;
        async move {
            let caller = crate::collab_handler::Caller::signed_in(&who);
            kb_query::dispatch(method, &params, &env.store, caller, limits()).await
        }
    };
    let by_id = json!({"kb_id": KB, "revision": ids[0]});
    let list = json!({"kb_id": KB, "node_id": "n3"});
    for group in ["approvers", "reviewers"] {
        let approver = signed_in(&env.viewer, &["staff", group], PrincipalKind::Person);
        let got = read(approver.clone(), "kb/query.get", by_id.clone()).await;
        assert!(got.is_ok(), "{group}: {got:?}");
        let revs = read(approver, "kb/query.revisions", list.clone())
            .await
            .unwrap();
        assert_eq!(
            revs["revisions"][0]["revision_id"],
            json!(ids[0]),
            "{group}"
        );
    }
    let outside = signed_in(&env.viewer, &["staff"], PrincipalKind::Person);
    let got = read(outside.clone(), "kb/query.get", by_id.clone()).await;
    assert_eq!(err_kind(got), "unknown_revision");
    let got = read(outside.clone(), "kb/query.revisions", list.clone()).await;
    assert_eq!(err_kind(got), "node_not_in_kb");

    // A draft reader by group, on no performer list, takes the same two
    // routes; the same person without the group is a reader again.
    draft_readers(&env, json!([{"group": GROUP}]))
        .await
        .unwrap();
    let drafts = signed_in(&env.viewer, &["staff", GROUP], PrincipalKind::Person);
    let got = read(drafts.clone(), "kb/query.get", by_id.clone()).await;
    assert!(got.is_ok(), "draft reader: {got:?}");
    let revs = read(drafts, "kb/query.revisions", list.clone())
        .await
        .unwrap();
    assert_eq!(revs["revisions"][0]["revision_id"], json!(ids[0]));
    let got = read(outside.clone(), "kb/query.get", by_id).await;
    assert_eq!(err_kind(got), "unknown_revision");
    let got = read(outside, "kb/query.revisions", list).await;
    assert_eq!(err_kind(got), "node_not_in_kb");
}
