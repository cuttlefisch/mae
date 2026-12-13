//! G1.2: a KB the operator made read-only (`mae-daemon kb set-writers
//! --none`) takes no content write from anyone, signed or not, on any path,
//! while its seed still writes; and reads go on.
//!
//! The attacker here is a member, the owner's own session, an unauthenticated
//! local caller and a mesh peer: each is refused. The store refuses the same
//! writes again where they land, for the paths that do not pass `kb_access`
//! (the control socket's share, the mesh dialer).

use super::collab_handler_error_kind_tests::{expect_kind, rpc, update_as, Fixture, KB, NODE};
use super::collab_handler_error_kind_write_tests::{anchored, signed_op};
use super::*;
use crate::doc_editors::{Attribution, InternalWriter};
use crate::storage::StorageError;
use mae_mcp::identity::Identity;

async fn epoch_of(f: &mut Fixture, who: &str) -> u64 {
    let r = f.call_as(Some(who), kb_join_msg(KB)).await;
    r.result.unwrap_or_else(|| panic!("join: {:?}", r.error))["epoch"]
        .as_u64()
        .expect("an epoch")
}

fn signed_write(author: &Identity, epoch: u64) -> serde_json::Value {
    let (upd, signed) = signed_op(author, epoch);
    signed_node_update_msg(KB, NODE, &upd, &signed)
}

fn unsigned_write(principal: &str, epoch: u64) -> serde_json::Value {
    rpc(
        "kb/node_update",
        serde_json::json!({"kb_id": KB, "node_id": NODE, "update": update_as(principal, epoch, "u")}),
    )
}

fn raw_sync_update(principal: &str, epoch: u64) -> serde_json::Value {
    rpc(
        "sync/update",
        serde_json::json!({"doc": mae_sync::kb_node_doc_name(KB, NODE), "kb_id": KB,
            "update": update_as(principal, epoch, "r")}),
    )
}

async fn set_writers(f: &Fixture, owner: &Identity, read_only: bool) {
    crate::collab_handler::operator_set_writers(&f.store, owner, KB, read_only, "operator")
        .await
        .unwrap();
}

/// A CRDT update to `doc`, as any writer would send.
fn an_update() -> Vec<u8> {
    let mut ts = TextSync::with_client_id("", 4242);
    ts.insert(0, "x")
}

#[tokio::test]
async fn every_write_to_a_read_only_kb_is_refused_signed_or_not_and_reads_go_on() {
    let (mut f, owner, editor) = anchored().await;
    let me = editor.fingerprint();
    let epoch = epoch_of(&mut f, &me).await;
    let before = f.call_as(Some(&me), signed_write(&editor, epoch)).await;
    assert!(before.error.is_none(), "writable first: {:?}", before.error);

    set_writers(&f, &owner, true).await;
    let owner_fp = owner.fingerprint();
    let refused: Vec<(&str, Option<&str>, serde_json::Value)> = vec![
        (
            "a member's signed op",
            Some(&me),
            signed_write(&editor, epoch),
        ),
        // Decided first: a read-only KB answers nothing about an op's epoch
        // or signature, and refuses it before either is checked.
        (
            "a signed op at a stale epoch",
            Some(&me),
            signed_write(&editor, epoch + 1),
        ),
        (
            "a member's unsigned op",
            Some(&me),
            unsigned_write(&me, epoch),
        ),
        (
            "a member's raw sync/update",
            Some(&me),
            raw_sync_update(&me, epoch),
        ),
        (
            "the owner's own session",
            Some(&owner_fp),
            unsigned_write(&owner_fp, 0),
        ),
        (
            "the unauthenticated local caller",
            None,
            unsigned_write("local", 0),
        ),
        // Manage too, refused before its own checks run: without the gate
        // a rename reaches the store, which refuses it as an internal fault.
        (
            "the owner renaming it over collab",
            Some(&owner_fp),
            rpc(
                "kb/rename",
                serde_json::json!({"kb_id": KB, "title": "renamed"}),
            ),
        ),
        (
            "a node added to the collection",
            Some(&me),
            rpc(
                "kb/collection_node_add",
                serde_json::json!({"kb_id": KB, "node_id": "concept:new", "title": "new"}),
            ),
        ),
    ];
    for (what, who, msg) in refused {
        expect_kind(&f.call_as(who, msg).await, "kb_read_only", what);
    }
    let read = f.call_as(Some(&me), kb_join_msg(KB)).await;
    assert!(
        read.error.is_none(),
        "a read-only KB is still read: {:?}",
        read.error
    );

    set_writers(&f, &owner, false).await;
    let epoch = epoch_of(&mut f, &me).await;
    let after = f.call_as(Some(&me), signed_write(&editor, epoch)).await;
    assert!(
        after.error.is_none(),
        "--members restores writes: {:?}",
        after.error
    );
}

