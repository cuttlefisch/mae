//! ADR-117 D1: what `kb/review.my_pending` must never say, and its paging.
//! The attacker is a member who is not the owner, a reader, a stranger, an
//! unbound subject, and a client forging cursors. Each test names the guard
//! it kills.

use mae_sync::kb::Role;
use serde_json::{json, Value};

use super::act_tests::as_;
use super::fixture_shape_tests::{assert_refusal, assert_shape, data, fixture, refusal};
use super::my_pending_tests::{estate, join, mine, person_in, two_step, People, GRP_APP, GRP_REV};
use super::*;
use crate::oauth_self_issue::Credential;

/// The bytes a caller who may see nothing gets.
fn nothing(kind: &str) -> String {
    crate::review::empty_pending(kind).to_string()
}

/// A stranger, a reader (below editor, on no list), and anyone at all while
/// the KB's review is off, get exactly the empty answer, though open
/// requests exist. Kills: the gate skipped, `need_enabled` false, and the
/// reader rule (a reader would see the editor's drafts' titles).
#[tokio::test]
async fn a_kb_the_caller_may_not_read_drafts_of_contributes_nothing() {
    let (env, p) = estate().await;
    let stranger = person_in(&env.stranger, &[GRP_REV, GRP_APP]);
    for who in [&stranger, &p.reader] {
        assert_eq!(
            mine(&env, who, json!({})).await.to_string(),
            nothing("person")
        );
    }
    let off = json!({"kb_id": KB, "review_enabled": false});
    as_(&env, &p.owner, "kb/review.set_policy", off)
        .await
        .unwrap();
    for who in [&p.rev, &p.app, &p.both, &p.editor] {
        assert_eq!(
            mine(&env, who, json!({})).await.to_string(),
            nothing("person")
        );
    }
    let on = json!({"kb_id": KB, "review_enabled": true});
    as_(&env, &p.owner, "kb/review.set_policy", on)
        .await
        .unwrap();
    assert_ne!(
        mine(&env, &p.both, json!({})).await.to_string(),
        nothing("person")
    );
    // The editor, demoted to a reader, wrote and filed all three: a reader
    // still learns nothing of drafts, its own included.
    assert_ne!(
        mine(&env, &p.editor, json!({})).await.to_string(),
        nothing("person")
    );
    join(&env, KB, &env.editor, Role::Viewer).await;
    assert_eq!(
        mine(&env, &p.editor, json!({})).await.to_string(),
        nothing("person")
    );
}

/// Who else is involved never leaks to a member who is not the owner: no
/// fingerprint of anyone, and no group id the caller's token does not carry
/// (`waiting_for` shows a label, `because` only the caller's own group). The
/// owner, as the control, sees both. Kills: `owner` read as anything but the
/// owner's role, and an id or fingerprint passed through in `due`.
#[tokio::test]
async fn ids_and_fingerprints_reach_only_the_owner() {
    let (env, p) = estate().await;
    let named = json!({"approvers": [{"group": OTHER}, {"group": GRP_APP},
        {"member": p.both.principal}]});
    two_step(&env, named).await;
    let everyone = [&p.rev, &p.app, &p.both, &p.reader, &p.editor, &p.owner];
    let ed = mine(&env, &p.editor, json!({})).await.to_string();
    assert!(
        ed.contains("Reviewers") && ed.contains("waiting_for"),
        "{ed}"
    );
    for x in everyone {
        assert!(
            !ed.contains(&x.principal),
            "the editor's answer names a fingerprint: {ed}"
        );
    }
    assert!(!ed.contains(GRP_REV) && !ed.contains(GRP_APP), "{ed}");
    let app = mine(&env, &p.app, json!({})).await.to_string();
    assert!(
        app.contains(GRP_APP) && !app.contains(GRP_REV) && !app.contains(OTHER),
        "{app}"
    );
    for x in everyone {
        assert!(
            !app.contains(&x.principal),
            "the approver's answer names a fingerprint: {app}"
        );
    }
    // The control: the owner, as requester, sees the ids and the fingerprint.
    edit_and_request_as_owner(&env).await;
    let own = mine(&env, &p.owner, json!({})).await.to_string();
    assert!(
        own.contains(GRP_REV) && own.contains(&p.both.principal),
        "{own}"
    );
}

/// A group listed before the caller's own, which the caller does not carry.
const OTHER: &str = "grp-other-55d0";

