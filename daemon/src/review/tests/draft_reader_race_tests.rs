//! ADR-113 Amendment 9: what a draft reader is answered when a node enters
//! into force during its request, and the answers that follow a node's own
//! state rather than the request's: the published view asked for, link
//! targets, the mark on a revision and the blobs of revisions and versions.
//!
//! The estate is `draft_reader_node_tests`'. In a race, the request pauses
//! between its reads of working content and its second decision; `n2` is put
//! into force there.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::act_tests::{approver, as_};
use super::draft_reader_node_tests::{
    attach, collab, estate, open_blob, refused, successor_blob, without_grant, OPEN,
};
use super::published_view_tests::into_force;
use super::*;
use crate::doc_store::Pause;

/// What `n2`'s working copy says once it has moved past its requested
/// revision: no answer made after `n2` entered into force may carry it.
const LATER: &str = "Later unreviewed wording";

/// The blob only `n2`'s later working copy references.
fn later_blob() -> String {
    hex::encode([0x53u8; 32])
}

/// The estate, with `n2`'s working copy moved past the revision in review and
/// `n3`, never requested, matching the same words.
async fn race_estate() -> Env {
    let env = estate().await;
    retitle(&env, "n2", LATER).await;
    attach(&env, "n2", "later.png", &later_blob()).await;
    retitle(&env, "n3", LATER).await;
    env
}

/// Approve `n2`'s open request and put it into force.
async fn force_n2(env: &Env) {
    force(env, "n2").await;
}

