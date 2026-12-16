//! A private note leaves the daemon through no replication path
//! (`crate::private_view`): `kb/node_fetch` answers for it exactly as for a
//! node the KB does not list, and grants no subscription to it; and
//! `kb/join`, whose replica would carry it, is refused for its KB.

use super::*;
use mae_sync::kb::KbNodeDoc;

const SECRET: &str = "zqxcanaryprivatetoken";

/// The owner's KB with a public node and a node tagged private, each with
/// its document written as an editor would.
async fn kb_with_a_private_note(store: &Arc<DocStore>, bc: &SharedBroadcaster) -> HashSet<String> {
    let mut docs = HashSet::new();
    kb_share_as(
        store,
        bc,
        Some("owner"),
        Some(&fp("owner")),
        "kb-p",
        "owner",
        &mut docs,
    )
    .await;
    for (id, tags) in [
        ("n:public", vec![]),
        ("n:private", vec!["private".to_string()]),
    ] {
        let add = dispatch_as(
            store,
            bc,
            Some("owner"),
            Some(&fp("owner")),
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/collection_node_add",
                "params":{"kb_id":"kb-p","node_id":id,"title":id}}),
            &mut docs,
        )
        .await;
        assert!(add.error.is_none(), "{:?}", add.error);
        let node = KbNodeDoc::new(id, id, &format!("{SECRET} body\n"), &tags);
        store
            .share_doc(
                &mae_sync::kb_node_doc_name("kb-p", id),
                &node.encode_state(),
                crate::doc_editors::Attribution::Principal("owner"),
            )
            .await
            .unwrap();
    }
    docs
}

async fn fetch(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    node_id: &str,
    docs: &mut HashSet<String>,
) -> JsonRpcResponse {
    dispatch_as(
        store,
        bc,
        Some("owner"),
        Some(&fp("owner")),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"kb/node_fetch",
            "params":{"kb_id":"kb-p","node_id":node_id}}),
        docs,
    )
    .await
}

#[tokio::test]
async fn node_fetch_answers_for_a_private_note_as_for_an_unlisted_one() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let mut docs = kb_with_a_private_note(&store, &bc).await;

    let public = fetch(&store, &bc, "n:public", &mut docs).await;
    assert!(
        public.error.is_none(),
        "the public node is served: {:?}",
        public.error
    );

    let private = fetch(&store, &bc, "n:private", &mut docs).await;
    let unlisted = fetch(&store, &bc, "n:never", &mut docs).await;
    let (p, u) = (
        private.error.expect("refused"),
        unlisted.error.expect("refused"),
    );
    assert_eq!(p.code, u.code);
    assert_eq!(
        p.message.replace("n:private", "<id>"),
        u.message.replace("n:never", "<id>"),
        "a private note must answer as an unlisted one"
    );
    assert!(
        !docs.contains(&mae_sync::kb_node_doc_name("kb-p", "n:private")),
        "a refused fetch must not subscribe the session to the private note"
    );
}

fn update_msg(who: &str, node_id: &str) -> serde_json::Value {
    let mut ts = TextSync::with_client_id("", derive_kb_client_id(&fp(who), 0));
    let upd = ts.insert(0, "x");
    serde_json::json!({"jsonrpc":"2.0","id":5,"method":"kb/node_update",
        "params":{"kb_id":"kb-p","node_id":node_id,"update":update_to_base64(&upd)}})
}

/// A member who did not write a private note last cannot write it: the
/// write is refused as an unlisted node's denial reads, and subscribes
/// nothing. Its latest writer (here the owner, who marked it) may, and the
/// write is sent to no one. A note whose latest writer the record cannot name
/// (installed wholesale) is written by no one: the rule fails closed.
#[tokio::test]
async fn node_update_to_a_private_note_is_refused_and_subscribes_nothing() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (owner, bob) = (fp("owner"), fp("bob"));
    let add = kb_member_msg("kb/add_member", "kb-p", &bob, Some("editor"));
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add,
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "admit bob: {:?}", r.error);
    let note = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let mut docs = HashSet::new();
    let as_bob = |node: &str| update_msg("bob", node);

    let r = dispatch_as(&store, &bc, None, Some(&bob), as_bob("n:public"), &mut docs).await;
    assert!(r.error.is_none(), "bob writes a public note: {:?}", r.error);
    docs.clear();

    let tag = edit_msg(&store, "n:public", |d| {
        let _ = d.add_tag("private");
    })
    .await;
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        tag,
        &mut HashSet::new(),
    )
    .await;
    assert!(
        r.error.is_none(),
        "the owner marks it private: {:?}",
        r.error
    );

    let r = dispatch_as(&store, &bc, None, Some(&bob), as_bob("n:public"), &mut docs).await;
    let err = r.error.expect("bob's write to it is refused");
    assert_eq!(err.message, "node 'n:public' is not in KB 'kb-p'");
    assert!(
        !docs.contains(&note),
        "a refused write must not subscribe the session to the private note"
    );

    // A probe that somehow followed the note gets nothing of the next write.
    let mut rx = {
        let mut b = bc.lock().unwrap();
        let rx = b.subscribe_doc_scoped(99, vec!["*".into()]);
        b.subscribe_doc(99, &note);
        rx
    };
    let again = edit_msg(&store, "n:public", |d| {
        let _ = d.set_body(&format!("{SECRET} the marker's own edit\n"));
    })
    .await;
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        again,
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "its latest writer may: {:?}", r.error);
    assert!(
        rx.try_recv().is_err(),
        "a private note's write is sent to no one"
    );
    bc.lock()
        .unwrap()
        .broadcast(&mae_mcp::broadcast::EditorEvent::SyncUpdate {
            buffer_name: note.clone(),
            update_base64: String::new(),
            wal_seq: 0,
            content_header: None,
        });
    assert!(rx.try_recv().is_err(), "and nobody follows it after");

    // `n:private` was installed wholesale: no record names its latest writer.
    let r = dispatch_as(
        &store,
        &bc,
        None,
        Some(&bob),
        as_bob("n:private"),
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_some(), "bob is refused");
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        update_msg("owner", "n:private"),
        &mut HashSet::new(),
    )
    .await;
    let err = r
        .error
        .expect("so is the owner, whose same write to the other note was taken");
    assert_eq!(err.message, "node 'n:private' is not in KB 'kb-p'");
}

