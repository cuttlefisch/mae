//! ADR-125 B1 through real traffic: a delete sends a node to the bin on every
//! write path, a binned node is not edited, and only the owner (any time) or
//! the deleter (inside the undo window) brings it back, on every path that
//! re-lists it. A KB owned by alice, bob and carol editors, erin a viewer,
//! dave no member (`shared_kb`).

use std::sync::atomic::{AtomicU64, Ordering};

use super::collab_handler_history_tests::{error_kind, shared_kb_clocked, Env, KB};
use super::*;
use crate::doc_editors::{Attribution, InternalWriter};
use crate::storage::StorageError;
use mae_mcp::protocol::McpError;

/// Daemon seconds the test moves (the store's clock is in ms).
pub(super) struct Clock(Arc<AtomicU64>);

impl Clock {
    pub(super) fn set(&self, secs: u64) {
        self.0.store(secs * 1000, Ordering::SeqCst);
    }
}

pub(super) const T0: u64 = 1_765_100_000;

pub(super) async fn bin_kb() -> (Env, Clock) {
    let secs = Arc::new(AtomicU64::new(T0 * 1000));
    let c = Arc::clone(&secs);
    let mut env = shared_kb_clocked(Some(Arc::new(move || c.load(Ordering::SeqCst)))).await;
    let msg = kb_member_msg("kb/add_member", KB, &fp("erin"), Some("viewer"));
    let r = as_(&mut env, "alice", msg).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    for n in ["a", "b", "c"] {
        let r = node_op(&mut env, "alice", "kb/collection_node_add", n).await;
        assert!(r.error.is_none(), "{:?}", r.error);
    }
    (env, Clock(secs))
}

pub(super) async fn as_(env: &mut Env, who: &str, msg: serde_json::Value) -> JsonRpcResponse {
    let p = fp(who);
    dispatch_as(&env.store, &env.bc, Some(who), Some(&p), msg, &mut env.docs).await
}

pub(super) async fn node_op(env: &mut Env, who: &str, method: &str, node: &str) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,
        "params":{"kb_id":KB,"node_id":node,"title":format!("T-{node}")}});
    as_(env, who, msg).await
}

async fn bin_list(env: &mut Env, who: &str, params: serde_json::Value) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/bin.list","params":params});
    as_(env, who, msg).await
}

pub(super) async fn listed(env: &Env) -> Vec<String> {
    let state = env.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    let c = KbCollectionDoc::from_bytes(&state).unwrap();
    c.list_nodes().into_iter().map(|(id, _)| id).collect()
}

pub(super) fn ok(r: &JsonRpcResponse) -> &serde_json::Value {
    r.result.as_ref().unwrap_or_else(|| panic!("{:?}", r.error))
}

/// The collection as stored with `edit` applied: what a raw sync would send.
pub(super) async fn raw(env: &Env, edit: impl FnOnce(&mut KbCollectionDoc)) -> Vec<u8> {
    let state = env.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
    edit(&mut c);
    c.encode_state()
}

/// `who`'s retitle of `node` as a client sends it (its client id, epoch 0),
/// by `method`: the hub's `kb/node_update` or a raw `sync/update`.
pub(super) async fn retitle(env: &mut Env, who: &str, node: &str, method: &str) -> JsonRpcResponse {
    let cid = mae_sync::kb::derive_kb_client_id(&fp(who), 0);
    let name = mae_sync::kb_node_doc_name(KB, node);
    let state = env.store.encode_state(&name).await.unwrap();
    let mut doc = mae_sync::kb::KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let update = update_to_base64(&doc.set_title("edited"));
    let params = match method {
        "kb/node_update" => serde_json::json!({"kb_id":KB,"node_id":node,"update":update}),
        _ => serde_json::json!({"doc":name,"kb_id":KB,"update":update}),
    };
    as_(
        env,
        who,
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
    )
    .await
}

