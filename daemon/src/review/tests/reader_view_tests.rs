//! ADR-113 Amendment 5: a reader of a review-enabled KB has the published view
//! only, on every surface. Each path runs a reader against an editor on one
//! KB that holds a published node with a newer draft (`n1`) and a node never
//! approved (`n2`); the same paths on a KB with review off change nothing.
//! The sweep calls every registered method as the reader and finds the
//! draft's text in no answer.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy};
use super::published_view_tests::{approved, into_force};
use super::*;
use crate::collab_handler::tests::{dispatch_as, test_broadcaster};

/// What only the working copy says.
const DRAFT: &str = "Draft text no reader sees";

/// The KB: `n1` published as "Approved n1", then edited to `DRAFT`; `n2`
/// never approved, also carrying `DRAFT`.
async fn estate() -> Env {
    let env = env().await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    retitle(&env, "n1", DRAFT).await;
    retitle(&env, "n2", DRAFT).await;
    // The draft frozen for review: a revision no reader may see.
    request(&env, &env.editor, &["n1"]).await.unwrap();
    env
}

/// A collab request as `who`.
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

fn kind_of(v: &Value) -> &str {
    v["error"]["data"]["kind"].as_str().unwrap_or("")
}

fn refused(v: &Value) -> bool {
    kind_of(v) == "published_view_only" && v["error"]["data"]["required"] == "editor"
}

fn shows_draft(v: &Value) -> bool {
    let text = v.to_string();
    text.contains(DRAFT) || text.contains(&mae_sync::encoding::update_to_base64(DRAFT.as_bytes()))
}

/// kb/join: the reader is admitted with its epoch but gets no document, not
/// even the collection (it lists unapproved titles); the editor gets both.
#[tokio::test]
async fn a_reader_joins_without_any_document() {
    let env = estate().await;
    let r = collab(&env, &env.viewer, "kb/join", json!({"kb_id": KB})).await;
    let res = &r["result"];
    assert_eq!(res["published_view_only"], true, "{r}");
    assert_eq!(res["review_enabled"], true);
    assert!(res.get("collection_state").is_none(), "{r}");
    assert_eq!(res["nodes"], json!([]));
    assert!(res["epoch"].is_u64(), "{r}");
    let e = collab(&env, &env.editor, "kb/join", json!({"kb_id": KB})).await;
    assert_eq!(e["result"]["published_view_only"], false, "{e}");
    assert!(e["result"]["collection_state"].is_string());
    assert!(!e["result"]["nodes"].as_array().unwrap().is_empty());
}

/// sync/* on the collection or a node: refused to the reader, served to the
/// editor.
#[tokio::test]
async fn a_reader_cannot_sync_a_kb_document() {
    let env = estate().await;
    let docs = [format!("kbc:{KB}"), mae_sync::kb_node_doc_name(KB, "n1")];
    for doc in &docs {
        for m in [
            "sync/full_state",
            "sync/state_vector",
            "sync/diff",
            "sync/resync",
        ] {
            let r = collab(
                &env,
                &env.viewer,
                m,
                json!({"doc": doc, "state_vector": ""}),
            )
            .await;
            assert!(refused(&r), "{m} {doc}: {r}");
            // A `kb_id` naming another KB beside the document changes nothing:
            // the document's KB decides.
            let other = json!({"doc": doc, "kb_id": "kb-other", "state_vector": ""});
            let r = collab(&env, &env.viewer, m, other).await;
            assert!(refused(&r), "{m} {doc} with another kb_id: {r}");
        }
    }
    // The editor syncs the collection (a node document is `kb/node_fetch`'s
    // for every role).
    let e = collab(
        &env,
        &env.editor,
        "sync/full_state",
        json!({"doc": docs[0]}),
    )
    .await;
    assert!(e.get("error").is_none(), "{e}");
}