/// The owner's update to `node_id` made by `f` on the stored document, as an
/// editor would send it.
async fn edit_msg(
    store: &Arc<DocStore>,
    node_id: &str,
    f: impl FnOnce(&mut KbNodeDoc),
) -> serde_json::Value {
    let state = store
        .encode_state(&mae_sync::kb_node_doc_name("kb-p", node_id))
        .await
        .unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&fp("owner"), 0);
    let mut doc = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let before = doc.state_vector();
    f(&mut doc);
    let upd = doc.encode_diff(&before).unwrap();
    serde_json::json!({"jsonrpc":"2.0","id":6,"method":"kb/node_update",
        "params":{"kb_id":"kb-p","node_id":node_id,"update":update_to_base64(&upd)}})
}

/// A session that followed a note while it was public gets nothing of the
/// update that makes it private, though that update brings new text with the
/// tag, and follows it no longer.
#[tokio::test]
async fn the_update_that_makes_a_note_private_reaches_no_earlier_subscriber() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let node_doc = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let mut rx = {
        let mut b = bc.lock().unwrap();
        let rx = b.subscribe_doc_scoped(99, vec!["*".into()]);
        b.subscribe_doc(99, &node_doc);
        rx
    };
    let mut docs = HashSet::new();
    let owner = fp("owner");

    let msg = edit_msg(&store, "n:public", |d| {
        let _ = d.set_body("a public line\n");
    })
    .await;
    let r = dispatch_as(&store, &bc, Some("owner"), Some(&owner), msg, &mut docs).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(
        rx.try_recv().is_ok(),
        "the follower gets a public note's update"
    );

    let msg = edit_msg(&store, "n:public", |d| {
        let _ = d.add_tag("private");
        let _ = d.set_body(&format!("{SECRET} written with the tag\n"));
    })
    .await;
    let r = dispatch_as(&store, &bc, Some("owner"), Some(&owner), msg, &mut docs).await;
    assert!(
        r.error.is_none(),
        "the write itself is taken: {:?}",
        r.error
    );
    assert!(
        rx.try_recv().is_err(),
        "the update that made the note private must not be sent"
    );

    // Still followed, a later relay of the doc would reach the session.
    bc.lock()
        .unwrap()
        .broadcast(&mae_mcp::broadcast::EditorEvent::SyncUpdate {
            buffer_name: node_doc.clone(),
            update_base64: String::new(),
            wal_seq: 0,
            content_header: None,
        });
    assert!(rx.try_recv().is_err(), "no session follows a private note");
}

#[tokio::test]
async fn a_kb_holding_a_private_note_is_not_replicated_by_join() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let mut docs = kb_with_a_private_note(&store, &bc).await;
    let mut joiner_docs = HashSet::new();
    let join = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&fp("owner")),
        serde_json::json!({"jsonrpc":"2.0","id":3,"method":"kb/join","params":{"kb_id":"kb-p"}}),
        &mut joiner_docs,
    )
    .await;
    let err = join.error.expect("kb/join must be refused");
    assert!(!format!("{:?}", join.result).contains(SECRET));
    assert!(err.message.contains("private note"), "{}", err.message);
    assert!(
        !joiner_docs.contains(&mae_sync::kb_node_doc_name("kb-p", "n:private")),
        "a refused join subscribes to nothing"
    );

    // Once the note is no longer private, the KB replicates again: the
    // refusal is about the note, not the KB.
    let name = mae_sync::kb_node_doc_name("kb-p", "n:private");
    let (state, _) = store.encode_state_and_sv(&name).await.unwrap();
    let mut node = KbNodeDoc::from_bytes(&state).unwrap();
    let untag = node.set_tags(&[]);
    store
        .apply_update(
            &name,
            &untag,
            None,
            crate::doc_editors::Attribution::Principal("owner"),
        )
        .await
        .unwrap();
    let again = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&fp("owner")),
        serde_json::json!({"jsonrpc":"2.0","id":4,"method":"kb/join","params":{"kb_id":"kb-p"}}),
        &mut docs,
    )
    .await;
    assert!(again.error.is_none(), "{:?}", again.error);
}

mod history {
    use super::super::collab_handler_history_tests::{edit, retitle, shared_kb, Env, KB, NODE};

    fn tamper(env: &Env, set: &str, seq: u64) {
        env.backend.execute_for_test(&format!(
            "UPDATE kb_node_history SET {set} WHERE kb_id = '{KB}' AND node_id = '{NODE}' AND seq = {seq}"
        ));
    }
    use super::*;

    async fn read(env: &mut Env, method: &str, params: serde_json::Value) -> String {
        let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let alice = fp("alice");
        let r = dispatch_as(
            &env.store,
            &env.bc,
            Some("alice"),
            Some(&alice),
            msg,
            &mut env.docs,
        )
        .await;
        match (r.result, r.error) {
            (Some(v), _) => v.to_string(),
            (None, Some(e)) => format!("ERR {} {}", e.code, e.message),
            _ => "NONE".into(),
        }
    }

    /// `list`, `get` and `diff` for `node`, its id taken out.
    async fn answers(env: &mut Env, node: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (m, p) in [
            (
                "kb/history.list",
                serde_json::json!({"kb_id":KB,"node_id":node}),
            ),
            (
                "kb/history.get",
                serde_json::json!({"kb_id":KB,"node_id":node,"seq":1}),
            ),
            (
                "kb/history.diff",
                serde_json::json!({"kb_id":KB,"node_id":node,"from":1,"to":2}),
            ),
            (
                "kb/history.verify",
                serde_json::json!({"kb_id":KB,"node_id":node}),
            ),
        ] {
            out.push(
                read(env, m, p)
                    .await
                    .replace(&format!("\"{node}\""), "\"<id>\""),
            );
        }
        out
    }

    /// The operator's seed writing the note directly (`InternalWriter::Seed`):
    /// the daemon's own writer, which the private-note rule lets through, so a
    /// version is cut while the note is private.
    async fn seed_edit(env: &mut Env, f: impl FnOnce(&mut KbNodeDoc) -> Vec<u8>) {
        let name = mae_sync::kb_node_doc_name(KB, NODE);
        let state = env.store.encode_state(&name).await.unwrap();
        let mut node = KbNodeDoc::from_bytes(&state).unwrap();
        let update = f(&mut node);
        let by =
            crate::doc_editors::Attribution::Internal(crate::doc_editors::InternalWriter::Seed);
        env.store
            .apply_update(&name, &update, None, by)
            .await
            .unwrap();
    }