/// A `kb/query.*` read as `who`. They are served on the OAuth listener, through
/// this dispatcher, not on /ws.
async fn query(
    env: &Env,
    who: &str,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, McpError> {
    let p = fp(who);
    let limits = crate::kb_query::KbQueryLimits::default();
    crate::kb_query::dispatch(method, params, &env.store, Caller::keyed(Some(&p)), limits).await
}

/// A node whose body links to `to`.
async fn link(env: &Env, from: &str, to: &str) {
    let doc =
        mae_sync::kb::KbNodeDoc::new_created_at(from, from, &format!("see [[id:{to}]]"), &[], 1);
    let name = mae_sync::kb_node_doc_name(KB, from);
    let by = Attribution::Principal("alice");
    env.store
        .share_doc(&name, &doc.encode_state(), by)
        .await
        .unwrap();
}

/// The hub's delete bins the node with the fixture's fields, counted links
/// included, and its row holds who and when; the undo window is the policy's.
/// Kills: no row, a row stamped with the session instead of the clock, a
/// link count from the wrong direction, an `undo_until` not from the row.
#[tokio::test]
async fn a_hub_delete_bins_the_node_with_its_links_and_undo_window() {
    let (mut env, clock) = bin_kb().await;
    link(&env, "a", "b").await;
    link(&env, "c", "b").await;
    clock.set(T0 + 7);
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "b").await;
    let v = ok(&r);
    assert_eq!(v["binned"], true);
    assert_eq!(v["incoming_links"], 2, "a and c link to b");
    assert_eq!(v["undo_until"], T0 + 7 + 600);
    assert!(!listed(&env).await.contains(&"b".to_string()));
    let rows = env.store.bin_rows(KB, &["b".to_string()]).await.unwrap();
    let row = &rows[0];
    assert_eq!(
        (row.deleted_by.as_str(), row.deleted_at),
        (fp("bob").as_str(), T0 + 7)
    );
    assert_eq!((row.title.as_str(), row.incoming_links), ("T-b", Some(2)));
    // a node nobody links to counts 0, not unknown
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "a").await;
    assert_eq!(ok(&r)["incoming_links"], 0);
    // removing a node that is not listed bins nothing
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "zz").await;
    assert_eq!(ok(&r)["binned"], false);
    assert!(env
        .store
        .bin_rows(KB, &["zz".to_string()])
        .await
        .unwrap()
        .is_empty());
}

/// D4: the deleter undoes through the last second of its window and not one
/// after; another editor never restores; the owner restores any time. Each
/// refusal leaves the node unlisted and its row in place. Kills: an
/// off-by-one at the window's end, a rule that lets any editor restore, one
/// that stops the owner, and a refusal that half-applies.
#[tokio::test]
async fn only_the_owner_or_the_deleter_inside_the_window_restores() {
    let (mut env, clock) = bin_kb().await;
    clock.set(T0);
    ok(&node_op(&mut env, "bob", "kb/collection_node_remove", "a").await);

    let r = node_op(&mut env, "carol", "kb/collection_node_add", "a").await;
    assert_eq!(error_kind(&r), "in_bin", "another editor");
    let data = r.error.as_ref().unwrap().data.as_ref().unwrap();
    assert_eq!(
        (data["deleted_at"].as_u64(), data["undo_until"].as_u64()),
        (Some(T0), Some(T0 + 600))
    );
    assert!(!listed(&env).await.contains(&"a".to_string()));

    clock.set(T0 + 600);
    let r = node_op(&mut env, "bob", "kb/collection_node_add", "a").await;
    assert_eq!(ok(&r)["restored"], true, "the last second of the window");
    assert!(listed(&env).await.contains(&"a".to_string()));
    assert!(env
        .store
        .bin_rows(KB, &["a".to_string()])
        .await
        .unwrap()
        .is_empty());

    // deleted again: a new row, a new window
    clock.set(T0 + 1_000);
    ok(&node_op(&mut env, "bob", "kb/collection_node_remove", "a").await);
    clock.set(T0 + 1_601);
    let r = node_op(&mut env, "bob", "kb/collection_node_add", "a").await;
    assert_eq!(error_kind(&r), "in_bin", "one second after the window");
    assert_eq!(
        env.store
            .bin_rows(KB, &["a".to_string()])
            .await
            .unwrap()
            .len(),
        1
    );

    clock.set(T0 + 86_400 * 40);
    let r = node_op(&mut env, "alice", "kb/collection_node_add", "a").await;
    assert_eq!(ok(&r)["restored"], true, "the owner, long after");
    // an add of a node that was never binned is no restore
    let r = node_op(&mut env, "carol", "kb/collection_node_add", "new").await;
    assert_eq!(ok(&r)["restored"], false);
}

