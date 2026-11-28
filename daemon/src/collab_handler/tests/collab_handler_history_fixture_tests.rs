//! `docs/verification/fixtures/kb-history/history_reads.json`: real answers
//! of `kb/history.list`, `get` and `diff`, and their refusals, from history
//! recorded by real traffic under a fixed clock. Written with
//! `MAE_BLESS_FIXTURES` set; compared whole after the one normalisation it
//! states (the hashes, keyed by each KB's own random history key).

use std::sync::atomic::{AtomicU64, Ordering};

use super::collab_handler_history_tests::{
    checkpoint, error_kind, retitle, shared_kb_clocked, Env, KB, NODE,
};
use super::*;

async fn call(
    env: &mut Env,
    who: &str,
    method: &str,
    params: serde_json::Value,
) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    dispatch_as(
        &env.store,
        &env.bc,
        None,
        Some(&fp(who)),
        msg,
        &mut env.docs,
    )
    .await
}

/// A 64-hex value replaced by a marker, after checking it is one: the
/// hashes differ per KB (each has its own random history key), never their
/// shape.
fn normalise(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            // A version's content carries the node's own creation time, which
            // the harness stamps from the real clock when it makes the node.
            if let Some(c) = m.get_mut("content").and_then(|c| c.as_object_mut()) {
                if let Some(t) = c.get_mut("created_at") {
                    let s = t.as_str().unwrap_or_default();
                    assert!(humantime::parse_rfc3339(s).is_ok(), "created_at: {s}");
                    *t = serde_json::json!("<the node's creation time, RFC 3339>");
                }
            }
            for (k, x) in m.iter_mut() {
                if matches!(k.as_str(), "content_hash" | "entry_hash" | "version") {
                    let s = x.as_str().unwrap_or_default();
                    assert!(
                        s.chars().all(|c| c.is_ascii_hexdigit())
                            && (s.len() == 64 || s.len() == 32),
                        "{k}: {s}"
                    );
                    *x = serde_json::json!(format!("<{} hex>", s.len()));
                } else {
                    normalise(x);
                }
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(normalise),
        _ => {}
    }
}

fn answer(r: &JsonRpcResponse) -> serde_json::Value {
    match (&r.result, &r.error) {
        (Some(v), _) => {
            let mut v = v.clone();
            normalise(&mut v);
            serde_json::json!({ "result": v })
        }
        (None, Some(_)) => serde_json::json!({ "error": { "kind": error_kind(r) } }),
        _ => unreachable!(),
    }
}

/// History of NODE recorded by real traffic under a fixed clock (one second
/// per call from 2026-11-28T15:00:00Z): alice retitles A, bob B, carol C,
/// carol names "Release 1", alice retitles D.
async fn recorded() -> Env {
    // Each call to the clock is one second later, from 2026-11-28T15:00:00Z.
    let tick = Arc::new(AtomicU64::new(1_795_878_000_000));
    let clock: crate::doc_editors::EditClock = {
        let t = Arc::clone(&tick);
        Arc::new(move || t.fetch_add(1_000, Ordering::SeqCst))
    };
    let mut env = shared_kb_clocked(Some(clock)).await;
    for (who, title) in [("alice", "A"), ("bob", "B"), ("carol", "C")] {
        retitle(&mut env, who, title).await;
    }
    assert!(checkpoint(&mut env, "carol", NODE, "Release 1")
        .await
        .error
        .is_none());
    retitle(&mut env, "alice", "D").await;

    env
}

/// `{kb_id, node_id}` with `extra` added.
fn params(extra: serde_json::Value) -> serde_json::Value {
    let mut v = serde_json::json!({"kb_id": KB, "node_id": NODE});
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    v
}

/// One case's record in the fixture.
fn case(
    name: &str,
    who: &str,
    method: &str,
    params: serde_json::Value,
    r: &JsonRpcResponse,
) -> serde_json::Value {
    serde_json::json!({"name": name, "caller": who, "method": method, "params": params, "answer": answer(r)})
}