    /// The `history.verify` of the whole KB, as alice reads it.
    async fn kb_wide(env: &mut Env) -> String {
        read(env, "kb/history.verify", serde_json::json!({"kb_id":KB})).await
    }

    /// A private note's history answers as a node's that has none, both while
    /// it is private and after it is made public again, since a version
    /// recorded while private still holds the private text. A client other
    /// than its latest writer cannot write it, so cannot make it public.
    #[tokio::test]
    async fn a_private_notes_history_answers_as_a_missing_nodes() {
        let mut env = shared_kb().await;
        for (who, title) in [("alice", "A"), ("bob", "B"), ("carol", "C")] {
            retitle(&mut env, who, title).await;
        }
        let none = answers(&mut env, "n-never").await;
        let before = answers(&mut env, NODE).await;
        assert_ne!(
            before, none,
            "the check is not vacuous: a public node has history"
        );

        let r = edit(&mut env, "alice", |n| n.add_tag("private")).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        let r = edit(&mut env, "bob", |n| n.set_title("bob's write")).await;
        assert!(
            r.error.is_some(),
            "only the latest writer writes a private note"
        );
        let r = edit(&mut env, "alice", |n| {
            n.set_title(&format!("{SECRET} while private"))
        })
        .await;
        assert!(r.error.is_none(), "its latest writer may: {:?}", r.error);
        seed_edit(&mut env, |n| n.set_body("after\n")).await;
        assert_eq!(answers(&mut env, NODE).await, none, "while private");

        let r = edit(&mut env, "alice", |n| n.set_tags(&[])).await;
        assert!(
            r.error.is_some(),
            "after the daemon's own write, no client writes it (fails closed)"
        );
        seed_edit(&mut env, |n| n.set_tags(&[])).await;
        retitle(&mut env, "bob", "public again").await;
        let after = answers(&mut env, NODE).await;
        assert_eq!(
            after, none,
            "a version recorded while private is never served"
        );

        // A broken chain is named for a public node, and not for this one.
        let clean = kb_wide(&mut env).await;
        tamper(&env, "summary = 'rewritten'", 1);
        let broken = kb_wide(&mut env).await;
        assert!(!broken.contains(SECRET), "{broken}");
        assert!(
            !broken.contains(&format!("\"{NODE}\"")),
            "a private note's broken chain is not named: {broken}"
        );
        assert_ne!(
            clean, broken,
            "the tamper is seen: the check is not vacuous"
        );
    }
}

/// What an editor does when a shared note is made private in it and then
/// public again (design C1): it takes the note out of the manifest, holds
/// every update, lists it again, then sends the held updates in order, the
/// one that added the tag first. The daemon must take every one of them and
/// end with the note public and listed: refusing the later ones would leave
/// the note private here for good, and its KB unjoinable.
#[tokio::test]
async fn an_editors_held_updates_land_after_its_note_is_listed_again() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let mut docs = HashSet::new();
    let owner = fp("owner");
    let manifest = |method: &str| {
        serde_json::json!({"jsonrpc":"2.0","id":7,"method":method,
            "params":{"kb_id":"kb-p","node_id":"n:public","title":"n:public"}})
    };

    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        manifest("kb/collection_node_remove"),
        &mut docs,
    )
    .await;
    assert!(r.error.is_none(), "unlist: {:?}", r.error);
    // The editor's replica moves on while the note is private there; nothing
    // is sent until it is public again.
    let name = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let state = store.encode_state(&name).await.unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&fp("owner"), 0);
    let mut replica = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let tagged = replica.add_tag("private");
    let text = replica.set_body(&format!("{SECRET} written while private\n"));
    let untagged = replica.set_tags(&[]);

    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        manifest("kb/collection_node_add"),
        &mut docs,
    )
    .await;
    assert!(r.error.is_none(), "relist: {:?}", r.error);
    for (what, update) in [("tag", tagged), ("text", text), ("untag", untagged)] {
        let msg = serde_json::json!({"jsonrpc":"2.0","id":8,"method":"kb/node_update",
            "params":{"kb_id":"kb-p","node_id":"n:public","update":update_to_base64(&update)}});
        let r = dispatch_as(&store, &bc, Some("owner"), Some(&owner), msg, &mut docs).await;
        assert!(
            r.error.is_none(),
            "held update '{what}' refused: {:?}",
            r.error
        );
    }

    let state = store.encode_state(&name).await.unwrap();
    let node = KbNodeDoc::from_bytes(&state).unwrap();
    assert!(node.tags().is_empty(), "the note ends public");
    assert!(
        !crate::private_view::is_withheld(&store, "kb-p", "n:public").await,
        "and is served again"
    );
}

/// Makes `n:private` public by writing the store directly (no client is its
/// recorded latest writer: it was installed wholesale).
async fn untag_in_store(store: &Arc<DocStore>) {
    let name = mae_sync::kb_node_doc_name("kb-p", "n:private");
    let (state, _) = store.encode_state_and_sv(&name).await.unwrap();
    let mut node = KbNodeDoc::from_bytes(&state).unwrap();
    let untag = node.set_tags(&[]);
    store
        .apply_update(
            &name,
            &untag,
            None,
            crate::doc_editors::Attribution::Principal("owner"),
        )
        .await
        .unwrap();
}

/// The collection document is a replica's manifest: every listed note's id
/// and title. A reader cannot take it raw while the KB holds a private note,
/// by any of the four raw reads; once the note is public it can.
#[tokio::test]
async fn a_reader_cannot_take_the_collection_raw_while_the_kb_holds_a_private_note() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (owner, vic) = (fp("owner"), fp("vic"));
    let add = kb_member_msg("kb/add_member", "kb-p", &vic, Some("viewer"));
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add,
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "admit vic: {:?}", r.error);
    let read = |method: &str| serde_json::json!({"jsonrpc":"2.0","id":9,"method":method,"params":{"doc":"kbc:kb-p"}});
    let methods = [
        "sync/full_state",
        "sync/state_vector",
        "sync/diff",
        "sync/resync",
    ];

    for m in methods {
        let mut docs = HashSet::new();
        let r = dispatch_as(&store, &bc, None, Some(&vic), read(m), &mut docs).await;
        assert!(!format!("{:?}", r.result).contains("n:private"), "{m}");
        let err = r.error.unwrap_or_else(|| panic!("{m} must be refused"));
        assert!(err.message.contains("private note"), "{m}: {}", err.message);
        assert!(docs.is_empty(), "{m} subscribes nothing");
    }

    untag_in_store(&store).await;
    for m in methods {
        let r = dispatch_as(&store, &bc, None, Some(&vic), read(m), &mut HashSet::new()).await;
        let refused_as_private = r
            .error
            .as_ref()
            .is_some_and(|e| e.message.contains("private note"));
        assert!(!refused_as_private, "{m} once public: {:?}", r.error);
    }
    for m in ["sync/full_state", "sync/state_vector"] {
        let r = dispatch_as(&store, &bc, None, Some(&vic), read(m), &mut HashSet::new()).await;
        assert!(
            r.error.is_none(),
            "{m} is served once public: {:?}",
            r.error
        );
    }
}