/// The owner files a request of its own, on a node with none open.
async fn edit_and_request_as_owner(env: &Env) {
    let kb = KB.to_string();
    super::edit_with(&env.store, &kb, "n1", &env.owner, |d| {
        d.set_title("Owner's n1")
    })
    .await;
    let open = super::call(env, &env.owner, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    let first = open["requests"][0]["request_id"].clone();
    let w = json!({"kb_id": KB, "request_id": first, "reason": "Superseded."});
    super::call(env, &env.editor, "kb/review.withdraw", w)
        .await
        .unwrap();
    super::request(env, &env.owner, &["n1"]).await.unwrap();
}

/// A second KB, sorting first, where `both` approves: paging crosses KBs.
async fn second_kb(env: &Env, p: &People) {
    add_kb(&env.store, "kb-a", &env.owner, &env.editor, &env.viewer).await;
    join(env, "kb-a", &p.both.principal, Role::Viewer).await;
    let on = json!({"kb_id": "kb-a", "review_enabled": true, "approvers": [{"group": GRP_APP}]});
    super::call(env, &env.owner, "kb/review.set_policy", on)
        .await
        .unwrap();
    let state = env
        .store
        .encode_state(&mae_sync::kb_node_doc_name("kb-a", "n1"))
        .await
        .unwrap();
    let version = KbNodeDoc::from_bytes(&state).unwrap().version();
    let ask = json!({"kb_id": "kb-a", "nodes": [{"node_id": "n1", "version": version}], "reason": "New."});
    super::call(env, &env.editor, "kb/review.request", ask)
        .await
        .unwrap();
    // A KB `both` is no member of, sorting between the two.
    add_kb(&env.store, "kb-m", &env.owner, &env.editor, &env.viewer).await;
}

/// Every page, at limits 1 and 2, concatenates to the one-page answer, each
/// page carries the same totals, and the walk ends with a null cursor. Kills:
/// the cursor's position test (a repeat or a skip), totals of the page only.
#[tokio::test]
async fn pages_walk_every_request_once_with_the_totals_of_all() {
    let (env, p) = estate().await;
    second_kb(&env, &p).await;
    let whole = mine(&env, &p.both, json!({})).await;
    assert_eq!(whole["to_act"][0]["kb_id"], "kb-a");
    for limit in [1, 2] {
        let (mut got, mut cursor, mut pages) = (
            json!({"to_act": [], "blocked": [], "waiting_on_others": []}),
            Value::Null,
            0,
        );
        loop {
            let v = mine(&env, &p.both, json!({"limit": limit, "cursor": cursor})).await;
            assert_eq!(v["totals"], whole["totals"]);
            for l in ["to_act", "blocked", "waiting_on_others"] {
                got[l]
                    .as_array_mut()
                    .unwrap()
                    .extend(v[l].as_array().unwrap().clone());
            }
            pages += 1;
            assert!(pages <= 4, "a cursor that does not advance pages forever");
            cursor = v["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert_eq!(
            pages,
            4_usize.div_ceil(limit),
            "four requests, {limit} a page"
        );
        for l in ["to_act", "blocked", "waiting_on_others"] {
            assert_eq!(got[l], whole[l], "{l} at limit {limit}");
        }
    }
}

fn cursor_at(kb: &str, ord: i64) -> String {
    format!("mp1.{}.{ord}", hex::encode(kb))
}

/// A cursor is a position, never a probe: one naming a KB the caller is not a
/// member of answers exactly as one naming a KB that does not exist, and a
/// malformed one is refused as the fixture says. Kills: the cursor parser's
/// checks, and any existence test on the cursor's KB.
#[tokio::test]
async fn a_cursor_is_a_position_and_a_forged_one_is_refused() {
    let (env, p) = estate().await;
    second_kb(&env, &p).await;
    let at = |kb: &str| json!({"cursor": cursor_at(kb, 1)});
    let real = mine(&env, &p.both, at("kb-m")).await;
    assert_eq!(
        real.to_string(),
        mine(&env, &p.both, at("kb-n")).await.to_string()
    );
    assert_eq!(real["to_act"][0]["kb_id"], KB);
    let f = fixture("my_pending");
    let expect = refusal(&f, "a cursor this method did not issue");
    let bad_hex = format!("mp1.{}x.1", hex::encode("kb-a"));
    for c in [
        "not-a-cursor",
        "mp1..1",
        "mp1.6b622d61.01",
        "mp1.6b622d61.0",
        "mp1.6b622d61.",
        &bad_hex,
        "mp1.6b622d61.-1",
    ] {
        let r = as_(&env, &p.both, "kb/review.my_pending", json!({"cursor": c})).await;
        assert_refusal(c, &expect, &data(r));
    }
    let r = as_(&env, &p.both, "kb/review.my_pending", json!({"cursor": 7})).await;
    assert_refusal("a number", &expect, &data(r));
    let r = as_(&env, &p.both, "kb/review.my_pending", json!({"limit": 0})).await;
    assert_refusal("limit", &refusal(&f, "a limit below 1"), &data(r));
}

/// Each entry against the fixture's entry of the same form (the fixture's
/// entries differ by form: a whole request, an awaited act).
fn assert_entries(f: &Value, list: &str, actual: &Value) {
    let forms: Vec<&Value> = f["examples"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|x| x["response"]["result"][list].as_array().unwrap())
        .collect();
    for (i, a) in actual[list].as_array().unwrap().iter().enumerate() {
        let keys = |v: &Value| {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let form = forms
            .iter()
            .find(|e| keys(e) == keys(a))
            .unwrap_or_else(|| panic!("{list}[{i}] has no form in the fixture: {a}"));
        assert_shape(&format!("{list}[{i}]"), form, a);
    }
}

/// The answer in the fixture's shape, every entry in one of its forms.
#[tokio::test]
async fn my_pending_answers_in_its_fixture_shape() {
    let f = fixture("my_pending");
    let (env, p) = estate().await;
    for who in [&p.both, &p.editor, &p.app] {
        let v = mine(&env, who, json!({})).await;
        let mut top = f["examples"][0]["response"]["result"].clone();
        top["totals"]["blocked_by_reason"] = Value::Null;
        for l in ["to_act", "blocked", "waiting_on_others"] {
            top[l] = json!([]);
            assert_entries(&f, l, &v);
        }
        assert_shape("my_pending", &top, &v);
    }
}

/// An unbound subject is a member of nothing, whatever a list holds: the
/// approver's own fingerprint with an unbound credential gets the empty
/// answer, while the same principal bound gets its entries. Kills the
/// credential guard in `my_pending`.
#[tokio::test]
async fn an_unbound_subject_gets_nothing() {
    let (env, p) = estate().await;
    let mut unbound = p.app.clone();
    unbound.credential = Credential::IdpUnbound;
    assert_eq!(
        mine(&env, &unbound, json!({})).await.to_string(),
        nothing("person")
    );
    assert_ne!(
        mine(&env, &p.app, json!({})).await.to_string(),
        nothing("person")
    );
}

/// A co-owner by role is not the collection's owner: in `waiting_for` it sees
/// labels, as `kb/review.policy` shows it labels, never ids or fingerprints.
/// Kills an owner test by role (the review's finding: the two surfaces
/// disagreed for a second Owner-role member).
#[tokio::test]
async fn a_co_owner_sees_what_the_policy_read_shows_it() {
    let (env, p) = estate().await;
    let co = person_in(&fp("co-owner"), &[]);
    join(&env, KB, &co.principal, Role::Owner).await;
    two_step(
        &env,
        json!({"approvers": [{"group": GRP_APP}, {"member": p.both.principal}]}),
    )
    .await;
    let first = mine(&env, &p.editor, json!({})).await["waiting_on_others"][0].clone();
    let w = json!({"kb_id": KB, "request_id": first["request_id"], "reason": "Redo."});
    super::call(&env, &env.editor, "kb/review.withdraw", w)
        .await
        .unwrap();
    super::edit_with(&env.store, KB, "n1", &co.principal, |d| {
        d.set_title("By the co-owner")
    })
    .await;
    super::request(&env, &env.editor, &["n1"]).await.unwrap();
    let v = mine(&env, &co, json!({})).await;
    assert_eq!(v["waiting_on_others"][0]["as"], "author", "{v}");
    let policy = as_(&env, &co, "kb/review.policy", json!({"kb_id": KB}))
        .await
        .unwrap();
    for shown in [v.to_string(), policy.to_string()] {
        assert!(
            !shown.contains(GRP_REV) && !shown.contains(GRP_APP),
            "{shown}"
        );
        assert!(!shown.contains(&p.both.principal), "{shown}");
    }
}