/// The rule is in the write itself: a raw collection update, a mesh peer's
/// update, and a whole-state share or restore that re-list a binned node are
/// each refused whole for a non-owner, and a raw delete is binned. The daemon
/// itself is not subject. Kills: a rule on the handler only, one on
/// `apply_update` but not on a replace, and a raw delete left unbinned.
#[tokio::test]
async fn every_write_path_bins_and_keeps_the_restore_rule() {
    let (env, clock) = bin_kb().await;
    clock.set(T0);
    let kbc = format!("kbc:{KB}");
    let bob = fp("bob");
    let removed = raw(&env, |c| {
        let _ = c.remove_node("a");
    })
    .await;
    env.store
        .apply_update(&kbc, &removed, None, Attribution::Principal(&bob))
        .await
        .unwrap();
    let rows = env.store.bin_rows(KB, &["a".to_string()]).await.unwrap();
    assert_eq!(
        (rows[0].deleted_by.as_str(), rows[0].incoming_links),
        (bob.as_str(), None)
    );

    let carol = fp("carol");
    let readd = || async {
        raw(&env, |c| {
            let _ = c.add_node("a", "T-a");
        })
        .await
    };
    let peer = Attribution::MeshPeer("peer-daemon");
    let principal = Attribution::Principal(&carol);
    let results = [
        env.store
            .apply_update(&kbc, &readd().await, None, principal)
            .await,
        env.store
            .apply_update(&kbc, &readd().await, None, peer)
            .await,
        env.store.share_doc(&kbc, &readd().await, principal).await,
        env.store.restore_doc(&kbc, &readd().await, principal).await,
    ];
    for (i, r) in results.into_iter().enumerate() {
        match r {
            Err(StorageError::InBin { node_id, .. }) => assert_eq!(node_id, "a", "path {i}"),
            other => panic!("path {i}: {other:?}"),
        }
        assert!(!listed(&env).await.contains(&"a".to_string()), "path {i}");
    }
    let internal = Attribution::Internal(InternalWriter::CollectionMigration);
    env.store
        .apply_update(&kbc, &readd().await, None, internal)
        .await
        .unwrap();
    assert!(listed(&env).await.contains(&"a".to_string()));
    assert!(env
        .store
        .bin_rows(KB, &["a".to_string()])
        .await
        .unwrap()
        .is_empty());
}

/// D3: a binned node's document is not written by a member, on the hub's
/// update or a raw one, until it is restored; the daemon's own migration
/// still is. Reads answer it as a node the KB does not list. Kills: an edit
/// refusal on one path only, and one that also stops migrations.
#[tokio::test]
async fn a_binned_node_is_not_edited_until_it_is_restored() {
    let (mut env, clock) = bin_kb().await;
    // every listed node has a document, as a query's anchor lookup needs
    link(&env, "a", "b").await;
    link(&env, "b", "c").await;
    link(&env, "c", "b").await;
    clock.set(T0 + 3);
    ok(&node_op(&mut env, "alice", "kb/collection_node_remove", "a").await);
    let name = mae_sync::kb_node_doc_name(KB, "a");
    for method in ["kb/node_update", "sync/update"] {
        let r = retitle(&mut env, "alice", "a", method).await;
        assert_eq!(error_kind(&r), "in_bin", "{method}");
        let data = r.error.as_ref().unwrap().data.as_ref().unwrap();
        assert_eq!(data["deleted_at"], T0 + 3);
        assert!(
            data.get("undo_until").is_none(),
            "an edit is not told about undo"
        );
    }
    let get = serde_json::json!({"kb_id":KB,"node_id":"a"});
    let e = query(&env, "alice", "kb/query.get", &get)
        .await
        .unwrap_err();
    assert_eq!(e.data.as_ref().unwrap()["kind"], "node_not_in_kb", "{e:?}");

    let migration = Attribution::Internal(InternalWriter::DocAddressMigration);
    let before = env.store.encode_state(&name).await.unwrap();
    // a migration's write lands (its own state again: a no-op update, but one
    // the refusal would have stopped before looking at it)
    env.store
        .apply_update(&name, &before, None, migration)
        .await
        .unwrap();

    ok(&node_op(&mut env, "alice", "kb/collection_node_add", "a").await);
    let v = query(&env, "alice", "kb/query.get", &get).await.unwrap();
    assert_eq!(v["node_id"], "a", "listed and readable again");
    let r = retitle(&mut env, "alice", "a", "kb/node_update").await;
    assert!(r.error.is_none(), "edited after the restore: {:?}", r.error);
}