/// A manifest change on a KB holding a private note reaches no follower of
/// the collection (it could list or rename the note), and the followers are
/// dropped; on a KB holding none it is sent.
#[tokio::test]
async fn a_manifest_change_reaches_no_follower_while_the_kb_holds_a_private_note() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let owner = fp("owner");
    let follow = |sid: u64| {
        let mut b = bc.lock().unwrap();
        let rx = b.subscribe_doc_scoped(sid, vec!["*".into()]);
        b.subscribe_doc(sid, "kbc:kb-p");
        rx
    };
    let add = |id: &str| {
        serde_json::json!({"jsonrpc":"2.0","id":10,"method":"kb/collection_node_add",
            "params":{"kb_id":"kb-p","node_id":id,"title":id}})
    };

    let mut rx = follow(98);
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add("n:one"),
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(
        rx.try_recv().is_err(),
        "a manifest change is sent to no one"
    );

    untag_in_store(&store).await;
    let mut rx = follow(97);
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add("n:two"),
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(rx.try_recv().is_ok(), "with no private note, it is sent");
}

/// `who`'s `sync/update` to `node_id`, made by `f` on the stored document.
async fn raw_update(
    store: &Arc<DocStore>,
    who: &str,
    node_id: &str,
    f: impl FnOnce(&mut KbNodeDoc),
) -> serde_json::Value {
    let doc = mae_sync::kb_node_doc_name("kb-p", node_id);
    let state = store.encode_state(&doc).await.unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&fp(who), 0);
    let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let before = node.state_vector();
    f(&mut node);
    let upd = node.encode_diff(&before).unwrap();
    serde_json::json!({"jsonrpc":"2.0","id":11,"method":"sync/update",
        "params":{"doc":doc,"kb_id":"kb-p","update":update_to_base64(&upd)}})
}

/// The raw route is held to the same rule as `kb/node_update`: an update
/// that makes a note private reaches no follower, and a member who did not
/// write the note last can neither write it (so cannot untag it) nor follow
/// it by writing.
#[tokio::test]
async fn sync_update_is_held_to_the_private_note_rule() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (owner, bob) = (fp("owner"), fp("bob"));
    let add = kb_member_msg("kb/add_member", "kb-p", &bob, Some("editor"));
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add,
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "admit bob: {:?}", r.error);
    let note = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let mut rx = {
        let mut b = bc.lock().unwrap();
        let rx = b.subscribe_doc_scoped(96, vec!["*".into()]);
        b.subscribe_doc(96, &note);
        rx
    };

    let msg = raw_update(&store, "bob", "n:public", |n| {
        let _ = n.set_body("a public line\n");
    })
    .await;
    let r = dispatch_as(&store, &bc, None, Some(&bob), msg, &mut HashSet::new()).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(rx.try_recv().is_ok(), "a public note's update is sent");

    let msg = raw_update(&store, "bob", "n:public", |n| {
        let _ = n.add_tag("private");
        let _ = n.set_body(&format!("{SECRET} written with the tag\n"));
    })
    .await;
    let r = dispatch_as(&store, &bc, None, Some(&bob), msg, &mut HashSet::new()).await;
    assert!(r.error.is_none(), "bob may mark it: {:?}", r.error);
    assert!(
        rx.try_recv().is_err(),
        "the update that made it private is sent to no one"
    );

    let mut owner_docs = HashSet::new();
    let msg = raw_update(&store, "owner", "n:public", |n| {
        let _ = n.set_tags(&[]);
    })
    .await;
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        msg,
        &mut owner_docs,
    )
    .await;
    let err = r.error.expect("the owner did not write it last: refused");
    assert_eq!(err.message, "node 'n:public' is not in KB 'kb-p'");
    assert!(!owner_docs.contains(&note), "and is not subscribed");

    let msg = raw_update(&store, "bob", "n:public", |n| {
        let _ = n.set_tags(&[]);
    })
    .await;
    let r = dispatch_as(&store, &bc, None, Some(&bob), msg, &mut HashSet::new()).await;
    assert!(
        r.error.is_none(),
        "its latest writer may make it public: {:?}",
        r.error
    );
    assert!(
        !crate::private_view::is_withheld(&store, "kb-p", "n:public").await,
        "and it is served again"
    );
}

/// A deleted private note is left out of the bin's listing, which would
/// otherwise name it and give its title; the deleted public note beside it
/// is listed.
#[tokio::test]
async fn the_bin_lists_no_deleted_private_note() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let owner = fp("owner");
    for id in ["n:public", "n:private"] {
        let msg = serde_json::json!({"jsonrpc":"2.0","id":12,"method":"kb/collection_node_remove",
            "params":{"kb_id":"kb-p","node_id":id}});
        let r = dispatch_as(
            &store,
            &bc,
            Some("owner"),
            Some(&owner),
            msg,
            &mut HashSet::new(),
        )
        .await;
        assert!(r.error.is_none(), "delete {id}: {:?}", r.error);
    }
    let msg = serde_json::json!({"jsonrpc":"2.0","id":13,"method":"kb/bin.list",
        "params":{"kb_id":"kb-p"}});
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        msg,
        &mut HashSet::new(),
    )
    .await;
    let listed = r
        .result
        .unwrap_or_else(|| panic!("{:?}", r.error))
        .to_string();
    assert!(
        listed.contains("n:public"),
        "the public note is binned and listed: {listed}"
    );
    assert!(!listed.contains("n:private"), "{listed}");
}

