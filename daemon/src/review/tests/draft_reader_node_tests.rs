//! ADR-113 Amendment 9: the draft-read grant is decided per node. One draft
//! reader (a viewer on `draft_readers`), one plain reader and one editor on a
//! review-enabled KB holding:
//! - `n1`, in force as "Approved n1", whose working copy and a second,
//!   approved-but-not-yet-in-force revision carry [`SUCCESSOR`], with an
//!   attachment only the working copy references;
//! - `n2`, never approved, whose working copy and revision in review carry
//!   [`OPEN`], with an attachment of its own;
//! - `n3`, never requested.
//!
//! The draft reader reads `n2` and `n3` as they stand, marked `served:
//! "working"`, and `n1` only as published, marked `served: "published"`: no
//! answer on any surface carries [`SUCCESSOR`] or its attachment. The plain
//! reader still sees no unserved node, and the editor still sees every
//! working copy. Each test names the guard it kills.

use std::collections::HashSet;

use mae_sync::kb::AttachmentRef;
use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy};
use super::published_view_tests::{approved, into_force};
use super::*;
use crate::collab_handler::tests::{dispatch_as, test_broadcaster};

/// What only `n1`'s in-progress revision says: no draft reader may see it.
pub(super) const SUCCESSOR: &str = "Inforce successor wording";
/// What `n2`'s working copy says: a draft reader sees it, a reader never.
pub(super) const OPEN: &str = "Unserved draft wording";

/// The blob only `n1`'s working copy references.
pub(super) fn successor_blob() -> String {
    hex::encode([0x51u8; 32])
}

/// The blob only `n2`'s working copy references.
pub(super) fn open_blob() -> String {
    hex::encode([0x52u8; 32])
}

pub(super) async fn attach(env: &Env, node: &str, name: &str, sha: &str) {
    let pic = AttachmentRef::new(sha.to_string(), 10, "image/png").unwrap();
    let editor = env.editor.clone();
    edit_with(&env.store, KB, node, &editor, |d| {
        d.set_attachment(name, &pic).unwrap()
    })
    .await;
}

async fn set_code(env: &Env, node: &str, code: &str) {
    let p = json!({"kb_id": KB, "node_id": node, "doc_code": code});
    call(env, &env.owner, "kb/review.set_code", p)
        .await
        .unwrap();
}

/// The estate, with the viewer named on the draft-read list.
pub(super) async fn estate() -> Env {
    let env = env().await;
    super::draft_reader_tests::bind_viewer(&env).await;
    policy(&env, json!({"draft_readers": [{"member": env.viewer}]})).await;
    set_code(&env, "n1", "PRO-1").await;
    set_code(&env, "n2", "PRO-2").await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    retitle(&env, "n1", SUCCESSOR).await;
    attach(&env, "n1", "next.png", &successor_blob()).await;
    let next = request(&env, &env.editor, &["n1"]).await.unwrap();
    for rev in next["revisions"].as_array().unwrap() {
        let p = json!({"kb_id": KB, "revision_id": rev["revision_id"]});
        as_(&env, &approver(&env), "kb/review.approve", p)
            .await
            .unwrap();
    }
    retitle(&env, "n2", OPEN).await;
    attach(&env, "n2", "open.png", &open_blob()).await;
    request(&env, &env.editor, &["n2"]).await.unwrap();
    env
}

/// A plain reader: the same KB with the list emptied.
pub(super) async fn without_grant(env: &Env) {
    let p = json!({"kb_id": KB, "draft_readers": []});
    call(env, &env.owner, "kb/review.set_policy", p)
        .await
        .unwrap();
}