/// D4's end: a restore brings the node back with its id and its document
/// unchanged, and links to it resolve again. Kills a restore that recreates
/// the node, or drops what pointed at it.
#[tokio::test]
async fn a_restore_keeps_the_node_its_document_and_its_links() {
    let (mut env, _clock) = bin_kb().await;
    link(&env, "a", "b").await;
    let name = mae_sync::kb_node_doc_name(KB, "b");
    link(&env, "b", "c").await;
    let before = env.store.encode_state(&name).await.unwrap();
    ok(&node_op(&mut env, "bob", "kb/collection_node_remove", "b").await);
    ok(&node_op(&mut env, "bob", "kb/collection_node_add", "b").await);
    assert_eq!(env.store.encode_state(&name).await.unwrap(), before);
    let params = serde_json::json!({"kb_id":KB,"node_id":"b","direction":"both"});
    let v = query(&env, "bob", "kb/query.links", &params).await.unwrap();
    assert_eq!(v["links_to"], serde_json::json!(["a"]));
    assert_eq!(v["links_from"], serde_json::json!(["c"]));
}

/// A KB whose bin holds b (carol, T0), c (bob, T0+1), a (bob, T0+2) and d
/// (alice, T0+2): deletion order is not id order, and a and d tie. The clock
/// is left at T0+60.
async fn four_binned() -> (Env, Clock) {
    let (mut env, clock) = bin_kb().await;
    for (at, who, node) in [(0, "carol", "b"), (1, "bob", "c"), (2, "bob", "a")] {
        clock.set(T0 + at);
        ok(&node_op(&mut env, who, "kb/collection_node_remove", node).await);
    }
    ok(&node_op(&mut env, "alice", "kb/collection_node_add", "d").await);
    ok(&node_op(&mut env, "alice", "kb/collection_node_remove", "d").await);
    clock.set(T0 + 60);
    (env, clock)
}

/// The node ids a `kb/bin.list` page holds, in order.
fn ids(r: &JsonRpcResponse) -> Vec<String> {
    ok(r)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["node_id"].as_str().unwrap().to_string())
        .collect()
}