/// A blob is withheld when only a private note references it. When a private
/// note's attachment map cannot be walked (past `MAX_REFERENCE_VALUES`), any
/// hash may be one of its, so every blob no public note references is
/// withheld; a blob a public note references is still served.
#[tokio::test]
async fn a_private_notes_unwalkable_attachments_withhold_every_unshown_blob() {
    use mae_sync::kb::{AttachmentRef, ATTACHMENTS_ROOT, MAX_REFERENCE_VALUES};
    use mae_sync::yrs::{Any, Map, Transact};
    let blob = |c: char| c.to_string().repeat(64);
    let att = |c: char| AttachmentRef {
        sha256: blob(c),
        size: 1,
        media_type: "image/png".into(),
    };
    for unwalkable in [false, true] {
        let (store, bc) = (test_doc_store(), test_broadcaster());
        let _ = kb_with_a_private_note(&store, &bc).await;
        for (id, tags, c) in [
            ("n:public", vec![], 'a'),
            ("n:private", vec!["private".to_string()], 'c'),
        ] {
            let mut node = KbNodeDoc::new(id, id, "body\n", &tags);
            let _ = node.set_attachment("x.png", &att(c)).unwrap();
            if unwalkable && id == "n:private" {
                let root = node.doc().get_or_insert_map(ATTACHMENTS_ROOT);
                let mut txn = node.doc().transact_mut();
                let wide = vec![Any::Null; MAX_REFERENCE_VALUES + 1];
                root.insert(&mut txn, "wide", Any::Array(wide.into()));
            }
            let name = mae_sync::kb_node_doc_name("kb-p", id);
            store
                .share_doc(
                    &name,
                    &node.encode_state(),
                    crate::doc_editors::Attribution::Principal("owner"),
                )
                .await
                .unwrap();
        }
        let coll = load_collection(&store, "kb-p").await.unwrap();
        let mut answers = Vec::new();
        for c in ['a', 'c', 'z'] {
            answers.push(crate::private_view::blob_withheld(&store, "kb-p", &coll, &blob(c)).await);
        }
        // a: a public note shows it. c: only the private note holds it (and
        // its map is part of what cannot be walked). z: no note shows it.
        assert_eq!(
            answers,
            vec![false, true, unwalkable],
            "unwalkable={unwalkable}"
        );
    }
}

/// A private note no manifest lists yet is held to the same rule: another
/// member cannot write it (an untag, then a manifest add, would list it
/// public), while a never-private unlisted note is written as before.
#[tokio::test]
async fn an_unlisted_private_note_is_written_by_its_latest_writer_only() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (owner, bob) = (fp("owner"), fp("bob"));
    let add = kb_member_msg("kb/add_member", "kb-p", &bob, Some("editor"));
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        add,
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "admit bob: {:?}", r.error);
    for (node, tags) in [
        ("n:draft", vec![]),
        ("n:diary", vec!["private".to_string()]),
    ] {
        let doc = KbNodeDoc::new(node, node, &format!("{SECRET}\n"), &tags);
        let name = mae_sync::kb_node_doc_name("kb-p", node);
        let by = crate::doc_editors::Attribution::Principal(&owner);
        store
            .share_doc(&name, &doc.encode_state(), by)
            .await
            .unwrap();
    }
    let r = dispatch_as(
        &store,
        &bc,
        None,
        Some(&bob),
        update_msg("bob", "n:draft"),
        &mut HashSet::new(),
    )
    .await;
    assert!(
        r.error.is_none(),
        "a never-private unlisted note: {:?}",
        r.error
    );
    let mut docs = HashSet::new();
    let r = dispatch_as(
        &store,
        &bc,
        None,
        Some(&bob),
        update_msg("bob", "n:diary"),
        &mut docs,
    )
    .await;
    let err = r.error.expect("another member's write to it is refused");
    assert_eq!(err.message, "node 'n:diary' is not in KB 'kb-p'");
    assert!(docs.is_empty(), "and subscribes nothing");
    let r = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        update_msg("owner", "n:diary"),
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "its writer may: {:?}", r.error);
}

/// bob (an Editor) marks `n:public` private through `kb/node_update`, so he
/// alone wrote its latest update. Returns the KB with bob and carol members.
async fn bob_marks_it_private(store: &Arc<DocStore>, bc: &SharedBroadcaster) {
    let _ = kb_with_a_private_note(store, bc).await;
    let owner = fp("owner");
    for who in ["bob", "carol"] {
        let add = kb_member_msg("kb/add_member", "kb-p", &fp(who), Some("editor"));
        let r = dispatch_as(
            store,
            bc,
            Some("owner"),
            Some(&owner),
            add,
            &mut HashSet::new(),
        )
        .await;
        assert!(r.error.is_none(), "admit {who}: {:?}", r.error);
    }
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let state = store.encode_state(&doc).await.unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&fp("bob"), 0);
    let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let before = node.state_vector();
    let _ = node.add_tag("private");
    let upd = node.encode_diff(&before).unwrap();
    let msg = serde_json::json!({"jsonrpc":"2.0","id":20,"method":"kb/node_update",
        "params":{"kb_id":"kb-p","node_id":"n:public","update":update_to_base64(&upd)}});
    let r = dispatch_as(store, bc, None, Some(&fp("bob")), msg, &mut HashSet::new()).await;
    assert!(r.error.is_none(), "bob marks it: {:?}", r.error);
}

/// An update that removes the mark from `n:public`, as `who` would make it.
async fn untag_update(store: &Arc<DocStore>, who: &str) -> Vec<u8> {
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let state = store.encode_state(&doc).await.unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&fp(who), 0);
    let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    let before = node.state_vector();
    let _ = node.set_tags(&[]);
    node.encode_diff(&before).unwrap()
}

/// An unsigned relay's update held back (its dependency missing), then
/// integrated by the writer's own marking write, is recorded beside the
/// writer: with an unverified submitter among the latest, nobody may write
/// the note, the writer included (fails closed).
#[tokio::test]
async fn a_held_relay_integrated_by_the_marking_write_locks_the_note() {
    use crate::doc_editors::{Attribution, Writer};
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (doc, bob) = (doc_name(), fp("bob"));
    let state = store.encode_state(&doc).await.unwrap();
    let cid = mae_sync::kb::derive_kb_client_id(&bob, 0);
    let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    // The mark carries a text insert; the relayed edit continues it, so it
    // depends on the mark and is held back until the mark arrives.
    let base = node.state_vector();
    let _ = node.add_tag("private");
    let mark = node.encode_diff(&base).unwrap();
    let marked = node.state_vector();
    let _ = node.add_tag("relayed");
    let on_top = node.encode_diff(&marked).unwrap();

    let relay = Writer::signed(Attribution::MeshPeer("peer"), None);
    let r = store.apply_update(&doc, &on_top, None, relay).await;
    assert!(r.is_ok(), "accepted while the note is open");
    let held = KbNodeDoc::from_bytes(&store.encode_state(&doc).await.unwrap()).unwrap();
    assert!(
        !held.tags().contains(&"relayed".to_string()),
        "premise: held back, not applied"
    );
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    let r = store.apply_update(&doc, &mark, None, as_bob).await;
    assert!(r.is_ok(), "bob marks it, which integrates the relay");
    let now = KbNodeDoc::from_bytes(&store.encode_state(&doc).await.unwrap()).unwrap();
    assert!(
        now.tags().contains(&"relayed".to_string()),
        "premise: integrated"
    );
    assert!(crate::private_view::stored_node_private(&store, &doc).await);

    let upd = untag_update(&store, "bob").await;
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    assert!(
        matches!(
            store.apply_update(&doc, &upd, None, as_bob).await,
            Err(crate::storage::StorageError::PrivateNote { .. })
        ),
        "an unverified submitter recorded last"
    );
}