/// The reads and refusals on the recorded history, and the second page from
/// the first page's `next`.
async fn read_cases(env: &mut Env) -> Vec<serde_json::Value> {
    let p = params;
    let mut cases: Vec<(&str, &str, &str, serde_json::Value)> = vec![
        (
            "list, first page (next set)",
            "alice",
            "kb/history.list",
            p(serde_json::json!({"limit": 2})),
        ),
        (
            "list, everything (next null)",
            "alice",
            "kb/history.list",
            p(serde_json::json!({})),
        ),
        (
            "get, with content and verification",
            "alice",
            "kb/history.get",
            p(serde_json::json!({"seq": 1})),
        ),
        (
            "diff, version 1 to 2",
            "alice",
            "kb/history.diff",
            p(serde_json::json!({"from": 1, "to": 2})),
        ),
        (
            "refused: not a member",
            "mallory",
            "kb/history.list",
            p(serde_json::json!({})),
        ),
        (
            "refused: limit 0",
            "alice",
            "kb/history.list",
            p(serde_json::json!({"limit": 0})),
        ),
        (
            "refused: limit 501",
            "alice",
            "kb/history.list",
            p(serde_json::json!({"limit": 501})),
        ),
    ];
    let mut out = Vec::new();
    for (name, who, method, params) in cases.drain(..) {
        let r = call(env, who, method, params.clone()).await;
        out.push(case(name, who, method, params, &r));
    }
    // The second page, from the first page's `next`.
    let first = call(
        env,
        "alice",
        "kb/history.list",
        p(serde_json::json!({"limit": 2})),
    )
    .await;
    let next = first.result.as_ref().unwrap()["next"].clone();
    assert!(next.is_u64(), "the first page has a next");
    let params = p(serde_json::json!({"limit": 2, "before_seq": next}));
    let r = call(env, "alice", "kb/history.list", params.clone()).await;
    out.push(case(
        "list, second page (from next)",
        "alice",
        "kb/history.list",
        params,
        &r,
    ));

    out
}

/// An E2E KB's history is client-side, so the daemon refuses.
async fn e2e_case() -> serde_json::Value {
    let mut e2e = shared_kb_clocked(None).await;
    retitle(&mut e2e, "alice", "A").await;
    let kbc = format!("kbc:{KB}");
    let state = e2e.store.encode_state(&kbc).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let up = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    let by =
        crate::doc_editors::Attribution::Internal(crate::doc_editors::InternalWriter::Scheduler);
    e2e.store.apply_update(&kbc, &up, None, by).await.unwrap();
    let r = call(
        &mut e2e,
        "alice",
        "kb/history.list",
        params(serde_json::json!({})),
    )
    .await;
    case(
        "refused: E2E KB",
        "alice",
        "kb/history.list",
        params(serde_json::json!({})),
        &r,
    )
}

/// Write the fixture when blessing, then compare it whole.
fn check_fixture(fixture: &serde_json::Value) {
    let path = format!(
        "{}/../docs/verification/fixtures/kb-history/history_reads.json",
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
        &pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

#[tokio::test]
async fn the_history_read_fixture_is_what_the_daemon_answers() {
    let mut env = recorded().await;
    let mut out = read_cases(&mut env).await;
    out.push(e2e_case().await);
    let fixture = serde_json::json!({
        "about": "Real answers of kb/history.list, get and diff, and their refusals, from history recorded by real sync traffic under a fixed clock (one second per edit from 2026-11-28T15:00:00Z): alice retitles A, bob B, carol C, carol names \"Release 1\", alice retitles D. Generated by daemon/src/collab_handler/tests/collab_handler_history_fixture_tests.rs.",
        "normalised": "content_hash, entry_hash and version are replaced by \"<N hex>\": they are keyed by each KB's own random history key, so they differ between KBs and runs; their length and hex shape are checked. A version's content.created_at (the node's own creation time, which the test stamps from the real clock) is replaced by a marker after checking it is RFC 3339. Every other value is exactly as answered.",
        "kinds": "A kind this daemon writes: edit, named, rollback (with ADR-116 P4), import, seed, rebirth, delete, pruned. A client shows an unknown kind as that kind, never as an edit; the daemon cannot write one, so this fixture has none.",
        "principals": "fp(name) in this test is SHA256:<name>, standing for a real key fingerprint.",
        "cases": out,
    });
    check_fixture(&fixture);
}