/// kb/node_fetch: the reader gets the published revision and no document; a
/// node never approved answers exactly as a missing one.
#[tokio::test]
async fn a_reader_fetches_the_published_revision_only() {
    let env = estate().await;
    let f = |n: &str| json!({"kb_id": KB, "node_id": n});
    let r = collab(&env, &env.viewer, "kb/node_fetch", f("n1")).await;
    assert_eq!(r["result"]["title"], "Approved n1", "{r}");
    assert_eq!(r["result"]["published_view_only"], true);
    assert!(
        r["result"].get("state").is_none() && !shows_draft(&r),
        "{r}"
    );
    let never = collab(&env, &env.viewer, "kb/node_fetch", f("n2")).await;
    let missing = collab(&env, &env.viewer, "kb/node_fetch", f("n-none")).await;
    assert_eq!(kind_of(&never), "node_not_in_kb", "{never}");
    // The same answer, apart from echoing the caller's own node id.
    let msg = |v: &Value, n: &str| v["error"]["message"].as_str().unwrap().replace(n, "<id>");
    assert_eq!(msg(&never, "n2"), msg(&missing, "n-none"));
    assert_eq!(kind_of(&missing), kind_of(&never));
    let e = collab(&env, &env.editor, "kb/node_fetch", f("n1")).await;
    assert!(e["result"]["state"].is_string(), "{e}");
}