/// Content held back while a note was open (its dependency missing) does
/// not enter it once it is private, even inside its own writer's write:
/// that write is refused and the store is put back, since the held content's
/// submitter is not the note's writer.
#[tokio::test]
async fn held_content_does_not_enter_a_private_note_through_its_writers_write() {
    use crate::doc_editors::{Attribution, Writer};
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let (doc, bob) = (doc_name(), fp("bob"));
    let state = store.encode_state(&doc).await.unwrap();
    // bob's second device makes an edit it has not sent; the relay holds an
    // edit made on top of it, so the store holds that edit back.
    let (cid0, cid1) = (0x5eed_0001, 0x5eed_0002); // bob's two devices
    let mut second = KbNodeDoc::from_bytes_with_client_id(&state, cid1).unwrap();
    let base = second.state_vector();
    let _ = second.add_tag("second-device");
    let unsent = second.encode_diff(&base).unwrap();
    let after = second.state_vector();
    let _ = second.add_tag("relayed");
    let held = second.encode_diff(&after).unwrap();
    let relay = Writer::signed(Attribution::MeshPeer("peer"), None);
    assert!(store.apply_update(&doc, &held, None, relay).await.is_ok());
    let tags = |s: Vec<u8>| KbNodeDoc::from_bytes(&s).unwrap().tags();
    let now = tags(store.encode_state(&doc).await.unwrap());
    assert!(!now.contains(&"relayed".to_string()), "premise: held back");

    // bob marks it private from his first device; the held edit stays held.
    let mut first = KbNodeDoc::from_bytes_with_client_id(&state, cid0).unwrap();
    let base = first.state_vector();
    let _ = first.add_tag("private");
    let mark = first.encode_diff(&base).unwrap();
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    assert!(store.apply_update(&doc, &mark, None, as_bob).await.is_ok());
    assert!(!tags(store.encode_state(&doc).await.unwrap()).contains(&"relayed".to_string()));
    let before = store.encode_state(&doc).await.unwrap();

    // The second device's edit would integrate the held one: refused.
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    assert!(
        matches!(
            store.apply_update(&doc, &unsent, None, as_bob).await,
            Err(crate::storage::StorageError::PrivateNote { .. })
        ),
        "held content entering a private note"
    );
    assert_eq!(store.encode_state(&doc).await.unwrap(), before, "put back");
    // bob's own write that integrates nothing is still his.
    let mut first = KbNodeDoc::from_bytes_with_client_id(&before, cid0).unwrap();
    let base = first.state_vector();
    let _ = first.set_body("still bob's\n");
    let own = first.encode_diff(&base).unwrap();
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    assert!(store.apply_update(&doc, &own, None, as_bob).await.is_ok());
}

/// The store itself refuses a private note's write by anyone but its latest
/// writer, under the document's lock, whatever the path: so a client write
/// that passed a handler's check while the note was public, a relay, and any
/// future path are refused alike. The daemon's own writes pass.
#[tokio::test]
async fn the_store_refuses_a_private_notes_write_by_anyone_but_its_latest_writer() {
    use crate::doc_editors::{Attribution, InternalWriter, Writer};
    let (store, bc) = (test_doc_store(), test_broadcaster());
    bob_marks_it_private(&store, &bc).await;
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let refused = |r: Result<crate::doc_store::ApplyResult, crate::storage::StorageError>| {
        matches!(r, Err(crate::storage::StorageError::PrivateNote { .. }))
    };
    let (bob, carol) = (fp("bob"), fp("carol"));
    let upd = untag_update(&store, "carol").await;
    let as_carol = Writer::signed(Attribution::Principal(&carol), None);
    assert!(
        refused(store.apply_update(&doc, &upd, None, as_carol).await),
        "another member"
    );
    let relay = Writer::signed(Attribution::MeshPeer("peer"), None);
    assert!(
        refused(store.apply_update(&doc, &upd, None, relay).await),
        "an unsigned relay"
    );
    let relay = Writer::signed(Attribution::MeshPeer("peer"), Some(&carol));
    assert!(
        refused(store.apply_update(&doc, &upd, None, relay).await),
        "a relay of carol's op"
    );
    assert!(
        crate::private_view::stored_node_private(&store, &doc).await,
        "still private"
    );

    // A wholesale replace (a reseal, a rebirth, a share of an evicted
    // document) is held to the rule as well.
    let whole = {
        let state = store.encode_state(&doc).await.unwrap();
        let mut node = KbNodeDoc::from_bytes(&state).unwrap();
        let _ = node.set_tags(&[]);
        node.encode_state()
    };
    let by_carol = Attribution::Principal(&carol);
    assert!(
        matches!(
            store.share_doc(&doc, &whole, by_carol).await,
            Err(crate::storage::StorageError::PrivateNote { .. })
        ),
        "a replace by another member"
    );
    // A rollback is the daemon's writer, but a member asks for it.
    let rollback = Attribution::Internal(InternalWriter::HistoryRollback);
    assert!(
        refused(store.apply_update(&doc, &upd, None, rollback).await),
        "a rollback raced by the mark"
    );
    assert!(
        crate::private_view::stored_node_private(&store, &doc).await,
        "still private"
    );

    // bob's own op relayed to another daemon is his write, and leaves him
    // able to write it: the relay's row stands beside his.
    let body = |text: &'static str| {
        let store = store.clone();
        let bob = bob.clone();
        async move {
            let state = store.encode_state(&doc_name()).await.unwrap();
            let cid = mae_sync::kb::derive_kb_client_id(&bob, 0);
            let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
            let before = node.state_vector();
            let _ = node.set_body(text);
            node.encode_diff(&before).unwrap()
        }
    };
    for (n, text) in ["bob's private line\n", "and another\n"]
        .into_iter()
        .enumerate()
    {
        let relay = Writer::signed(Attribution::MeshPeer("peer"), Some(&bob));
        let r = store
            .apply_update(&doc, &body(text).await, None, relay)
            .await;
        assert!(r.is_ok(), "bob's op, relayed ({n})");
    }
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    let r = store
        .apply_update(&doc, &body("his own\n").await, None, as_bob)
        .await;
    assert!(r.is_ok(), "bob after his relayed ops");

    // carol's session submits bob's signed op: it is his content, so it is
    // taken, and both are recorded at the latest update. Then nobody alone
    // may write it, bob included (two people recorded: fails closed).
    let forwarded = Writer::signed(Attribution::Principal(&carol), Some(&bob));
    let r = store
        .apply_update(&doc, &body("forwarded\n").await, None, forwarded)
        .await;
    assert!(r.is_ok(), "bob's signed op, forwarded by carol");
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    let r = store
        .apply_update(&doc, &body("alone\n").await, None, as_bob)
        .await;
    assert!(refused(r), "two people recorded last");

    // After the daemon's own write, no client may write it (fails closed),
    // until the operator's own tools act again.
    let seed = Attribution::Internal(InternalWriter::Seed);
    let r = store
        .apply_update(&doc, &body("seeded\n").await, None, seed)
        .await;
    assert!(r.is_ok(), "the daemon's own write");
    let upd = untag_update(&store, "bob").await;
    let as_bob = Writer::signed(Attribution::Principal(&bob), None);
    assert!(
        refused(store.apply_update(&doc, &upd, None, as_bob).await),
        "the daemon's write recorded last"
    );
    let seed = Attribution::Internal(InternalWriter::Seed);
    assert!(store.apply_update(&doc, &upd, None, seed).await.is_ok());
    assert!(!crate::private_view::stored_node_private(&store, &doc).await);
}