#[tokio::test]
async fn the_store_refuses_writes_that_skip_the_gate_and_lets_the_seed_write() {
    let (f, owner, _editor) = anchored().await;
    set_writers(&f, &owner, true).await;
    let node = mae_sync::kb_node_doc_name(KB, NODE);
    let coll = format!("kbc:{KB}");
    let upd = an_update();
    for (what, by) in [
        ("a mesh peer", Attribution::MeshPeer("SHA256:peer")),
        (
            "the control socket",
            Attribution::Internal(InternalWriter::ControlSocket),
        ),
        (
            "a checkpoint restore",
            Attribution::Internal(InternalWriter::CheckpointRestore),
        ),
        ("a principal", Attribution::Principal("SHA256:someone")),
        ("an unauthenticated session", Attribution::Unauthenticated),
    ] {
        let r = f.store.apply_update(&node, &upd, None, by).await;
        assert!(
            matches!(r, Err(StorageError::KbReadOnly { ref kb_id }) if kb_id == KB),
            "{what}'s apply: {r:?}"
        );
        let r = f.store.share_doc(&node, &upd, by).await;
        assert!(
            matches!(r, Err(StorageError::KbReadOnly { .. })),
            "{what}'s share: {r:?}"
        );
    }
    let r = f
        .store
        .apply_update(&coll, &upd, None, Attribution::Unauthenticated)
        .await;
    assert!(
        matches!(r, Err(StorageError::KbReadOnly { .. })),
        "the collection: {r:?}"
    );

    let seed = Attribution::Internal(InternalWriter::Seed);
    f.store
        .apply_update(&node, &upd, None, seed)
        .await
        .expect("the seed writes");
    // Another KB is not touched by this one being read-only.
    let other = mae_sync::kb_node_doc_name("other", NODE);
    f.store
        .apply_update(&other, &upd, None, Attribution::Principal("SHA256:someone"))
        .await
        .expect("another KB stays writable");
}

#[tokio::test]
async fn only_a_kb_this_daemon_owns_is_made_read_only() {
    let (f, _owner, editor) = anchored().await;
    let e = crate::collab_handler::operator_set_writers(&f.store, &editor, KB, true, "operator")
        .await
        .unwrap_err();
    assert!(e.contains("not this daemon"), "{e}");
    assert!(!f.store.kb_read_only(KB).await.unwrap());
}