pub(super) async fn collab(env: &Env, who: &str, method: &str, params: Value) -> Value {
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

/// Whether `v` carries anything of `n1`'s in-progress revision.
fn shows_successor(v: &Value) -> bool {
    let text = v.to_string();
    text.contains(SUCCESSOR) || text.contains(&successor_blob())
}

pub(super) fn refused(v: &Result<Value, McpError>) -> bool {
    matches!(v, Err(e) if kind(e) == "published_view_only")
}

fn ids(list: &Value) -> Vec<String> {
    list["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

/// Every method a draft reader can name, on every surface, aimed at the
/// served node, its document, its collection and its successor's words: no
/// answer carries the successor. Kills a draft reader served the working
/// copy of a node in force on any path (`published_view::is_reader` treating
/// the list as "no reader", as Amendment 6 G3 did).
#[tokio::test]
async fn no_method_shows_a_draft_reader_a_served_nodes_working_copy() {
    let env = estate().await;
    let v = &env.viewer;
    let docs = [mae_sync::kb_node_doc_name(KB, "n1"), format!("kbc:{KB}")];
    for doc in &docs {
        let params = json!({"kb_id": KB, "node_id": "n1", "doc": doc, "query": "successor",
            "code": "PRO-1", "seq": 1, "from": 1, "to": 2, "state_vector": ""});
        for m in super::reader_view_tests::COLLAB_METHODS {
            let r = collab(&env, v, m, params.clone()).await;
            assert!(!shows_successor(&r), "{m} {doc}: {r}");
        }
        for m in kb_query::METHODS.iter().chain(crate::review::METHODS) {
            let r = call(&env, v, m, params.clone()).await;
            let r = r.unwrap_or_else(|e| json!({"error": e.message, "data": e.data}));
            assert!(!shows_successor(&r), "{m}: {r}");
        }
        let https = crate::collab_handler::history_https_read;
        for m in [
            "kb/history.list",
            "kb/history.get",
            "kb/history.diff",
            "kb/history.verify",
        ] {
            let caller = crate::collab_handler::Caller::keyed(Some(v));
            let r = https(m, &params, &env.store, caller).await.unwrap();
            let r = r.unwrap_or_else(|e| json!({"error": e.message}));
            assert!(!shows_successor(&r), "{m} over HTTPS: {r}");
        }
    }
    // The revision by number and by id: the approved successor is a draft's.
    let by_rev = json!({"kb_id": KB, "code": "PRO-1", "rev": 1});
    let r = call(&env, v, "kb/review.by_code", by_rev).await;
    assert_eq!(err_kind(r), "unknown_revision");
    // The editor reads the successor where the draft reader does not.
    let n1 = json!({"kb_id": KB, "node_id": "n1"});
    let e = call(&env, &env.editor, "kb/query.get", n1).await.unwrap();
    assert_eq!(e["title"], SUCCESSOR);
}

/// `kb/query.get` and `resolve`, and `kb/node_fetch` on the sync session: the
/// served node as published, the unserved ones as they stand, each marked;
/// never a document's state. The plain reader still sees no unserved node.
/// Kills deciding the grant per KB rather than per node, and a draft reader's
/// fetch that sends a CRDT.
#[tokio::test]
async fn a_draft_reader_reads_an_unserved_node_and_only_as_published_a_served_one() {
    let env = estate().await;
    let v = env.viewer.clone();
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let get = call(&env, &v, "kb/query.get", n("n1")).await.unwrap();
    assert_eq!(
        (&get["title"], &get["served"]),
        (&json!("Approved n1"), &json!("published"))
    );
    let open = call(&env, &v, "kb/query.get", n("n2")).await.unwrap();
    assert_eq!(
        (&open["title"], &open["served"]),
        (&json!(OPEN), &json!("working"))
    );
    let never = call(&env, &v, "kb/query.get", n("n3")).await.unwrap();
    assert_eq!(never["served"], "working");
    for (id, served) in [("n1", "published"), ("n2", "working")] {
        let r = call(&env, &v, "kb/query.resolve", n(id)).await.unwrap();
        assert_eq!((&r["node_id"], &r["served"]), (&json!(id), &json!(served)));
    }
    // Asked for the working view, the served node is refused, not swapped.
    let mut working = n("n1");
    working["view"] = json!("working");
    assert!(refused(&call(&env, &v, "kb/query.get", working).await));
    let mut working = n("n2");
    working["view"] = json!("working");
    let w = call(&env, &v, "kb/query.get", working).await.unwrap();
    assert_eq!(w["title"], OPEN);
    // Asked for the published view, an unserved node answers as a missing one.
    let mut published = n("n2");
    published["view"] = json!("published");
    let r = call(&env, &v, "kb/query.get", published).await;
    assert_eq!(err_kind(r), "node_not_in_kb");
    // A node no KB holds answers as it does to any reader.
    let missing = call(&env, &v, "kb/query.get", n("n-none")).await;
    assert_eq!(err_kind(missing), "node_not_in_kb");

    let fetch = collab(&env, &v, "kb/node_fetch", n("n1")).await;
    assert_eq!(fetch["result"]["title"], "Approved n1", "{fetch}");
    assert_eq!(fetch["result"]["served"], "published");
    let fetch = collab(&env, &v, "kb/node_fetch", n("n2")).await;
    let res = &fetch["result"];
    assert_eq!(
        (&res["title"], &res["served"]),
        (&json!(OPEN), &json!("working"))
    );
    assert!(
        res.get("state").is_none(),
        "no CRDT to a draft reader: {fetch}"
    );
    assert_eq!(res["published_view_only"], true);

    // The editor: every working copy, marked as such.
    let e = call(&env, &env.editor, "kb/query.get", n("n1"))
        .await
        .unwrap();
    assert_eq!(
        (&e["title"], &e["served"]),
        (&json!(SUCCESSOR), &json!("working"))
    );
    let e = collab(&env, &env.editor, "kb/node_fetch", n("n1")).await;
    assert!(e["result"]["state"].is_string(), "{e}");

    without_grant(&env).await;
    let r = call(&env, &v, "kb/query.get", n("n2")).await;
    assert_eq!(err_kind(r), "node_not_in_kb", "a plain reader");
    let r = call(&env, &v, "kb/query.get", n("n1")).await.unwrap();
    assert_eq!(r["served"], "published");
}

/// `kb/query.list`: the published view's nodes and the unserved working
/// copies, in one node-id order, paged without loss or repeat. The plain
/// reader lists the published node alone. Kills listing a served node's
/// working copy, and a merge that drops or repeats a node across pages.
#[tokio::test]
async fn a_draft_reader_lists_served_nodes_published_and_the_rest_working() {
    let env = estate().await;
    let v = env.viewer.clone();
    let list = call(&env, &v, "kb/query.list", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert!(!shows_successor(&list), "{list}");
    assert_eq!(ids(&list), ["n1", "n2", "n3"], "{list}");
    let nodes = list["nodes"].as_array().unwrap();
    assert_eq!(
        (&nodes[0]["title"], &nodes[0]["served"]),
        (&json!("Approved n1"), &json!("published"))
    );
    assert_eq!(
        (&nodes[1]["title"], &nodes[1]["served"]),
        (&json!(OPEN), &json!("working"))
    );
    assert_eq!(nodes[2]["served"], "working");
    // One at a time: the same three, in order.
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..5 {
        let mut p = json!({"kb_id": KB, "limit": 1});
        if let Some(a) = &after {
            p["after"] = json!(a);
        }
        let page = call(&env, &v, "kb/query.list", p).await.unwrap();
        seen.extend(ids(&page));
        after = page["next_after"].as_str().map(str::to_string);
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["n1", "n2", "n3"]);
    let e = call(&env, &env.editor, "kb/query.list", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(e["nodes"][0]["title"], SUCCESSOR);
    assert_eq!(e["nodes"][0]["served"], "working");
    without_grant(&env).await;
    let r = call(&env, &v, "kb/query.list", json!({"kb_id": KB}))
        .await
        .unwrap();
    assert_eq!(ids(&r), ["n1"], "a plain reader");
}

/// `kb/query.search`: the served node by its published revision, the unserved
/// ones by their working copies, counted together. Kills searching a served
/// node's working copy, and leaving the unserved ones out.
#[tokio::test]
async fn a_draft_reader_searches_published_and_unserved_working_text() {
    let env = estate().await;
    let v = env.viewer.clone();
    let search = |who: String, q: &'static str| {
        let env = &env;
        async move {
            let p = json!({"kb_id": KB, "query": q});
            call(env, &who, "kb/query.search", p).await.unwrap()
        }
    };
    let hit_ids = |r: &Value| -> Vec<String> {
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["id"].as_str().unwrap().to_string())
            .collect()
    };
    let s = search(v.clone(), "successor").await;
    assert!(hit_ids(&s).is_empty() && !shows_successor(&s), "{s}");
    assert_eq!(
        s["matched"], 0,
        "a served node's working copy is never matched: {s}"
    );
    let s = search(v.clone(), "unserved").await;
    assert_eq!(hit_ids(&s), ["n2"], "{s}");
    assert_eq!(s["results"][0]["served"], "working");
    let s = search(v.clone(), "approved").await;
    assert_eq!(hit_ids(&s), ["n1"], "{s}");
    assert_eq!(s["results"][0]["served"], "published");
    assert_eq!(s["total"], 3, "one served node and two unserved: {s}");
    let e = search(env.editor.clone(), "successor").await;
    assert_eq!(hit_ids(&e), ["n1"]);
    without_grant(&env).await;
    let r = search(v, "unserved").await;
    assert!(hit_ids(&r).is_empty(), "a plain reader: {r}");
    assert_eq!(r["total"], 1);
}

/// `kb/history.*` on both surfaces: an unserved node's history, never a
/// served node's, nor the whole KB's chain. Kills deciding history per KB.
#[tokio::test]
async fn a_draft_reader_reads_the_history_of_an_unserved_node_only() {
    let env = estate().await;
    let v = env.viewer.clone();
    let https = crate::collab_handler::history_https_read;
    let caller = crate::collab_handler::Caller::keyed(Some(&v));
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let open = https("kb/history.list", &n("n2"), &env.store, caller)
        .await
        .unwrap()
        .unwrap();
    assert!(!open["versions"].as_array().unwrap().is_empty(), "{open}");
    let seq = open["versions"][0]["seq"].clone();
    let mut one = n("n2");
    one["seq"] = seq;
    https("kb/history.get", &one, &env.store, caller)
        .await
        .unwrap()
        .unwrap();
    for m in ["kb/history.list", "kb/history.verify"] {
        let r = https(m, &n("n1"), &env.store, caller).await.unwrap();
        assert!(refused(&r), "{m} n1: {r:?}");
    }
    let mut one = n("n1");
    one["seq"] = json!(1);
    let r = https("kb/history.get", &one, &env.store, caller)
        .await
        .unwrap();
    assert!(refused(&r), "{r:?}");
    let whole = https(
        "kb/history.verify",
        &json!({"kb_id": KB}),
        &env.store,
        caller,
    )
    .await
    .unwrap();
    assert!(refused(&whole), "the whole KB's chain holds n1: {whole:?}");
    let r = collab(&env, &v, "kb/history.list", n("n2")).await;
    assert!(r.get("error").is_none(), "{r}");
    let r = collab(&env, &v, "kb/history.list", n("n1")).await;
    assert_eq!(r["error"]["data"]["kind"], "published_view_only", "{r}");
    without_grant(&env).await;
    let r = https("kb/history.list", &n("n2"), &env.store, caller)
        .await
        .unwrap();
    assert!(refused(&r), "a plain reader: {r:?}");
}

/// Join and live sync: a draft reader is sent no CRDT, of the collection
/// (every node's working title) or of any node, and its deliveries close.
/// Kills a draft reader joined or synced as a member.
#[tokio::test]
async fn a_draft_reader_is_sent_no_document() {
    use crate::collab_handler::delivery_gate::DeliveryGate;
    let env = estate().await;
    let v = env.viewer.clone();
    let join = collab(&env, &v, "kb/join", json!({"kb_id": KB})).await;
    assert_eq!(join["result"]["published_view_only"], true, "{join}");
    assert_eq!(join["result"]["nodes"], json!([]));
    assert!(join["result"].get("collection_state").is_none());
    for doc in [
        format!("kbc:{KB}"),
        mae_sync::kb_node_doc_name(KB, "n1"),
        mae_sync::kb_node_doc_name(KB, "n2"),
    ] {
        let r = collab(&env, &v, "sync/full_state", json!({"doc": doc})).await;
        assert_eq!(
            r["error"]["data"]["kind"], "published_view_only",
            "{doc}: {r}"
        );
    }
    let mut gate = DeliveryGate::new(Some(&v), mae_sync::kb::Transport::Hub);
    assert_eq!(
        gate.refusal(&env.store, KB).await,
        Some("published_view_only")
    );
}

/// Blobs: the unserved node's attachment, never the one only the served
/// node's working copy references. Kills a draft reader given every blob.
#[tokio::test]
async fn a_draft_reader_fetches_an_unserved_nodes_blob_only() {
    let env = estate().await;
    let may = |who: String, sha: String| {
        let env = &env;
        async move {
            let caller = crate::collab_handler::Caller::keyed(Some(&who));
            crate::review::published::reader_may_fetch_blob(&env.store, KB, caller, &sha).await
        }
    };
    let v = env.viewer.clone();
    assert!(
        !may(v.clone(), successor_blob()).await,
        "the served node's draft"
    );
    assert!(may(v.clone(), open_blob()).await, "the unserved node's");
    assert!(!may(v.clone(), hex::encode([3u8; 32])).await, "no holder");
    assert!(may(env.editor.clone(), successor_blob()).await);
    without_grant(&env).await;
    assert!(!may(v, open_blob()).await, "a plain reader");
}

/// The review reads: the unserved node's status, revisions and requests; for
/// the served node only what a reader gets. Kills `Gated::reader` read per
/// KB at each of `status`, `revisions`, `get {revision}`, `pending`,
/// `by_code` and `my_pending`.
#[tokio::test]
async fn a_draft_reader_sees_review_state_of_unserved_nodes_only() {
    let env = estate().await;
    let v = env.viewer.clone();
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let st = call(&env, &v, "kb/review.status", n("n2")).await.unwrap();
    assert!(st["draft"].is_boolean(), "{st}");
    assert!(refused(&call(&env, &v, "kb/review.status", n("n1")).await));

    let revs = call(&env, &v, "kb/query.revisions", n("n1")).await.unwrap();
    let states: Vec<_> = revs["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["state"].clone())
        .collect();
    assert_eq!(states, [json!("in_force")], "{revs}");
    let all = call(&env, &env.editor, "kb/query.revisions", n("n1"))
        .await
        .unwrap();
    let successor = all["revisions"][1]["revision_id"].clone();
    assert_eq!(all["revisions"][1]["state"], "approved");
    let by_id = json!({"kb_id": KB, "revision": successor});
    assert_eq!(
        err_kind(call(&env, &v, "kb/query.get", by_id).await),
        "unknown_revision"
    );
    let open = call(&env, &v, "kb/query.revisions", n("n2")).await.unwrap();
    let open_rev = open["revisions"][0]["revision_id"].clone();
    assert_eq!(open["revisions"][0]["state"], "in_review", "{open}");
    let by_id = json!({"kb_id": KB, "revision": open_rev});
    let got = call(&env, &v, "kb/query.get", by_id).await.unwrap();
    assert_eq!(got["title"], OPEN);

    let pending = call(&env, &v, "kb/review.pending", json!({"kb_id": KB}))
        .await
        .unwrap();
    let named: Vec<_> = pending["requests"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|q| q["revisions"].as_array().unwrap().clone())
        .map(|r| r["node_id"].clone())
        .collect();
    assert_eq!(named, [json!("n2")], "{pending}");
    let mine = call(&env, &v, "kb/review.my_pending", json!({}))
        .await
        .unwrap();
    assert!(!shows_successor(&mine), "{mine}");

    let code = |c: &'static str| json!({"kb_id": KB, "code": c});
    let one = call(&env, &v, "kb/review.by_code", code("PRO-1"))
        .await
        .unwrap();
    assert_eq!(one["view"], "in_force");
    let two = call(&env, &v, "kb/review.by_code", code("PRO-2"))
        .await
        .unwrap();
    assert_eq!(
        (&two["view"], &two["title"]),
        (&json!("draft"), &json!(OPEN))
    );
    let e = json!({"kb_id": KB, "code": "PRO-1", "rev": 1});
    assert!(call(&env, &env.editor, "kb/review.by_code", e)
        .await
        .is_ok());
}

/// The derived reads stay closed to a draft reader as to any reader: each
/// reads every node's working copy. Kills a draft reader let through to them.
#[tokio::test]
async fn the_derived_reads_are_closed_to_a_draft_reader() {
    let env = estate().await;
    let v = env.viewer.clone();
    for m in [
        "kb/query.graph",
        "kb/query.links",
        "kb/query.titles",
        "kb/query.neighborhood",
        "kb/query.agenda",
        "kb/query.health",
        "kb/query.floor_model",
    ] {
        let r = call(&env, &v, m, json!({"kb_id": KB, "node_id": "n2"})).await;
        assert_eq!(err_kind(r), "published_view_only", "{m}");
    }
    let reg = json!({"kb_id": KB, "name": "Review", "node_count": 3});
    let r = collab(&env, &env.owner, "kb/register", reg).await;
    assert!(r.get("error").is_none(), "{r}");
    let list = collab(&env, &v, "kb/list", json!({})).await;
    let kb = list["result"]["kbs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kb_id"] == KB)
        .cloned()
        .unwrap();
    assert!(kb.get("node_count").is_none(), "{kb}");
}

/// `docs/verification/fixtures/review-api/draft_reader_view.json`: what a
/// draft reader receives on each surface (Amendment 9), for clients to build
/// against, recorded as `reader_view.json` records a reader's. Written with
/// `MAE_BLESS_FIXTURES`; compared whole.
#[tokio::test]
async fn the_draft_reader_view_fixture_is_what_the_daemon_answers() {
    use super::reader_view_tests::shape;
    let env = estate().await;
    let v = env.viewer.clone();
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let with = |id: &str, view: &str| json!({"kb_id": KB, "node_id": id, "view": view});
    let kept: &[&str] = &["title", "served", "published_view_only"];
    let collab_cases: Vec<(&str, &str, Value, &[&str])> = vec![
        (
            "kb/join",
            "kb/join",
            json!({"kb_id": KB}),
            &["published_view_only", "nodes"],
        ),
        (
            "sync/full_state (collection)",
            "sync/full_state",
            json!({"doc": format!("kbc:{KB}")}),
            &[],
        ),
        (
            "kb/node_fetch (node in force)",
            "kb/node_fetch",
            n("n1"),
            kept,
        ),
        (
            "kb/node_fetch (never approved)",
            "kb/node_fetch",
            n("n2"),
            kept,
        ),
        (
            "kb/history.list (node in force)",
            "kb/history.list",
            n("n1"),
            &[],
        ),
        (
            "kb/history.list (never approved)",
            "kb/history.list",
            n("n2"),
            &["node_id"],
        ),
    ];
    let other_cases: Vec<(&str, &str, Value, &[&str])> = vec![
        (
            "kb/query.get (node in force)",
            "kb/query.get",
            n("n1"),
            kept,
        ),
        (
            "kb/query.get (never approved)",
            "kb/query.get",
            n("n2"),
            kept,
        ),
        (
            "kb/query.get (node in force, view working)",
            "kb/query.get",
            with("n1", "working"),
            &[],
        ),
        (
            "kb/query.get (never approved, view published)",
            "kb/query.get",
            with("n2", "published"),
            &[],
        ),
        (
            "kb/query.resolve (never approved)",
            "kb/query.resolve",
            n("n2"),
            &["node_id", "anchor", "served"],
        ),
        (
            "kb/query.list",
            "kb/query.list",
            json!({"kb_id": KB}),
            &["view", "nodes"],
        ),
        (
            "kb/query.search",
            "kb/query.search",
            json!({"kb_id": KB, "query": "unserved"}),
            &["view", "total", "matched"],
        ),
        (
            "kb/query.graph",
            "kb/query.graph",
            json!({"kb_id": KB}),
            &[],
        ),
        (
            "kb/review.status (node in force)",
            "kb/review.status",
            n("n1"),
            &[],
        ),
        (
            "kb/review.status (never approved)",
            "kb/review.status",
            n("n2"),
            &["node_id", "draft"],
        ),
    ];
    let as_v =
        |r: Result<Value, McpError>| r.unwrap_or_else(|e| json!({"error": {"data": e.data}}));
    let mut cases = Vec::new();
    for (name, m, p, keep) in collab_cases {
        cases.push((name, shape(&collab(&env, &v, m, p).await, keep)));
    }
    for (name, m, p, keep) in other_cases {
        let mut got = shape(&as_v(call(&env, &v, m, p).await), keep);
        // A list's entries are recorded by id, title and mark only.
        if let Some(nodes) = got
            .get_mut("result")
            .and_then(|r| r.get_mut("nodes"))
            .and_then(Value::as_array_mut)
        {
            for e in nodes.iter_mut() {
                *e = json!({"id": e["id"], "title": e["title"], "served": e["served"]});
            }
        }
        cases.push((name, got));
    }
    let fixture = json!({
        "about": "What a draft reader (a member below editor whom the KB's draft_readers list names) of a KB with publication review on receives on each surface (ADR-113 Amendment 9). The KB holds n1 (in force as \"Approved n1\", with an approved successor and a newer working copy), n2 (never approved, in review) and n3 (never requested). A served node (one with a revision in force) is read as published; an unserved node as its working copy, read-only; each node-content reply says which in `served`. A result is recorded as its stable fields plus the list of its keys; a refusal as its kind and data. Generated by daemon/src/review/tests/draft_reader_node_tests.rs.",
        "cases": cases.into_iter().map(|(k, a)| json!({"case": k, "answer": a})).collect::<Vec<_>>(),
    });
    let path = format!(
        "{}/../docs/verification/fixtures/review-api/draft_reader_view.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
    let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

/// `kb/review.my_pending` for a draft reader who once edited a served node
/// (a former editor, now a viewer): the request for that node's successor,
/// which it authored, is not listed, since it would carry the successor's
/// title; a request for an unserved node it authored is. Kills listing a
/// served node's request to a draft reader.
#[tokio::test]
async fn a_draft_reader_who_authored_a_successor_is_not_shown_it() {
    let env = env().await;
    super::draft_reader_tests::bind_viewer(&env).await;
    policy(&env, json!({"draft_readers": [{"member": env.viewer}]})).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    // Written as the viewer, as when it still held the editor role.
    let viewer = env.viewer.clone();
    edit_with(&env.store, KB, "n1", &viewer, |d| d.set_title(SUCCESSOR)).await;
    edit_with(&env.store, KB, "n2", &viewer, |d| d.set_title(OPEN)).await;
    request(&env, &env.editor, &["n1"]).await.unwrap();
    request(&env, &env.editor, &["n2"]).await.unwrap();
    let mine = call(&env, &viewer, "kb/review.my_pending", json!({}))
        .await
        .unwrap();
    assert!(!shows_successor(&mine), "{mine}");
    assert!(
        mine.to_string().contains(OPEN),
        "its unserved draft: {mine}"
    );
}
