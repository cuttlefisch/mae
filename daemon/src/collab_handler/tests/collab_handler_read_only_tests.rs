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
        // Decided before the handler's epoch and signature checks: a
        // read-only KB refuses the op before either is read.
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
        // A legacy document's content came from a client.
        (
            "the address migration",
            Attribution::Internal(InternalWriter::DocAddressMigration),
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

/// G1.1a: a live seed update pins its KB read-only. While it holds the pin,
/// nothing makes the KB writable (its edit check and its writes are separate
/// reads, safe only while the seed alone writes); the pin ends with it; a
/// writable KB gives no pin; making it read-only again stays allowed.
#[tokio::test]
async fn a_pinned_kb_cannot_be_made_writable_until_the_pin_ends() {
    let store = Arc::new(DocStore::new(
        Arc::new(crate::storage::SqliteBackend::open_memory().unwrap()),
        100,
    ));
    assert!(
        store.pin_read_only("a").await.unwrap().is_none(),
        "writable: no pin"
    );
    store.set_kb_read_only("a", true, "op").await.unwrap();
    let pin = store
        .pin_read_only("a")
        .await
        .unwrap()
        .expect("read-only: pinned");
    let second = store.pin_read_only("a").await.unwrap().expect("pins stack");
    let refused = store.set_kb_read_only("a", false, "op").await.unwrap_err();
    assert!(matches!(
        refused,
        crate::storage::StorageError::ReadOnlyPinned { .. }
    ));
    assert!(store.kb_read_only("a").await.unwrap(), "still read-only");
    store.set_kb_read_only("a", true, "op").await.unwrap();
    store.set_kb_read_only("b", true, "op").await.unwrap();
    store.set_kb_read_only("b", false, "op").await.unwrap();
    drop(pin);
    let refused = store.set_kb_read_only("a", false, "op").await.unwrap_err();
    assert!(matches!(
        refused,
        crate::storage::StorageError::ReadOnlyPinned { .. }
    ));
    drop(second);
    store.set_kb_read_only("a", false, "op").await.unwrap();
    assert!(!store.kb_read_only("a").await.unwrap());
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
            kb/history.rollback), signed or unsigned, by any member. An attachment upload \
            is refused over HTTP instead: kb-writers/upload_read_only.json.",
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

/// Every answer a caller gets whom the role check refuses, as text.
async fn answers(f: &mut Fixture, who: &str) -> Vec<String> {
    let mut out = Vec::new();
    for msg in [
        unsigned_write(who, 0),
        raw_sync_update(who, 0),
        rpc("kb/rename", serde_json::json!({"kb_id": KB, "title": "x"})),
        kb_join_msg(KB),
    ] {
        let r = f.call_as(Some(who), msg).await;
        assert!(
            r.error.is_some(),
            "a stranger was let through: {:?}",
            r.result
        );
        out.push(format!("{:?}", r.error));
    }
    out
}

/// No oracle: a caller the role check refuses gets the same answers, byte for
/// byte, whether the KB is read-only or not. The setting is decided only for a
/// caller who could have written.
#[tokio::test]
async fn a_caller_refused_on_role_learns_nothing_of_the_setting() {
    let (mut f, owner, _editor) = anchored().await;
    let owner_fp = owner.fingerprint();
    let policy = f
        .call_as(Some(&owner_fp), kb_policy_msg(KB, "restrictive"))
        .await;
    assert!(policy.error.is_none(), "{:?}", policy.error);
    let stranger = Identity::generate("stranger").fingerprint();
    let writable = answers(&mut f, &stranger).await;
    set_writers(&f, &owner, true).await;
    assert_eq!(answers(&mut f, &stranger).await, writable);
}

/// A join that would write (a member added under a permissive policy, a
/// request recorded under an invite one) is refused on a read-only KB, and
/// nothing is written: its members change only through the operator. The
/// stranger is answered as a non-member, as for a KB that does not exist
/// (`collab_handler_join_existence_tests`): `kb_read_only` would tell it the
/// KB exists.
#[tokio::test]
async fn a_join_that_would_write_is_refused_and_writes_nothing() {
    for policy in ["permissive", "invite"] {
        let (mut f, owner, _editor) = anchored().await;
        let owner_fp = owner.fingerprint();
        let set = f.call_as(Some(&owner_fp), kb_policy_msg(KB, policy)).await;
        assert!(set.error.is_none(), "{policy}: {:?}", set.error);
        set_writers(&f, &owner, true).await;
        let coll = format!("kbc:{KB}");
        let before = f.store.state_vector(&coll).await.unwrap();
        let stranger = Identity::generate("stranger").fingerprint();
        let r = f.call_as(Some(&stranger), kb_join_msg(KB)).await;
        expect_kind(&r, "not_member", policy);
        assert_eq!(
            f.store.state_vector(&coll).await.unwrap(),
            before,
            "{policy}"
        );
    }
}

/// A purge and a delete destroy content: neither reaches a read-only KB, from
/// any caller, at the store.
#[tokio::test]
async fn a_purge_or_a_delete_never_reaches_a_read_only_kb() {
    let (f, owner, _editor) = anchored().await;
    set_writers(&f, &owner, true).await;
    let row = crate::node_bin::BinRow {
        kb_id: KB.into(),
        node_id: NODE.into(),
        title: String::new(),
        version: None,
        deleted_by: "someone".into(),
        deleted_at: 1,
        incoming_links: None,
    };
    let r = f.store.purge_binned(&row, false, "owner", 2).await.err();
    assert!(
        matches!(r, Some(StorageError::KbReadOnly { .. })),
        "purge: {r:?}"
    );
    let node = mae_sync::kb_node_doc_name(KB, NODE);
    for doc in [node.as_str(), &format!("kbc:{KB}")] {
        let r = f.store.delete_doc(doc).await;
        assert!(
            matches!(r, Err(StorageError::KbReadOnly { .. })),
            "{doc}: {r:?}"
        );
    }
}

/// A name in the KB namespace that is no KB address (the pre-ADR-105
/// `kb:<node>` above all) is refused on every method, to every caller, and
/// never stored: the startup migration moves `kb:<node>` documents into a KB,
/// so serving one as a plain document let any session plant a KB node.
#[tokio::test]
async fn a_kb_namespace_name_that_is_no_kb_address_is_refused_everywhere() {
    let (mut f, _owner, editor) = anchored().await;
    let me = editor.fingerprint();
    let update = update_as(&me, 0, "planted");
    for doc in [
        "kb:concept:planted",
        "kb:",
        "kbn:no-node-part",
        "kbn::x",
        "kbc:",
    ] {
        for method in [
            "sync/update",
            "sync/share",
            "sync/full_state",
            "docs/content",
        ] {
            for who in [Some(me.as_str()), None] {
                let msg = rpc(method, serde_json::json!({"doc": doc, "update": update}));
                let r = f.call_as(who, msg).await;
                expect_kind(&r, "doc_unavailable", &format!("{method} {doc} as {who:?}"));
            }
        }
        // The notification form (no id) answers nothing, and must not
        // subscribe the session to the name either.
        let note = serde_json::json!({"jsonrpc": "2.0", "method": "sync/awareness",
            "params": {"doc": doc, "state": {"user": "x"}}});
        let mut docs = HashSet::new();
        handle_doc_notification(&note.to_string(), &f.store, &f.bc, 9, &mut docs).await;
        assert!(
            !docs.contains(doc),
            "{doc}: the awareness notification subscribed to it"
        );
        assert!(!f.store.has_durable_doc(doc).await, "{doc} was stored");
    }
    let plain = rpc(
        "sync/update",
        serde_json::json!({"doc": "notes/plain.org", "update": update}),
    );
    let r = f.call_as(Some(&me), plain).await;
    assert!(r.error.is_none(), "a plain document: {:?}", r.error);
}