/// From the moment `set-writers --none` answers, no write lands: one that
/// read the old setting and is still in flight is waited for first.
#[tokio::test]
async fn read_only_waits_out_a_write_already_in_flight() {
    let (f, owner, _editor) = anchored().await;
    let node = mae_sync::kb_node_doc_name(KB, NODE);
    let pause = f.store.pause_next(|p| &p.apply);
    let store = Arc::clone(&f.store);
    let n = node.clone();
    let write = tokio::spawn(async move {
        store
            .apply_update(&n, &an_update(), None, Attribution::Principal("SHA256:w"))
            .await
    });
    pause.reached.notified().await;
    let store = Arc::clone(&f.store);
    let owner2 = Arc::clone(&owner);
    let mut set = tokio::spawn(async move {
        crate::collab_handler::operator_set_writers(&store, &owner2, KB, true, "operator").await
    });
    // A correct barrier cannot answer while the write holds its gate; a
    // missing one answers at once.
    let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut set).await;
    assert!(
        early.is_err(),
        "set-writers answered with a write in flight"
    );
    pause.proceed.notify_one();
    write
        .await
        .unwrap()
        .expect("the write that began first lands");
    set.await.unwrap().unwrap();
    let late = f
        .store
        .apply_update(
            &node,
            &an_update(),
            None,
            Attribution::Principal("SHA256:w"),
        )
        .await;
    assert!(
        matches!(late, Err(StorageError::KbReadOnly { .. })),
        "{late:?}"
    );
}

/// The setting is the store's: a process that opens it later reads it, and
/// every change is logged.
#[tokio::test]
async fn read_only_survives_a_restart() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("state.db");
    let open = || {
        let backend = crate::storage::SqliteBackend::open_with_pool_size(&path, 1).unwrap();
        DocStore::new(Arc::new(backend), 100)
    };
    let store = open();
    store.set_kb_read_only("a", true, "op").await.unwrap();
    store.set_kb_read_only("b", true, "op").await.unwrap();
    store.set_kb_read_only("b", false, "op").await.unwrap();
    drop(store);
    let store = open();
    assert!(store.kb_read_only("a").await.unwrap());
    assert!(!store.kb_read_only("b").await.unwrap());
    let conn = sqlite::open(&path).unwrap();
    let mut s = conn
        .prepare("SELECT count(*) AS n FROM kb_writers_log")
        .unwrap();
    s.next().unwrap();
    assert_eq!(s.read::<i64, _>("n").unwrap(), 3, "every change logged");
}

/// mae-web's fixture: `kb/query.capabilities` for a writable KB and for the
/// same KB read-only, and the refusal a write then gets.
#[tokio::test]
async fn the_read_only_fixture_is_what_the_daemon_answers() {
    let (mut f, owner, editor) = anchored().await;
    let me = editor.fingerprint();
    let caps = |store: Arc<DocStore>, who: String| async move {
        crate::kb_query::dispatch(
            "kb/query.capabilities",
            &serde_json::json!({ "kb_id": KB }),
            &store,
            crate::collab_handler::Caller::keyed(Some(&who)),
            crate::kb_query::KbQueryLimits::default(),
        )
        .await
        .unwrap()
    };
    let writable = caps(Arc::clone(&f.store), me.clone()).await;
    set_writers(&f, &owner, true).await;
    let read_only = caps(Arc::clone(&f.store), me.clone()).await;
    let epoch = epoch_of(&mut f, &me).await;
    let refused = f.call_as(Some(&me), signed_write(&editor, epoch)).await;
    let err = refused.error.expect("refused");
    let fixture = serde_json::json!({
        "description": "kb/query.capabilities for one KB before and after \
            `mae-daemon kb set-writers --kb-id <id> --none`, and the error any content write \
            to it then gets (kb/node_update, sync/update, kb/collection_node_add/remove, \
            kb/history.rollback, attachment upload), signed or unsigned, by any member.",
        "capabilities_writable": writable,
        "capabilities_read_only": read_only,
        "write_refused": {"code": err.code, "data": err.data.as_deref()},
    });
    let path = format!(
        "{}/../docs/verification/fixtures/kb-writers/read_only.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let pinned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
    assert_eq!(fixture["capabilities_writable"]["read_only"], false);
    assert_eq!(fixture["capabilities_read_only"]["read_only"], true);
    assert_eq!(fixture["write_refused"]["data"]["kind"], "kb_read_only");
}
