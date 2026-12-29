//! #1148: a headline id inside a node resolves in the published view through
//! published revisions only. Each test runs a reader (the KB's viewer, who
//! has the published view only) against a member's working view of the same
//! KB, and names the guard it kills (`mutants/published-anchors.toml`).

use serde_json::{json, Value};

use super::act_tests::policy;
use super::published_view_tests::{approved, into_force};
use super::*;

/// A body whose headlines carry the ids `ids`.
fn with_headlines(ids: &[&str]) -> String {
    let mut s = String::from("Intro.\n");
    for id in ids {
        s.push_str(&format!(
            "* Part {id}\n:PROPERTIES:\n:ID: {id}\n:END:\nText.\n"
        ));
    }
    s
}

pub(super) async fn set_body(env: &Env, node: &str, ids: &[&str]) {
    let editor = env.editor.clone();
    let body = with_headlines(ids);
    edit_with(&env.store, KB, node, &editor, |d| d.set_body(&body)).await;
}

/// `kb/query.get` for `id` as `who`, in the view `who` has.
pub(super) async fn get_as(env: &Env, who: &str, id: &str) -> Result<Value, McpError> {
    call(
        env,
        who,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": id}),
    )
    .await
}

/// The nodes an `ambiguous_anchor` refusal names.
fn named(e: &McpError) -> Value {
    serde_json::to_value(e).unwrap()["data"]["nodes"].clone()
}

/// The published headline resolves for a reader, to the in-force revision,
/// with the id kept as `anchor`; a headline only a draft holds (a later
/// draft of the published node, or a node never published) is
/// `node_not_in_kb` for the reader and resolves for a member. Kills: no
/// anchor lookup in the published view (`no-lookup`).
#[tokio::test]
async fn a_reader_resolves_a_published_headline_and_never_a_draft_one() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-pub"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    // After publication: n1's draft gains a headline, n2 (never published)
    // holds one.
    set_body(&env, "n1", &["sec-pub", "sec-later"]).await;
    set_body(&env, "n2", &["sec-draft"]).await;

    let r = get_as(&env, &env.viewer, "sec-pub").await.unwrap();
    assert_eq!(r["node_id"], json!("n1"), "{r}");
    assert_eq!(r["anchor"], json!("sec-pub"), "{r}");
    assert_eq!(r["title"], json!("Approved n1"), "{r}");
    assert_eq!(r["revision"]["state"], json!("in_force"), "{r}");
    assert!(!r["body"].as_str().unwrap().contains("sec-later"), "{r}");
    // A published node's own id answers as itself, with no anchor.
    let own = get_as(&env, &env.viewer, "n1").await.unwrap();
    assert!(own.get("anchor").is_none(), "{own}");

    for draft_only in ["sec-later", "sec-draft"] {
        assert_eq!(
            err_kind(get_as(&env, &env.viewer, draft_only).await),
            "node_not_in_kb",
            "{draft_only} is only in a draft"
        );
    }
    let m = get_as(&env, &env.editor, "sec-draft").await.unwrap();
    assert_eq!(
        (m["node_id"].clone(), m["anchor"].clone()),
        (json!("n2"), json!("sec-draft"))
    );
    let m = get_as(&env, &env.editor, "sec-later").await.unwrap();
    assert_eq!(m["node_id"], json!("n1"), "{m}");
    // A member asking for the published view gets the reader's answers.
    let p = |id: &str| json!({"kb_id": KB, "node_id": id, "view": "published"});
    let m = call(&env, &env.editor, "kb/query.get", p("sec-pub"))
        .await
        .unwrap();
    assert_eq!(
        (m["node_id"].clone(), m["anchor"].clone()),
        (json!("n1"), json!("sec-pub"))
    );
    assert_eq!(m["title"], json!("Approved n1"), "{m}");
    let e = call(&env, &env.editor, "kb/query.get", p("sec-draft")).await;
    assert_eq!(err_kind(e), "node_not_in_kb");
}