/// Approve `node`'s open request, as far as it is not, and put it into force.
async fn force(env: &Env, node: &str) {
    let p = json!({"kb_id": KB});
    let pending = call(env, &env.editor, "kb/review.pending", p)
        .await
        .unwrap();
    let request = pending["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["revisions"][0]["node_id"] == node)
        .expect("the node's open request");
    for rev in request["revisions"].as_array().unwrap() {
        if rev["state"] == "approved" {
            continue;
        }
        let p = json!({"kb_id": KB, "revision_id": rev["revision_id"]});
        as_(env, &approver(env), "kb/review.approve", p)
            .await
            .unwrap();
    }
    into_force(env, request["request_id"].as_str().unwrap()).await;
}

/// `request`'s answer, with `n2` put into force between its reads and its
/// second decision. Fails when the request never reaches that point.
async fn while_entering_force<T>(env: &Env, request: impl Future<Output = T>) -> T {
    let pause = new_pause();
    env.store.pause_after_working_read(pause.clone());
    entering_at(env, pause, request).await
}

fn new_pause() -> Pause {
    Pause {
        reached: Arc::new(tokio::sync::Notify::new()),
        proceed: Arc::new(tokio::sync::Notify::new()),
    }
}

/// `request`'s answer, with `n2` put into force while it waits at `pause`.
async fn entering_at<T>(env: &Env, pause: Pause, request: impl Future<Output = T>) -> T {
    let enter = async {
        tokio::time::timeout(Duration::from_secs(20), pause.reached.notified())
            .await
            .expect("the request never decided again after its reads");
        force_n2(env).await;
        pause.proceed.notify_one();
    };
    tokio::join!(request, enter).0
}

/// A call's answer or refusal as one value.
fn answer(r: Result<Value, McpError>) -> Value {
    r.unwrap_or_else(|e| json!({"error": e.message, "data": e.data}))
}

/// The same call, raced against `n2` entering force, answers as it does once
/// `n2` is in force.
async fn raced_as_served(method: &str, params: Value) -> Value {
    let env = race_estate().await;
    let v = env.viewer.clone();
    let raced = while_entering_force(&env, call(&env, &v, method, params.clone())).await;
    let raced = answer(raced);
    let after = answer(call(&env, &v, method, params).await);
    assert_eq!(raced, after, "{method}: raced, then asked again");
    raced
}

fn n(id: &str) -> Value {
    json!({"kb_id": KB, "node_id": id})
}

#[tokio::test]
async fn a_node_entering_force_during_get_is_answered_as_served() {
    let got = raced_as_served("kb/query.get", n("n2")).await;
    assert_eq!(
        (&got["title"], &got["served"]),
        (&json!(OPEN), &json!("published"))
    );
}

#[tokio::test]
async fn a_node_entering_force_during_resolve_is_answered_as_served() {
    let got = raced_as_served("kb/query.resolve", n("n2")).await;
    assert_eq!(got["served"], "published");
}

#[tokio::test]
async fn a_node_entering_force_during_node_fetch_is_answered_as_served() {
    let env = race_estate().await;
    let v = env.viewer.clone();
    let got = while_entering_force(&env, collab(&env, &v, "kb/node_fetch", n("n2"))).await;
    assert!(!got.to_string().contains(LATER), "{got}");
    assert_eq!(got["result"]["served"], "published", "{got}");
}

#[tokio::test]
async fn a_node_entering_force_during_list_is_listed_as_served() {
    let list = raced_as_served("kb/query.list", json!({"kb_id": KB})).await;
    let nodes = list["nodes"].as_array().unwrap();
    assert_eq!(
        (&nodes[1]["id"], &nodes[1]["title"], &nodes[1]["served"]),
        (&json!("n2"), &json!(OPEN), &json!("published")),
        "{list}"
    );
}

/// The hits and the counts: `n2` matched by its working copy alone is neither
/// listed nor counted, and leaves no page to follow.
#[tokio::test]
async fn a_node_entering_force_during_search_is_searched_as_served() {
    let p = json!({"kb_id": KB, "query": "later", "limit": 1});
    let s = raced_as_served("kb/query.search", p).await;
    assert_eq!(
        (&s["matched"], &s["next_offset"]),
        (&json!(1), &Value::Null),
        "{s}"
    );
    assert_eq!(s["results"][0]["id"], "n3", "{s}");
}

/// Entering force once the published view is read, `n2` is not in it. The
/// answer holds `n2` once all the same, as served, because the unserved are
/// told from a served set read before: read after, it would hold `n2` in
/// neither part.
#[tokio::test]
async fn a_node_entering_force_between_the_two_reads_is_answered_once() {
    for (method, params) in [
        ("kb/query.list", json!({"kb_id": KB})),
        ("kb/query.search", json!({"kb_id": KB, "query": "unserved"})),
        ("kb/query.search", json!({"kb_id": KB, "query": ""})),
    ] {
        let env = race_estate().await;
        let v = env.viewer.clone();
        let pause = new_pause();
        env.store.pause_after_published_read(pause.clone());
        let raced = entering_at(&env, pause, call(&env, &v, method, params.clone())).await;
        let after = answer(call(&env, &v, method, params.clone()).await);
        assert_eq!(answer(raced), after, "{method} {params}");
    }
}

#[tokio::test]
async fn a_node_entering_force_during_history_is_refused() {
    let env = race_estate().await;
    let v = env.viewer.clone();
    let caller = crate::collab_handler::Caller::keyed(Some(&v));
    let params = n("n2");
    let https = crate::collab_handler::history_https_read;
    let request = https("kb/history.list", &params, &env.store, caller);
    let got = while_entering_force(&env, request).await.unwrap();
    assert!(refused(&got), "{got:?}");
}

#[tokio::test]
async fn a_node_entering_force_during_by_code_is_answered_as_served() {
    let got = raced_as_served("kb/review.by_code", json!({"kb_id": KB, "code": "PRO-2"})).await;
    assert_eq!(
        (&got["view"], &got["title"]),
        (&json!("in_force"), &json!(OPEN)),
        "{got}"
    );
}

#[tokio::test]
async fn a_node_entering_force_during_status_is_refused() {
    let got = raced_as_served("kb/review.status", n("n2")).await;
    assert_eq!(got["data"]["kind"], "published_view_only", "{got}");
}

#[tokio::test]
async fn a_node_entering_force_during_a_blob_download_refuses_its_working_blob() {
    let env = race_estate().await;
    let sha = later_blob();
    let caller = crate::collab_handler::Caller::keyed(Some(&env.viewer));
    let may = crate::review::published::reader_may_fetch_blob;
    let got = while_entering_force(&env, may(&env.store, KB, caller, &sha)).await;
    assert!(!got, "only the working copy of a node now in force");
}

/// A revision read by its id while its node enters into force: `n2`'s open
/// revision is then the one in force, and one withdrawn before it is a served
/// node's draft, which a draft reader does not read.
#[tokio::test]
async fn a_node_entering_force_during_a_revision_read_is_answered_as_served() {
    let env = race_estate().await;
    let v = env.viewer.clone();
    let revision = |id: &str| json!({"kb_id": KB, "revision": id});
    let of_n2 = call(&env, &v, "kb/query.revisions", n("n2")).await.unwrap();
    let open = of_n2["revisions"][0]["revision_id"].as_str().unwrap();
    let read = call(&env, &v, "kb/query.get", revision(open));
    let got = while_entering_force(&env, read).await.unwrap();
    assert_eq!(
        (&got["served"], &got["revision"]["state"]),
        (&json!("published"), &json!("in_force")),
        "{got}"
    );

    let env = race_estate().await;
    let v = env.viewer.clone();
    let of_n2 = call(&env, &v, "kb/query.revisions", n("n2")).await.unwrap();
    let old = of_n2["revisions"][0]["revision_id"].as_str().unwrap();
    let pending = call(&env, &env.editor, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    let open = pending["requests"].as_array().unwrap();
    let open = open
        .iter()
        .find(|q| q["revisions"][0]["node_id"] == "n2")
        .unwrap();
    let p = json!({"kb_id": KB, "request_id": open["request_id"], "reason": "again"});
    as_(&env, &person(&env.editor), "kb/review.withdraw", p)
        .await
        .unwrap();
    request(&env, &env.editor, &["n2"]).await.unwrap();
    let read = call(&env, &v, "kb/query.get", revision(old));
    let got = while_entering_force(&env, read).await;
    assert_eq!(err_kind(got), "unknown_revision");
}

/// Asked for the published view, a draft reader is answered exactly as a
/// plain reader.
#[tokio::test]
async fn the_published_view_of_a_draft_reader_is_a_readers() {
    let env = estate().await;
    let v = env.viewer.clone();
    let asked = [
        ("kb/query.list", json!({"kb_id": KB, "view": "published"})),
        (
            "kb/query.search",
            json!({"kb_id": KB, "view": "published", "query": "unserved"}),
        ),
        (
            "kb/query.search",
            json!({"kb_id": KB, "view": "published", "query": "approved"}),
        ),
        (
            "kb/query.get",
            json!({"kb_id": KB, "view": "published", "node_id": "n2"}),
        ),
        (
            "kb/query.resolve",
            json!({"kb_id": KB, "view": "published", "node_id": "n2"}),
        ),
    ];
    let mut draft = Vec::new();
    for (m, p) in &asked {
        draft.push(answer(call(&env, &v, m, p.clone()).await));
    }
    without_grant(&env).await;
    for ((m, p), d) in asked.iter().zip(draft) {
        let plain = answer(call(&env, &v, m, p.clone()).await);
        assert_eq!(d, plain, "{m} {p}");
    }
}

/// An unserved page's link to a served node is decided by that node: the
/// title is the published one, whichever view the page was asked in.
#[tokio::test]
async fn a_served_target_of_an_unserved_page_is_read_by_its_own_node() {
    let env = estate().await;
    let editor = env.editor.clone();
    edit_with(&env.store, KB, "n3", &editor, |d| {
        d.set_body("See [[id:n1]].")
    })
    .await;
    let v = env.viewer.clone();
    for view in [None, Some("working")] {
        let mut p = n("n3");
        if let Some(view) = view {
            p["view"] = json!(view);
        }
        let got = call(&env, &v, "kb/query.get", p).await.unwrap();
        assert_eq!(
            got["targets"],
            json!([{"id": "n1", "kb_id": KB, "readable": true, "title": "Approved n1"}]),
            "view {view:?}: {got}"
        );
    }
}

/// `get {revision}` says which copy it carries: a revision in force or once in
/// force is "published", any other "working".
#[tokio::test]
async fn a_revision_read_carries_the_served_mark() {
    let mut seen = std::collections::BTreeSet::new();
    let env = estate().await;
    marks(&env, &mut seen).await;
    force(&env, "n1").await;
    marks(&env, &mut seen).await;
    let want = ["approved", "in_force", "in_review", "superseded"];
    assert!(seen.iter().eq(want.iter()), "{seen:?}");
}

/// Check the mark on every revision an editor and a draft reader can read.
async fn marks(env: &Env, seen: &mut std::collections::BTreeSet<String>) {
    for (who, node) in [
        (env.editor.clone(), "n1"),
        (env.editor.clone(), "n2"),
        (env.viewer.clone(), "n1"),
        (env.viewer.clone(), "n2"),
    ] {
        let revs = call(env, &who, "kb/query.revisions", n(node))
            .await
            .unwrap();
        for r in revs["revisions"].as_array().unwrap() {
            let p = json!({"kb_id": KB, "revision": r["revision_id"]});
            let got = call(env, &who, "kb/query.get", p).await.unwrap();
            let want = match r["state"].as_str().unwrap() {
                "in_force" | "superseded" => "published",
                "in_review" | "approved" => "working",
                other => panic!("a state this estate does not hold: {other}"),
            };
            seen.insert(r["state"].as_str().unwrap().to_string());
            assert_eq!(got["served"], want, "{node} {}: {got}", r["state"]);
        }
    }
}

/// Cut a named version of `node`.
async fn checkpoint(env: &Env, node: &str) {
    let p = json!({"kb_id": KB, "node_id": node, "name": "kept"});
    let r = collab(env, &env.editor, "kb/history.checkpoint", p).await;
    assert!(r.get("error").is_none(), "{r}");
}

async fn detach(env: &Env, node: &str, name: &str) {
    let editor = env.editor.clone();
    edit_with(&env.store, KB, node, &editor, |d| d.remove_attachment(name)).await;
}

/// Attach a rendered PDF to every revision of `node`.
async fn attach_rendered(env: &Env, node: &'static str, sha: String) {
    env.store
        .review_write(move |c| {
            let mut st = c.prepare(
                "INSERT INTO kb_review_attachments
                 (kb_id, revision_id, kind, seq, sha256, size, content_type, uploader,
                  uploader_kind, at, event_seq, state)
                 SELECT kb_id, revision_id, 'rendered_pdf', 1, ?1, 10, 'application/pdf',
                        'seed', 'person', 0, 0, 'current'
                 FROM kb_review_revisions WHERE node_id = ?2",
            )?;
            st.bind((1, sha.as_str()))?;
            st.bind((2, node))?;
            st.next()?;
            Ok(())
        })
        .await
        .unwrap();
}

/// A blob an unserved node's revision or version references is a draft
/// reader's, though its working copy no longer does; a served node's is not,
/// and a plain reader has neither.
#[tokio::test]
async fn a_draft_reader_fetches_the_blobs_of_an_unserved_nodes_revisions_and_versions() {
    let env = estate().await;
    let (versioned, rendered) = (hex::encode([0x54u8; 32]), hex::encode([0x55u8; 32]));
    // Only n2's revision in review holds open.png from here on.
    detach(&env, "n2", "open.png").await;
    attach(&env, "n2", "kept.png", &versioned).await;
    checkpoint(&env, "n2").await;
    detach(&env, "n2", "kept.png").await;
    checkpoint(&env, "n1").await;
    attach_rendered(&env, "n2", rendered.clone()).await;
    let v = env.viewer.clone();
    let may = |sha: String| {
        let (env, v) = (&env, v.clone());
        async move {
            let caller = crate::collab_handler::Caller::keyed(Some(&v));
            crate::review::published::reader_may_fetch_blob(&env.store, KB, caller, &sha).await
        }
    };
    assert!(may(open_blob()).await, "n2's revision");
    assert!(may(versioned.clone()).await, "n2's version");
    assert!(may(rendered.clone()).await, "n2's revision attachment");
    assert!(!may(successor_blob()).await, "a served node's draft");
    // With the versions' content gone, as pruning leaves them, the revision
    // alone holds open.png, and nothing holds the version's blob.
    env.store
        .review_write(|c| {
            c.execute("UPDATE kb_node_history SET content = NULL WHERE node_id = 'n2'")?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(may(open_blob()).await, "n2's revision alone");
    assert!(!may(versioned.clone()).await, "a pruned version");
    without_grant(&env).await;
    for sha in [open_blob(), versioned, rendered] {
        assert!(!may(sha).await, "a plain reader");
    }
}
