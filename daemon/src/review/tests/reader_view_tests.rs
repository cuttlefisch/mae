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
    let list = q("kb/query.list", json!({"kb_id": KB})).await.unwrap();
    let ids: Vec<_> = list["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].clone())
        .collect();
    assert_eq!(ids, [json!("n1")], "{list}");
    for m in [
        "kb/query.search",
        "kb/query.graph",
        "kb/query.links",
        "kb/query.titles",
        "kb/query.neighborhood",
        "kb/query.agenda",
        "kb/query.health",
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
const COLLAB_METHODS: &[&str] = &[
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
    "kb/revoke",
    "kb/list_pending",
    "kb/approve_member",
    "kb/leave",
    "kb/query.capabilities",
    "kb/query.get",
    "kb/query.list",
    "kb/query.search",
    "kb/query.graph",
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
        may(&env.store, KB, &env.viewer, &shown).await,
        "a published revision references it"
    );
    assert!(
        !may(&env.store, KB, &env.viewer, &drafted).await,
        "only the draft does"
    );
    assert!(may(&env.store, KB, &env.editor, &drafted).await);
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