/// Drafts neither split nor add a published claim: a draft holding the same
/// id as a published node leaves the reader one holder while the member
/// sees two. Two PUBLISHED holders are an ambiguity naming both, never a
/// pick. Kills: a pick among published holders (`first-holder`).
#[tokio::test]
async fn only_published_holders_count_and_two_are_never_settled_by_a_pick() {
    let env = env().await;
    policy(&env, json!({})).await;
    // n1 also holds a headline whose id is n3's own: the node wins.
    set_body(&env, "n1", &["sec-one", "sec-two", "n3"]).await;
    set_body(&env, "n3", &["sec-two"]).await;
    let rq = approved(&env, &["n1", "n3"]).await;
    into_force(&env, &rq).await;
    set_body(&env, "n2", &["sec-one"]).await;

    let r = get_as(&env, &env.viewer, "sec-one").await.unwrap();
    assert_eq!(
        r["node_id"],
        json!("n1"),
        "a draft split a published claim: {r}"
    );
    let e = get_as(&env, &env.editor, "sec-one").await.unwrap_err();
    assert_eq!(kind(&e), "ambiguous_anchor");
    assert_eq!(named(&e), json!(["n1", "n2"]));

    let e = get_as(&env, &env.viewer, "sec-two").await.unwrap_err();
    assert_eq!(kind(&e), "ambiguous_anchor");
    assert_eq!(named(&e), json!(["n1", "n3"]));
    assert!(!e.message.contains("n2"), "{}", e.message);

    let own = get_as(&env, &env.viewer, "n3").await.unwrap();
    assert_eq!(own["node_id"], json!("n3"), "{own}");
    assert!(
        own.get("anchor").is_none(),
        "a node's own id is never an anchor: {own}"
    );
}

/// A frozen source that no longer verifies (a damaged store: the trigger
/// that keeps sources immutable is dropped to make one) turns a miss into a
/// fault through `kb/query.get`, never an absence, since that source might
/// hold the id; the message does not say how many are damaged.
#[tokio::test]
async fn a_damaged_published_source_is_a_fault_never_an_absence() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-a"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    // Damaged before any lookup read it (a source once read is never read
    // again: it is immutable).
    assert!(
        env.store
            .published_anchors
            .lock()
            .unwrap()
            .get(KB)
            .is_none(),
        "nothing has read the claims yet"
    );
    env.store
        .review_write(|c| {
            c.execute("DROP TRIGGER kb_review_sources_no_update")?;
            Ok(c.execute("UPDATE kb_review_sources SET content = x'00'")?)
        })
        .await
        .unwrap();
    let e = get_as(&env, &env.viewer, "sec-zz").await.unwrap_err();
    assert_eq!(kind(&e), "internal", "{e:?}");
    assert!(
        !e.message.chars().any(|c| c.is_ascii_digit()),
        "{}",
        e.message
    );
}

/// A new revision entering into force moves the claims at once: the
/// headline it dropped is a miss and the one it added resolves, though the
/// first lookup cached the old claims. The same through derogation. Kills: a
/// cache that never compares the review head (`stale-cache`).
#[tokio::test]
async fn a_review_event_moves_the_published_claims() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-a"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    let r = get_as(&env, &env.viewer, "sec-a").await.unwrap();
    assert_eq!(r["node_id"], json!("n1"));
    assert_eq!(
        err_kind(get_as(&env, &env.viewer, "sec-b").await),
        "node_not_in_kb"
    );

    set_body(&env, "n1", &["sec-b"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    let r = get_as(&env, &env.viewer, "sec-b").await.unwrap();
    assert_eq!(
        (r["node_id"].clone(), r["anchor"].clone()),
        (json!("n1"), json!("sec-b"))
    );
    assert_eq!(
        err_kind(get_as(&env, &env.viewer, "sec-a").await),
        "node_not_in_kb",
        "a superseded revision's headline still resolved"
    );

    let d = json!({"kb_id": KB, "node_id": "n1", "effective_at": super::act_tests::NOW,
                   "reason": "Retired."});
    super::act_tests::as_(
        &env,
        &super::act_tests::approver(&env),
        "kb/review.derogate",
        d,
    )
    .await
    .unwrap();
    assert_eq!(
        err_kind(get_as(&env, &env.viewer, "sec-b").await),
        "node_not_in_kb",
        "a derogated revision's headline still resolved"
    );
}

/// The race between reading the claims and serving the holder: claims read
/// before a revision was superseded, found under the current head, must not
/// serve the new revision (which lacks the headline) as its holder. They are
/// derived again, and the headline is a miss. Kills: serving whatever is in
/// force now without checking it holds the id (`no-recheck`).
#[tokio::test]
async fn claims_read_before_a_supersession_never_serve_the_new_revision() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-a"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    get_as(&env, &env.viewer, "sec-a").await.unwrap();
    let stale = env
        .store
        .published_anchors
        .lock()
        .unwrap()
        .get(KB)
        .cloned()
        .expect("the first lookup cached its claims");

    set_body(&env, "n1", &["sec-b"]).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    // The lost race: the old claims, as though read at the new head.
    get_as(&env, &env.viewer, "sec-b").await.unwrap();
    let head = env.store.published_anchors.lock().unwrap()[KB].0.clone();
    env.store
        .published_anchors
        .lock()
        .unwrap()
        .insert(KB.to_string(), (head, stale.1));

    assert_eq!(
        err_kind(get_as(&env, &env.viewer, "sec-a").await),
        "node_not_in_kb",
        "the new revision was served for a headline it does not hold"
    );
}