/// kb/history.*: refused to the reader for every node alike.
#[tokio::test]
async fn a_reader_is_refused_history() {
    let env = estate().await;
    for n in ["n1", "n2", "n-none"] {
        let r = collab(
            &env,
            &env.viewer,
            "kb/history.list",
            json!({"kb_id": KB, "node_id": n}),
        )
        .await;
        assert!(refused(&r), "{n}: {r}");
    }
    let e = collab(
        &env,
        &env.editor,
        "kb/history.list",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert!(e.get("error").is_none(), "{e}");
}

/// kb/query.*: published by default, the working view refused, derived
/// queries refused; revisions are published ones only.
#[tokio::test]
async fn a_reader_queries_the_published_view_only() {
    let env = estate().await;
    let q = |m: &'static str, p: Value| call(&env, &env.viewer, m, p);
    let get = q("kb/query.get", json!({"kb_id": KB, "node_id": "n1"}))
        .await
        .unwrap();
    assert_eq!(get["title"], "Approved n1");
    let working = q(
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1", "view": "working"}),
    )
    .await;
    assert_eq!(err_kind(working), "published_view_only");
    for (m, extra) in [
        ("kb/query.list", json!({})),
        ("kb/query.search", json!({"query": "x"})),
    ] {
        let mut p = json!({"kb_id": KB, "view": "working"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(err_kind(q(m, p).await), "published_view_only", "{m}");
    }
    let list = q("kb/query.list", json!({"kb_id": KB})).await.unwrap();
    let ids: Vec<_> = list["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].clone())
        .collect();
    assert_eq!(ids, [json!("n1")], "{list}");
    for m in [
        "kb/query.graph",
        "kb/query.links",
        "kb/query.titles",
        "kb/query.neighborhood",
        "kb/query.agenda",
        "kb/query.health",
        // ADR-121 T11b: the map waits on a published derivation too.
        "kb/query.floor_model",
    ] {
        let r = q(m, json!({"kb_id": KB, "node_id": "n1", "query": "Draft"})).await;
        assert_eq!(err_kind(r), "published_view_only", "{m}");
    }
    let revs = q("kb/query.revisions", json!({"kb_id": KB, "node_id": "n1"}))
        .await
        .unwrap();
    assert!(
        revs["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["state"] == "in_force"),
        "{revs}"
    );
    let n2 = q("kb/query.revisions", json!({"kb_id": KB, "node_id": "n2"})).await;
    assert_eq!(err_kind(n2), "node_not_in_kb");
    let e = call(
        &env,
        &env.editor,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert_eq!(e.unwrap()["title"], DRAFT);
}

/// kb/review.status and pending: refused to a reader who acts on nothing; a
/// reader who is an approver gets status without the working copy's fields.
#[tokio::test]
async fn review_reads_serve_a_reader_only_as_a_performer() {
    let env = estate().await;
    let p = json!({"kb_id": KB, "node_id": "n1"});
    assert_eq!(
        err_kind(call(&env, &env.viewer, "kb/review.status", p.clone()).await),
        "published_view_only"
    );
    let pending = call(&env, &env.viewer, "kb/review.pending", json!({"kb_id": KB})).await;
    assert_eq!(err_kind(pending), "published_view_only");
    let s = as_(&env, &approver(&env), "kb/review.status", p.clone())
        .await
        .unwrap();
    assert!(
        s.get("draft").is_none() && s.get("working_version").is_none(),
        "{s}"
    );
    assert!(as_(
        &env,
        &approver(&env),
        "kb/review.pending",
        json!({"kb_id": KB})
    )
    .await
    .is_ok());
    let e = call(&env, &env.editor, "kb/review.status", p)
        .await
        .unwrap();
    assert!(
        e["draft"].is_boolean(),
        "the editor sees the working copy's fields: {e}"
    );
}

/// On a KB with review off, the viewer is no reader: nothing changes.
#[tokio::test]
async fn without_review_nothing_changes() {
    let env = env().await;
    retitle(&env, "n1", DRAFT).await;
    let j = collab(&env, &env.viewer, "kb/join", json!({"kb_id": KB})).await;
    assert_eq!(j["result"]["published_view_only"], false, "{j}");
    assert_eq!(j["result"]["review_enabled"], false);
    assert!(j["result"]["collection_state"].is_string());
    let g = call(
        &env,
        &env.viewer,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert_eq!(g.unwrap()["title"], DRAFT);
    let h = collab(
        &env,
        &env.viewer,
        "kb/history.list",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert!(h.get("error").is_none(), "{h}");
}

/// Every method a reader can name, on every surface: no answer carries the
/// draft. The collab methods each have a declaration (deny by default).
#[tokio::test]
async fn no_method_shows_a_reader_the_draft() {
    let env = estate().await;
    let params = json!({"kb_id": KB, "node_id": "n1", "doc": mae_sync::kb_node_doc_name(KB, "n1"),
        "query": "Draft", "revision": "x"});
    for m in COLLAB_METHODS {
        assert!(
            crate::collab_handler::published_view::declaration(m).is_some(),
            "{m} undeclared"
        );
        let r = collab(&env, &env.viewer, m, params.clone()).await;
        assert!(!shows_draft(&r), "{m}: {r}");
    }
    for m in kb_query::METHODS.iter().chain(crate::review::METHODS) {
        let r = call(&env, &env.viewer, m, params.clone()).await;
        let v = r.unwrap_or_else(|e| json!({"error": e.message}));
        assert!(!shows_draft(&v), "{m}: {v}");
    }
}

/// Every method the collab dispatcher routes, by name.
pub(super) const COLLAB_METHODS: &[&str] = &[
    "sync/state_vector",
    "sync/update",
    "sync/awareness",
    "sync/full_state",
    "sync/diff",
    "sync/resync",
    "sync/share",
    "docs/list",
    "docs/content",
    "docs/stats",
    "docs/metadata",
    "docs/save_intent",
    "docs/save_committed",
    "docs/delete",
    "kb/register",
    "kb/list",
    "kb/unregister",
    "kb/share",
    "kb/join",
    "kb/node_fetch",
    "kb/node_update",
    "kb/history.checkpoint",
    "kb/history.list",
    "kb/history.get",
    "kb/history.diff",
    "kb/history.verify",
    "kb/history.rollback",
    "kb/collection_op",
    "kb/claim_lease",
    "kb/fetch_artifact",
    "kb/add_member",
    "kb/remove_member",
    "kb/collection_node_add",
    "kb/collection_node_remove",
    "kb/set_policy",
    "kb/block_principal",
    "kb/unblock_principal",
    "kb/blocklist",
    "kb/set_governance",
    "kb/rename",
    "kb/revoke",
    "kb/list_pending",
    "kb/approve_member",
    "kb/leave",
    "kb/query.capabilities",
    "kb/query.get",
    "kb/query.resolve",
    "kb/query.list",
    "kb/query.search",
    "kb/query.graph",
    "kb/query.floor_model",
    "kb/query.my_wrapped_key",
    "kb/query.self_token",
];

/// kb/query.get {revision}: a reader gets a published revision, and a
/// revision in review answers as an unknown one; the editor gets either.
#[tokio::test]
async fn a_reader_gets_only_published_revisions_by_id() {
    let env = estate().await;
    let published = call(
        &env,
        &env.viewer,
        "kb/query.revisions",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await
    .unwrap()["revisions"][0]["revision_id"]
        .clone();
    let in_review =
        request(&env, &env.editor, &["n2"]).await.unwrap()["revisions"][0]["revision_id"].clone();
    let by_id = |who: &str, rev: &Value| {
        let who = who.to_string();
        let rev = rev.clone();
        let env = &env;
        async move {
            call(
                env,
                &who,
                "kb/query.get",
                json!({"kb_id": KB, "revision": rev}),
            )
            .await
        }
    };
    assert!(by_id(&env.viewer, &published).await.is_ok());
    assert_eq!(
        err_kind(by_id(&env.viewer, &in_review).await),
        "unknown_revision"
    );
    let none = json!("rev-that-does-not-exist");
    assert_eq!(
        err_kind(by_id(&env.viewer, &none).await),
        "unknown_revision"
    );
    assert!(by_id(&env.editor, &in_review).await.is_ok());
}

/// Blobs: a reader may fetch a blob a published revision references, and no
/// other; the editor may fetch any.
#[tokio::test]
async fn a_reader_fetches_only_published_blobs() {
    use mae_sync::kb::AttachmentRef;
    let env = env().await;
    policy(&env, json!({})).await;
    let (shown, drafted) = (hex::encode([7u8; 32]), hex::encode([8u8; 32]));
    let pic = AttachmentRef::new(shown.clone(), 10, "image/png").unwrap();
    let editor = env.editor.clone();
    edit_with(&env.store, KB, "n1", &editor, |d| {
        d.set_attachment("fig.png", &pic).unwrap()
    })
    .await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    let draft = AttachmentRef::new(drafted.clone(), 10, "image/png").unwrap();
    edit_with(&env.store, KB, "n1", &editor, |d| {
        d.set_attachment("new.png", &draft).unwrap()
    })
    .await;
    let may = crate::review::published::reader_may_fetch_blob;
    assert!(
        may(
            &env.store,
            KB,
            crate::collab_handler::Caller::keyed(Some(&env.viewer)),
            &shown
        )
        .await,
        "a published revision references it"
    );
    assert!(
        !may(
            &env.store,
            KB,
            crate::collab_handler::Caller::keyed(Some(&env.viewer)),
            &drafted
        )
        .await,
        "only the draft does"
    );
    assert!(
        may(
            &env.store,
            KB,
            crate::collab_handler::Caller::keyed(Some(&env.editor)),
            &drafted
        )
        .await
    );
    // Published later (a new review event): the cache is decided again.
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    assert!(
        may(
            &env.store,
            KB,
            crate::collab_handler::Caller::keyed(Some(&env.viewer)),
            &drafted
        )
        .await,
        "now a published revision references it"
    );
}

/// A non-member is no reader: on a review-enabled KB it gets the refusal any
/// non-member gets, never `published_view_only`, which would tell it the KB
/// has review on.
#[tokio::test]
async fn a_stranger_is_refused_as_a_non_member_not_as_a_reader() {
    let env = estate().await;
    for (m, p) in [
        ("kb/node_fetch", json!({"kb_id": KB, "node_id": "n1"})),
        ("kb/history.list", json!({"kb_id": KB, "node_id": "n1"})),
        ("sync/full_state", json!({"doc": format!("kbc:{KB}")})),
        ("kb/query.search", json!({"kb_id": KB, "query": "x"})),
    ] {
        let r = collab(&env, &env.stranger, m, p).await;
        assert!(
            !refused(&r),
            "{m}: a stranger told the KB has review on: {r}"
        );
        assert!(r.get("error").is_some(), "{m}: {r}");
    }
    let g = call(
        &env,
        &env.stranger,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert_eq!(err_kind(g), "not_member");
}

/// An answer as the fixture records it: a refusal's kind and data, or the
/// result's stable fields (`keep`), never a fingerprint, time or hash.
pub(super) fn shape(v: &Value, keep: &[&str]) -> Value {
    if let Some(e) = v.get("error") {
        return json!({"error": {"kind": e["data"]["kind"], "data": e["data"]}});
    }
    let r = v.get("result").unwrap_or(v);
    let mut out = serde_json::Map::new();
    for k in keep {
        out.insert((*k).to_string(), r.get(*k).cloned().unwrap_or(Value::Null));
    }
    let mut keys: Vec<&String> = r
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    keys.sort();
    out.insert("fields".into(), json!(keys));
    json!({"result": out})
}

/// `docs/verification/fixtures/review-api/reader_view.json`: what a reader of
/// a review-enabled KB receives on each surface (ADR-113 Amendment 5), for
/// clients to build against. Written with `MAE_BLESS_FIXTURES`; compared whole.
/// A case: its name, method, params and the result fields to keep.
type Case = (&'static str, &'static str, Value, &'static [&'static str]);

/// The fixture's cases: each surface's answer to the reader, as `shape` keeps it.
async fn reader_cases(env: &Env) -> Vec<(&'static str, Value)> {
    let v = &env.viewer;
    let n = |id: &str| json!({"kb_id": KB, "node_id": id});
    let rq = request(env, &env.editor, &["n3"]).await.unwrap();
    let in_review = rq["revisions"][0]["revision_id"].clone();
    let collab_cases: Vec<Case> = vec![
        (
            "kb/join",
            "kb/join",
            json!({"kb_id": KB}),
            &["published_view_only", "review_enabled", "nodes"],
        ),
        (
            "sync/full_state (collection)",
            "sync/full_state",
            json!({"doc": format!("kbc:{KB}")}),
            &[],
        ),
        (
            "kb/node_fetch (published node)",
            "kb/node_fetch",
            n("n1"),
            &["title", "published_view_only"],
        ),
        (
            "kb/node_fetch (never approved)",
            "kb/node_fetch",
            n("n2"),
            &[],
        ),
        ("kb/history.list", "kb/history.list", n("n1"), &[]),
    ];
    let other_cases: Vec<Case> = vec![
        ("kb/query.get", "kb/query.get", n("n1"), &["title"]),
        (
            "kb/query.get (view working)",
            "kb/query.get",
            json!({"kb_id": KB, "node_id": "n1", "view": "working"}),
            &[],
        ),
        (
            "kb/query.get (revision in review)",
            "kb/query.get",
            json!({"kb_id": KB, "revision": in_review}),
            &[],
        ),
        ("kb/query.list", "kb/query.list", json!({"kb_id": KB}), &[]),
        (
            "kb/query.search",
            "kb/query.search",
            json!({"kb_id": KB, "query": "x"}),
            &["view", "total", "scanned"],
        ),
        (
            "kb/review.status (not a performer)",
            "kb/review.status",
            n("n1"),
            &[],
        ),
        (
            "kb/review.in_force",
            "kb/review.in_force",
            json!({"kb_id": KB}),
            &[],
        ),
    ];
    let as_v =
        |r: Result<Value, McpError>| r.unwrap_or_else(|e| json!({"error": {"data": e.data}}));
    let mut out = Vec::new();
    for (name, m, p, keep) in collab_cases {
        out.push((name, shape(&collab(env, v, m, p).await, keep)));
    }
    for (name, m, p, keep) in other_cases {
        out.push((name, shape(&as_v(call(env, v, m, p).await), keep)));
    }
    let s = as_(env, &approver(env), "kb/review.status", n("n1")).await;
    out.push(("kb/review.status (an approver)", shape(&as_v(s), &[])));
    out
}

#[tokio::test]
async fn the_reader_view_fixture_is_what_the_daemon_answers() {
    let env = estate().await;
    let mut cases = reader_cases(&env).await;
    let doc = format!("kbc:{KB}");
    let notice = crate::collab_handler::governor::doc_closed(&doc, "published_view_only");
    cases.push(("session/doc_closed (delivery to a reader)", notice));
    let fixture = json!({
        "about": "What a reader (a member below editor) of a KB with publication review on receives on each surface (ADR-113 Amendment 5). The KB holds n1 (published as \"Approved n1\", with a newer draft and a revision in review), n2 (never approved) and n3 (in review). A result is recorded as its stable fields plus the list of its keys; a refusal as its kind and data. Generated by daemon/src/review/tests/reader_view_tests.rs.",
        "cases": cases.into_iter().map(|(k, a)| json!({"case": k, "answer": a})).collect::<Vec<_>>(),
    });
    let path = format!(
        "{}/../docs/verification/fixtures/review-api/reader_view.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

/// `kb/list` gives a reader no node count (it counts unapproved nodes);
/// `capabilities` says search is on for both, the reader's being the
/// published view's (`published_search_tests`).
#[tokio::test]
async fn a_readers_kb_metadata_carries_no_draft_count() {
    let env = estate().await;
    let reg = json!({"kb_id": KB, "name": "Review", "node_count": 3});
    let r = collab(&env, &env.owner, "kb/register", reg).await;
    assert!(r.get("error").is_none(), "{r}");
    let entry = |v: &Value| {
        let kbs = v["result"]["kbs"].as_array().unwrap();
        kbs.iter().find(|k| k["kb_id"] == KB).cloned().unwrap()
    };
    let reader = entry(&collab(&env, &env.viewer, "kb/list", json!({})).await);
    assert!(reader.get("node_count").is_none(), "{reader}");
    let editor = entry(&collab(&env, &env.editor, "kb/list", json!({})).await);
    assert_eq!(editor["node_count"], 3, "{editor}");
    let caps = json!({"kb_id": KB});
    let c = call(&env, &env.viewer, "kb/query.capabilities", caps.clone())
        .await
        .unwrap();
    assert_eq!(c["searchable"], true);
    let c = call(&env, &env.editor, "kb/query.capabilities", caps)
        .await
        .unwrap();
    assert_eq!(c["searchable"], true);
}

/// A member the KB does not admit over this transport (the KB is hub-only;
/// this is a mesh session) is no reader: its sync is refused as the transport
/// is, never as `published_view_only`, which would tell it review is on.
#[tokio::test]
async fn a_member_the_kb_does_not_admit_is_refused_as_such_not_as_a_reader() {
    let env = estate().await;
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "sync/full_state",
        "params": {"doc": format!("kbc:{KB}")}});
    let session = (
        Some(env.viewer.as_str()),
        None,
        mae_sync::kb::Transport::P2p,
    );
    let r = crate::collab_handler::tests::dispatch_session(
        &env.store,
        &test_broadcaster(),
        session,
        msg,
        &mut HashSet::new(),
    )
    .await;
    let r = serde_json::to_value(&r).unwrap();
    assert!(r.get("error").is_some(), "{r}");
    assert!(
        !refused(&r),
        "a mesh session told the KB has review on: {r}"
    );
}

/// kb/fetch_artifact reads its `kb_id`: a `doc` from another KB beside it
/// changes nothing, the reader is refused for the KB it names.
#[tokio::test]
async fn a_reader_cannot_fetch_an_artifact_by_naming_another_kbs_document() {
    let env = estate().await;
    let p = json!({"kb_id": KB, "doc": "kbc:kb-other", "content_hash": "00", "model": "m", "chunk_version": 1});
    let r = collab(&env, &env.viewer, "kb/fetch_artifact", p).await;
    assert!(refused(&r), "{r}");
}

/// #1111 review item 2: a review-enabled KB whose collection carries the E2E
/// flag alone (no anchor to check an owner's signature, or a flag written
/// before the signed-switch check) is not E2E for the published view: its
/// viewer is still a reader, joins with no document and cannot sync one,
/// while the editor joins in full.
#[tokio::test]
async fn a_flag_only_e2e_kb_still_shows_its_reader_the_published_view_only() {
    let env = env().await;
    policy(&env, json!({})).await;
    let name = format!("kbc:{KB}");
    let mut coll =
        KbCollectionDoc::from_bytes(&env.store.encode_state(&name).await.unwrap()).unwrap();
    let flip = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    env.store
        .apply_update(&name, &flip, None, Attribution::Principal("x"))
        .await
        .expect("no anchor: the flag is not refused");
    assert!(env.store.collection_is_e2e(KB, &coll).await);

    let r = collab(&env, &env.viewer, "kb/join", json!({"kb_id": KB})).await;
    assert_eq!(r["result"]["published_view_only"], true, "{r}");
    assert!(r["result"].get("collection_state").is_none(), "{r}");
    let node = mae_sync::kb_node_doc_name(KB, "n1");
    let r = collab(&env, &env.viewer, "sync/full_state", json!({"doc": node})).await;
    assert!(refused(&r), "{r}");
    let e = collab(&env, &env.editor, "kb/join", json!({"kb_id": KB})).await;
    assert_eq!(e["result"]["published_view_only"], false, "{e}");
}