/// D6: the owner lists every entry with its principal; another editor only
/// its own, with its undo window while open and no principal; a viewer is
/// refused `role_forbidden`; a non-member and an unknown KB get the same
/// `not_member`. Kills: an editor reading others' deletes, a principal shown
/// to a non-owner, and a refusal that tells an unknown KB from a foreign one.
#[tokio::test]
async fn the_bin_list_shows_each_reader_what_it_may_see() {
    let (mut env, clock) = four_binned().await;

    let r = bin_list(&mut env, "alice", serde_json::json!({"kb_id": KB})).await;
    assert_eq!(ids(&r), ["d", "a", "c", "b"], "newest first");
    let entries = ok(&r)["entries"].as_array().unwrap().clone();
    assert_eq!(entries[3]["deleted_by"]["principal"], fp("carol"));
    // a member's label, never a key in its place (here members are labelled
    // by key, so only the owner's shows)
    assert_eq!(entries[0]["deleted_by"]["label"], "alice");
    assert_eq!(entries[3]["deleted_by"]["label"], serde_json::Value::Null);
    assert_eq!(entries[0]["undo_until"], T0 + 602, "alice's own window");
    assert!(
        entries[3].get("undo_until").is_none(),
        "not alice's own window"
    );
    assert_eq!(entries[3]["you"]["may_restore"], true, "the owner");
    assert_eq!(entries[3]["purgeable_after"], T0 + 30 * 86_400);

    let r = bin_list(&mut env, "bob", serde_json::json!({"kb_id": KB})).await;
    assert_eq!(ids(&r), ["a", "c"], "bob's own deletes only");
    let e = &ok(&r)["entries"][0];
    assert!(e["deleted_by"].get("principal").is_none());
    assert!(e["deleted_by"].get("label").is_some());
    assert_eq!(e["deleted_by"]["kind"], "agent", "no person binding here");
    assert_eq!(e["undo_until"], T0 + 602);
    assert_eq!(e["you"]["may_restore"], true);
    clock.set(T0 + 603);
    let r = bin_list(&mut env, "bob", serde_json::json!({"kb_id": KB})).await;
    let e = &ok(&r)["entries"][0];
    assert!(e.get("undo_until").is_none());
    assert_eq!(e["you"]["may_restore"], false, "the window has closed");

    let r = bin_list(&mut env, "erin", serde_json::json!({"kb_id": KB})).await;
    assert_eq!(error_kind(&r), "role_forbidden");
    let foreign = bin_list(&mut env, "dave", serde_json::json!({"kb_id": KB})).await;
    let unknown = bin_list(&mut env, "alice", serde_json::json!({"kb_id": "kb-none"})).await;
    assert_eq!(error_kind(&foreign), "not_member");
    assert_eq!(
        foreign.error.as_ref().unwrap().message,
        unknown.error.as_ref().unwrap().message
    );
    assert_eq!(error_kind(&unknown), "not_member");
}

/// D6, Amendment 1: entries are newest first, and a page resumes after the
/// cursor the last one handed out, through a tie and past a restore of the
/// entry it names; an `after` no page handed out is refused. Kills pages in
/// id order and a cursor that repeats or skips a tied entry.
#[tokio::test]
async fn the_bin_list_pages_newest_first_from_its_own_cursor() {
    let (mut env, _clock) = four_binned().await;
    let page = |after: serde_json::Value, limit: u32| serde_json::json!({"kb_id": KB, "after": after, "limit": limit});
    let r = bin_list(
        &mut env,
        "alice",
        serde_json::json!({"kb_id": KB, "limit": 1}),
    )
    .await;
    assert_eq!(ids(&r), ["d"]);
    let cursor = ok(&r)["next"].clone();
    assert!(cursor.is_string());
    let r = bin_list(&mut env, "alice", page(cursor.clone(), 2)).await;
    assert_eq!(ids(&r), ["a", "c"]);
    let r = bin_list(&mut env, "alice", page(ok(&r)["next"].clone(), 2)).await;
    assert_eq!(ids(&r), ["b"]);
    assert_eq!(ok(&r)["next"], serde_json::Value::Null);
    // the cursor outlives a restore of the entry it names
    ok(&node_op(&mut env, "alice", "kb/collection_node_add", "d").await);
    let r = bin_list(&mut env, "alice", page(cursor, 50)).await;
    assert_eq!(ids(&r), ["a", "c", "b"]);
    for bad in [
        serde_json::json!({"kb_id": KB, "limit": 0}),
        serde_json::json!({"kb_id": KB, "after": "b"}),
    ] {
        let r = bin_list(&mut env, "alice", bad).await;
        assert_eq!(error_kind(&r), "invalid_params");
    }
}

