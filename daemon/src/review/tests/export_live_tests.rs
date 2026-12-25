//! The chain's export from a running daemon (`review.export` on the operator
//! socket): the same bytes as the stopped store's, one snapshot under a
//! concurrent act, and no new way in for a client.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::review::chain::verify_export;
use crate::review::export_text;

/// `env()` over a store file, so a second store can act on it, at a fixed
/// clock, so two exports sign the same head.
async fn file_env(dir: &std::path::Path) -> Env {
    let mut env = env().await;
    let db = dir.join("state.db");
    env.backend = Arc::new(SqliteBackend::open(&db).unwrap());
    env.store = store_on(&env.backend, &env.daemon);
    add_kb(&env.store, KB, &env.owner, &env.editor, &env.viewer).await;
    enable(&env).await;
    env
}

fn store_on(backend: &Arc<SqliteBackend>, daemon: &Arc<Identity>) -> Arc<DocStore> {
    let store = DocStore::new(backend.clone(), 500).with_clock(Arc::new(|| 1_790_000_000_123));
    store.set_signer(Arc::clone(daemon));
    Arc::new(store)
}

fn verified(env: &Env, text: &str) -> u64 {
    verify_export(text, &env.daemon.public().to_bytes(), None)
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
        .events
}

#[tokio::test]
async fn a_running_daemon_answers_the_bytes_the_store_exports() {
    let dir = tempfile::tempdir().unwrap();
    let env = file_env(dir.path()).await;
    request(&env, &env.editor, &["n1", "n2"]).await.unwrap();
    let path = crate::operator_socket::path(dir.path());
    let listener = crate::operator_socket::bind(&path).await.unwrap();
    let server = tokio::spawn(crate::operator_socket::serve(
        listener,
        Arc::clone(&env.store),
        Default::default(),
        None,
    ));

    // A KB with a chain, and one with none.
    for (kb, events) in [(KB, 2), ("kb-nobody", 0)] {
        let live = crate::operator_socket::request_export(&path, kb)
            .await
            .unwrap()
            .expect("a daemon answers");
        let direct = export_text(&env.store, kb).await.unwrap();
        assert_eq!(live.as_bytes(), direct.as_bytes(), "{kb}");
        assert_eq!(verified(&env, &live), events, "{kb}");
    }

    // A refusal is an error, never an empty or partial export.
    let unsigned = Arc::new(DocStore::new(env.backend.clone(), 500));
    server.abort();
    let _ = server.await;
    let listener = crate::operator_socket::bind(&path).await.unwrap();
    let server = tokio::spawn(crate::operator_socket::serve(
        listener,
        unsigned,
        Default::default(),
        None,
    ));
    let e = crate::operator_socket::request_export(&path, KB)
        .await
        .unwrap_err();
    assert!(e.contains("no daemon identity"), "{e}");
    server.abort();
    let _ = server.await;

    // No daemon: the caller is told to read the store itself.
    let gone = crate::operator_socket::request_export(&path, KB).await;
    assert_eq!(gone, Ok(None));
}

/// An act commits, on another connection, while the export is inside its read:
/// between the events and the head. The export is the chain before the act,
/// whole, and the next one has it.
#[tokio::test(flavor = "multi_thread")]
async fn an_act_during_the_export_does_not_tear_the_chain() {
    let dir = tempfile::tempdir().unwrap();
    let env = file_env(dir.path()).await;
    let other = store_on(
        &Arc::new(SqliteBackend::open(&dir.path().join("state.db")).unwrap()),
        &env.daemon,
    );
    let acted = Arc::new(Mutex::new(None));
    let (slot, owner) = (Arc::clone(&acted), env.owner.clone());
    env.store.hook_between_export_reads(Box::new(move || {
        let act = std::thread::spawn(move || {
            let params = json!({"kb_id": KB, "node_id": "n1", "doc_code": "PRO-1"});
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(call_on(&other, &owner, "kb/review.set_code", params))
        });
        *slot.lock().unwrap() = Some(act.join().unwrap());
    }));

    let during = export_text(&env.store, KB).await.unwrap();
    let act = acted.lock().unwrap().take();
    act.expect("the export ran the hook")
        .expect("the act committed during the export");
    assert_eq!(verified(&env, &during), 1);
    let after = export_text(&env.store, KB).await.unwrap();
    assert_eq!(verified(&env, &after), 2);
}

/// The export added an operator command, not a client method: the chain stays
/// the owner's on the listeners, and they know no export.
#[tokio::test]
async fn a_client_reads_the_chain_only_as_the_kbs_owner() {
    let env = env().await;
    enable(&env).await;
    let params = json!({"kb_id": KB});
    for who in [&env.editor, &env.viewer] {
        let r = call(&env, who, "kb/review.events", params.clone()).await;
        assert_eq!(err_kind(r), "role_forbidden");
    }
    let r = call(&env, &env.stranger, "kb/review.events", params.clone()).await;
    assert!(r.is_err(), "{r:?}");
    call(&env, &env.owner, "kb/review.events", params.clone())
        .await
        .unwrap();
    for method in ["review.export", "kb/review.export"] {
        let e = call(&env, &env.owner, method, params.clone())
            .await
            .unwrap_err();
        let unknown = McpError::method_not_found(String::new()).code;
        assert_eq!(e.code, unknown, "{method}: {e:?}");
    }
}