fn doc_name() -> String {
    mae_sync::kb_node_doc_name("kb-p", "n:public")
}

/// An open note beside the private one, written by the owner.
async fn an_open_note(store: &Arc<DocStore>) -> String {
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:open");
    let node = KbNodeDoc::new("n:open", "Open", "open text\n", &[]);
    let owner = fp("owner");
    let by = crate::doc_editors::Attribution::Principal(&owner);
    store
        .share_doc(&doc, &node.encode_state(), by)
        .await
        .unwrap();
    doc
}

/// The KB owner's `kb/share` re-share merges each node's state; it cannot
/// remove a member's mark, nor subscribe the owner to the private note,
/// while the open note beside it takes the owner's change (the control).
#[tokio::test]
async fn an_owners_reshare_cannot_unmark_a_members_private_note() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    bob_marks_it_private(&store, &bc).await;
    let open = an_open_note(&store).await;
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:public");
    let cid = mae_sync::kb::derive_kb_client_id(&fp("owner"), 0);
    let state_of = |d: String| {
        let store = store.clone();
        async move {
            let state = store.encode_state(&d).await.unwrap();
            KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap()
        }
    };
    let mut private = state_of(doc.clone()).await;
    let _ = private.set_tags(&[]);
    let mut sibling = state_of(open.clone()).await;
    let _ = sibling.set_body("the owner's change\n");
    let (coll, _) = store.encode_state_and_sv("kbc:kb-p").await.unwrap();
    let msg = serde_json::json!({"jsonrpc":"2.0","id":21,"method":"kb/share","params":{
        "kb_id":"kb-p","name":"kb-p","creator":"owner",
        "collection_state": update_to_base64(&coll),
        "nodes":[{"id":"n:public","state":update_to_base64(&private.encode_state())},
                 {"id":"n:open","state":update_to_base64(&sibling.encode_state())}]}});
    let mut docs = HashSet::new();
    let owner = fp("owner");
    let r = dispatch_as(&store, &bc, Some("owner"), Some(&owner), msg, &mut docs).await;
    assert!(r.error.is_none(), "the re-share is taken: {:?}", r.error);
    let merged = KbNodeDoc::from_bytes(&store.encode_state(&open).await.unwrap()).unwrap();
    assert_eq!(
        merged.body(),
        "the owner's change\n",
        "the open note merged"
    );
    assert!(docs.contains(&open), "and the owner follows it");
    assert!(
        crate::private_view::stored_node_private(&store, &doc).await,
        "the mark stays"
    );
    assert!(!docs.contains(&doc), "the owner does not follow it");
}

/// Presence on a private note would name it and who is in it: refused as for
/// an unlisted node, while a public note's is relayed.
#[tokio::test]
async fn presence_on_a_private_note_is_refused() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    bob_marks_it_private(&store, &bc).await;
    let carol = fp("carol");
    let presence = |node: &str| {
        serde_json::json!({"jsonrpc":"2.0","id":22,"method":"sync/awareness","params":{
            "doc": mae_sync::kb_node_doc_name("kb-p", node), "state": {"cursor": 3}}})
    };
    let mut docs = HashSet::new();
    let r = dispatch_as(
        &store,
        &bc,
        Some("carol"),
        Some(&carol),
        presence("n:draft-none"),
        &mut docs,
    )
    .await;
    assert!(
        r.error.is_none(),
        "a note that is not private: {:?}",
        r.error
    );
    let _ = an_open_note(&store).await;
    let r = dispatch_as(
        &store,
        &bc,
        Some("carol"),
        Some(&carol),
        presence("n:open"),
        &mut HashSet::new(),
    )
    .await;
    assert!(r.error.is_none(), "an open note's presence: {:?}", r.error);
    let mut docs = HashSet::new();
    let r = dispatch_as(
        &store,
        &bc,
        Some("carol"),
        Some(&carol),
        presence("n:public"),
        &mut docs,
    )
    .await;
    let err = r.error.expect("refused");
    assert_eq!(err.message, "node 'n:public' is not in KB 'kb-p'");
    assert!(docs.is_empty(), "and subscribes nothing");
}