/// A KB with review off has no published view: an anchor resolves through
/// the working copy for every member, the viewer included, as before.
#[tokio::test]
async fn review_off_leaves_the_working_view_s_anchors_alone() {
    let env = env().await;
    set_body(&env, "n2", &["sec-draft"]).await;
    let r = get_as(&env, &env.viewer, "sec-draft").await.unwrap();
    assert_eq!(
        (r["node_id"].clone(), r["anchor"].clone()),
        (json!("n2"), json!("sec-draft"))
    );
}

/// G2.1: `kb/query.resolve` in the published view, a reader's only view and
/// a member's on request. A published node and a published headline resolve.
/// Every other id gets exactly `kb/query.get`'s refusal:
/// - a headline only a draft holds, and an id nothing holds, which are one
///   answer but for the id;
/// - a headline two published nodes hold, `ambiguous_anchor`;
/// - a reader's request for the working view.
/// A member resolves the draft headline in the working view. Kills: the
/// published view answered from the working copy, for a reader
/// (`resolve-working-for-readers`) or a member (`published-ignored-for-members`).
#[tokio::test]
async fn a_reader_resolves_only_what_is_published() {
    let env = env().await;
    policy(&env, json!({})).await;
    set_body(&env, "n1", &["sec-pub", "sec-dup"]).await;
    set_body(&env, "n3", &["sec-dup"]).await;
    let rq = approved(&env, &["n1", "n3"]).await;
    into_force(&env, &rq).await;
    set_body(&env, "n2", &["sec-draft"]).await;
    let ask = |method: &'static str, who: String, id: &str, view: Option<&str>| {
        let mut p = json!({"kb_id": KB, "node_id": id});
        if let Some(v) = view {
            p["view"] = json!(v);
        }
        let env = &env;
        async move { call(env, &who, method, p).await }
    };
    let text = |e: &McpError| serde_json::to_string(e).unwrap();

    for who in [env.viewer.clone(), env.editor.clone()] {
        let view = (who == env.editor).then_some("published");
        let r = ask("kb/query.resolve", who.clone(), "sec-pub", view)
            .await
            .unwrap();
        assert_eq!(
            r,
            json!({"node_id": "n1", "anchor": "sec-pub", "served": "published"})
        );
        let r = ask("kb/query.resolve", who.clone(), "n1", view)
            .await
            .unwrap();
        assert_eq!(
            r,
            json!({"node_id": "n1", "anchor": null, "served": "published"})
        );
        let missing = ask("kb/query.resolve", who.clone(), "no-such", view)
            .await
            .unwrap_err();
        for id in ["sec-draft", "n2", "sec-dup", "no-such"] {
            let e = ask("kb/query.resolve", who.clone(), id, view)
                .await
                .unwrap_err();
            let g = ask("kb/query.get", who.clone(), id, view)
                .await
                .unwrap_err();
            assert_eq!(text(&e), text(&g), "{id}: resolve and get refuse alike");
            if id != "sec-dup" {
                assert_eq!(
                    text(&e).replace(id, "<id>"),
                    text(&missing).replace("no-such", "<id>"),
                    "{id} told apart from a missing id"
                );
            }
        }
        let dup = ask("kb/query.resolve", who.clone(), "sec-dup", view)
            .await
            .unwrap_err();
        assert_eq!(err_kind(Err::<Value, _>(dup)), "ambiguous_anchor");
    }
    let r = ask(
        "kb/query.resolve",
        env.viewer.clone(),
        "sec-draft",
        Some("working"),
    )
    .await;
    let g = ask(
        "kb/query.get",
        env.viewer.clone(),
        "sec-draft",
        Some("working"),
    )
    .await;
    assert_eq!(
        text(&r.unwrap_err()),
        text(&g.unwrap_err()),
        "no working view for a reader"
    );
    let r = ask("kb/query.resolve", env.editor.clone(), "sec-draft", None)
        .await
        .unwrap();
    assert_eq!(
        r,
        json!({"node_id": "n2", "anchor": "sec-draft", "served": "working"})
    );
}
