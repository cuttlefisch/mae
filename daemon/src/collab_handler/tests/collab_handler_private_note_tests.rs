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

fn update_msg(node_id: &str) -> serde_json::Value {
    let mut ts = TextSync::with_client_id("", derive_kb_client_id(&fp("owner"), 0));
    let upd = ts.insert(0, "x");
    serde_json::json!({"jsonrpc":"2.0","id":5,"method":"kb/node_update",
        "params":{"kb_id":"kb-p","node_id":node_id,"update":update_to_base64(&upd)}})
}

/// A write subscribes its session to the node, so a private note's is
/// refused, as an unlisted node's denial reads, and subscribes nothing.
#[tokio::test]
async fn node_update_to_a_private_note_is_refused_and_subscribes_nothing() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let _ = kb_with_a_private_note(&store, &bc).await;
    let mut docs = HashSet::new();
    let owner = fp("owner");
    let public = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        update_msg("n:public"),
        &mut docs,
    )
    .await;
    assert!(
        public.error.is_none(),
        "a public note's write is taken: {:?}",
        public.error
    );

    let private = dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        update_msg("n:private"),
        &mut docs,
    )
    .await;
    let err = private.error.expect("refused");
    assert_eq!(err.message, "node 'n:private' is not in KB 'kb-p'");
    assert!(
        !docs.contains(&mae_sync::kb_node_doc_name("kb-p", "n:private")),
        "a refused write must not subscribe the session to the private note"
    );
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

    /// A private note's history answers as a node's that has none, both while
    /// it is private and after it is made public again, since a version
    /// recorded while private still holds the private text.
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
        retitle(&mut env, "bob", &format!("{SECRET} while private")).await;
        retitle(&mut env, "carol", "after").await;
        assert_eq!(answers(&mut env, NODE).await, none, "while private");

        let r = edit(&mut env, "alice", |n| n.set_tags(&[])).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        retitle(&mut env, "bob", "public again").await;
        let after = answers(&mut env, NODE).await;
        assert_eq!(
            after, none,
            "a version recorded while private is never served"
        );
        let kb_wide = read(
            &mut env,
            "kb/history.verify",
            serde_json::json!({"kb_id":KB}),
        )
        .await;
        assert!(!kb_wide.contains(SECRET), "{kb_wide}");
    }
}