/// The withheld set, judged incrementally (only the nodes written since are
/// read again), equals a fresh reading of every listed node, after each of a
/// seeded run of writes that mark and unmark notes and edit their text.
#[tokio::test]
async fn the_incremental_judgement_always_equals_a_fresh_one() {
    use crate::doc_editors::{Attribution, InternalWriter};
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let owner = fp("owner");
    let ids: Vec<String> = (0..6).map(|i| format!("n:{i}")).collect();
    for id in &ids {
        let add = serde_json::json!({"jsonrpc":"2.0","id":23,"method":"kb/collection_node_add",
            "params":{"kb_id":"kb-p","node_id":id,"title":id}});
        let r = dispatch_as(
            &store,
            &bc,
            Some("owner"),
            Some(&owner),
            add,
            &mut HashSet::new(),
        )
        .await;
        assert!(r.error.is_none(), "{:?}", r.error);
        let node = KbNodeDoc::new(id, id, "text\n", &[]);
        let name = mae_sync::kb_node_doc_name("kb-p", id);
        store
            .share_doc(
                &name,
                &node.encode_state(),
                Attribution::Internal(InternalWriter::Seed),
            )
            .await
            .unwrap();
    }
    let mut seed: u64 = 0x5eed_1e55;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut toggled = 0;
    for step in 0..60 {
        let id = &ids[next(ids.len() as u64) as usize];
        let name = mae_sync::kb_node_doc_name("kb-p", id);
        let state = store.encode_state(&name).await.unwrap();
        let mut node = KbNodeDoc::from_bytes(&state).unwrap();
        let upd = match next(3) {
            0 => {
                toggled += 1;
                node.add_tag("private")
            }
            1 => node.set_tags(&[]),
            _ => node.set_body(&format!("text {step}\n")),
        };
        let seedw = Attribution::Internal(InternalWriter::Seed);
        store.apply_update(&name, &upd, None, seedw).await.unwrap();
        let coll = load_collection(&store, "kb-p").await.unwrap();
        let judged = crate::private_view::withheld(&store, "kb-p", &coll).await;
        let mut fresh = std::collections::BTreeSet::new();
        for (n, _) in coll.list_nodes() {
            let d = mae_sync::kb_node_doc_name("kb-p", &n);
            if crate::private_view::stored_node_private(&store, &d).await {
                fresh.insert(n);
            }
        }
        assert_eq!(*judged, fresh, "step {step}");
    }
    assert!(toggled > 5, "the run marks notes: the check is not vacuous");
}

/// One edit of `doc` by client `cid`, as an update on the stored state.
async fn edit_as(
    store: &Arc<DocStore>,
    doc: &str,
    cid: u64,
    f: impl FnOnce(&mut KbNodeDoc) -> Vec<u8>,
) -> Vec<u8> {
    let state = store.encode_state(doc).await.unwrap();
    let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
    f(&mut node)
}

/// A public note of `kb-p`, installed by `by`.
async fn a_public_note(store: &Arc<DocStore>, by: crate::doc_editors::Attribution<'_>) -> String {
    let doc = mae_sync::kb_node_doc_name("kb-p", "n:limit");
    let node = KbNodeDoc::new_with_client_id("n:limit", "T", "line\n", &[], 0x11);
    store
        .share_doc(&doc, &node.encode_state(), by)
        .await
        .unwrap();
    doc
}

fn is_private_note_refusal(
    r: &Result<crate::doc_store::ApplyResult, crate::storage::StorageError>,
) -> bool {
    matches!(r, Err(crate::storage::StorageError::PrivateNote { .. }))
}

/// Stated limit: with no authentication (auth mode `none`), a session that
/// marks a note private cannot write it again, nor can any other: an
/// unauthenticated writer names no one, so nobody is its latest writer. Only
/// the operator's own tools can then change it. Fails closed, by design.
#[tokio::test]
async fn with_no_authentication_a_private_note_is_locked_for_everyone() {
    use crate::doc_editors::Attribution;
    let store = test_doc_store();
    let doc = a_public_note(&store, Attribution::Unauthenticated).await;
    let mark = edit_as(&store, &doc, 0x21, |n| n.add_tag("private")).await;
    let r = store
        .apply_update(&doc, &mark, None, Attribution::Unauthenticated)
        .await;
    assert!(r.is_ok(), "marking is a write to a public note: {r:?}");
    assert!(crate::private_view::stored_node_private(&store, &doc).await);

    let again = edit_as(&store, &doc, 0x21, |n| n.set_body("more\n")).await;
    let r = store
        .apply_update(&doc, &again, None, Attribution::Unauthenticated)
        .await;
    assert!(
        is_private_note_refusal(&r),
        "the marking session too: {r:?}"
    );
    let unmark = edit_as(&store, &doc, 0x21, |n| n.set_tags(&[])).await;
    let r = store
        .apply_update(&doc, &unmark, None, Attribution::Unauthenticated)
        .await;
    assert!(is_private_note_refusal(&r), "and its unmarking: {r:?}");
    assert!(
        crate::private_view::stored_node_private(&store, &doc).await,
        "still private"
    );
}

/// Stated limit: a person's second device signs as its own key, so it is
/// another writer: its write to a note the first device made private is
/// refused like any member's. The way out, also pinned: the first device
/// removes the mark, and then both write it.
#[tokio::test]
async fn a_second_device_is_refused_until_the_first_removes_the_mark() {
    use crate::doc_editors::{Attribution, Writer};
    let store = test_doc_store();
    let (laptop, phone) = (fp("bob-laptop"), fp("bob-phone"));
    let as_laptop = || Writer::signed(Attribution::Principal(&laptop), None);
    let as_phone = || Writer::signed(Attribution::Principal(&phone), None);
    let doc = a_public_note(&store, Attribution::Principal(&laptop)).await;
    let mark = edit_as(&store, &doc, 0x31, |n| n.add_tag("private")).await;
    assert!(store
        .apply_update(&doc, &mark, None, as_laptop())
        .await
        .is_ok());

    let from_phone = edit_as(&store, &doc, 0x32, |n| n.set_body("from the phone\n")).await;
    let r = store
        .apply_update(&doc, &from_phone, None, as_phone())
        .await;
    assert!(is_private_note_refusal(&r), "the second device: {r:?}");

    let unmark = edit_as(&store, &doc, 0x31, |n| n.set_tags(&[])).await;
    assert!(store
        .apply_update(&doc, &unmark, None, as_laptop())
        .await
        .is_ok());
    let from_phone = edit_as(&store, &doc, 0x32, |n| n.set_body("from the phone\n")).await;
    let r = store
        .apply_update(&doc, &from_phone, None, as_phone())
        .await;
    assert!(r.is_ok(), "public again, the phone writes: {r:?}");
}