/// The fixtures are normative: every key a case's result shows is in the
/// served result, and each refusal has the case's kind and data keys.
#[tokio::test]
async fn the_served_shapes_are_the_fixtures() {
    let fixture = |name: &str| -> serde_json::Value {
        let path = format!(
            "{}/../docs/verification/fixtures/bin-api/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let keys = |v: &serde_json::Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    let (mut env, clock) = bin_kb().await;
    clock.set(T0);
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "a").await;
    let pinned = &fixture("delete")["cases"][0]["response"]["result"];
    assert_eq!(keys(ok(&r)), keys(pinned));

    let r = node_op(&mut env, "carol", "kb/collection_node_add", "a").await;
    let pinned = &fixture("restore")["cases"][2]["response"]["error"]["data"];
    assert_eq!(
        keys(r.error.as_ref().unwrap().data.as_ref().unwrap()),
        keys(pinned)
    );
    assert_eq!(error_kind(&r), pinned["kind"]);

    let r = bin_list(&mut env, "bob", serde_json::json!({"kb_id": KB})).await;
    let pinned = &fixture("list")["cases"][1]["response"]["result"];
    assert_eq!(keys(ok(&r)), keys(pinned));
    assert_eq!(keys(&ok(&r)["entries"][0]), keys(&pinned["entries"][0]));
    assert_eq!(
        keys(&ok(&r)["entries"][0]["deleted_by"]),
        keys(&pinned["entries"][0]["deleted_by"])
    );
    let r = bin_list(&mut env, "alice", serde_json::json!({"kb_id": KB})).await;
    let pinned = &fixture("list")["cases"][0]["response"]["result"];
    assert_eq!(keys(&ok(&r)["entries"][0]), keys(&pinned["entries"][0]));
    assert_eq!(
        keys(&ok(&r)["entries"][0]["deleted_by"]),
        keys(&pinned["entries"][0]["deleted_by"])
    );

    // B3: titles with its `deleted` list, each entry an [id, title] pair.
    let p = serde_json::json!({"kb_id": KB});
    let r = query(&env, "alice", "kb/query.titles", &p).await.unwrap();
    let pinned = &fixture("titles_deleted")["cases"][0]["response"]["result"];
    assert_eq!(keys(&r), keys(pinned));
    let (got, want) = (&r["deleted"][0], &pinned["deleted"][0]);
    assert_eq!(got[0], "a", "{r}");
    assert!(got[1].is_string() && want[1].is_string(), "{r}");
    assert_eq!(
        got.as_array().unwrap().len(),
        want.as_array().unwrap().len()
    );

    let r = node_op(&mut env, "bob", "kb/collection_node_add", "a").await;
    let pinned = &fixture("restore")["cases"][0]["response"]["result"];
    assert_eq!(keys(ok(&r)), keys(pinned));
}

/// D2: the bin row is written in the WAL transaction, so a bin write that
/// fails takes the delete with it: no WAL row (so nothing on disk), and no
/// change in memory.
/// Kills a bin write outside the transaction, and a failed apply that leaves
/// the in-memory collection changed.
#[tokio::test]
async fn a_bin_write_that_fails_takes_the_delete_with_it() {
    let (mut env, _clock) = bin_kb().await;
    let coll = format!("kbc:{KB}");
    let wal = |env: &Env| env.backend.wal_entries_since(&coll, 0).unwrap().len();
    let (before, rows) = (env.store.encode_state(&coll).await.unwrap(), wal(&env));
    // reads still work; only the row's INSERT, inside the WAL transaction, fails
    env.backend.execute_for_test(
        "CREATE TRIGGER refuse_bin BEFORE INSERT ON kb_bin BEGIN SELECT RAISE(ABORT, 'test'); END",
    );

    let r = node_op(&mut env, "alice", "kb/collection_node_remove", "a").await;
    assert!(r.error.is_some(), "the delete must fail with its bin row");
    assert_eq!(wal(&env), rows, "no WAL row");
    assert_eq!(
        listed(&env).await,
        ["a", "b", "c"],
        "still listed in memory"
    );
    assert_eq!(env.store.encode_state(&coll).await.unwrap(), before);
}
