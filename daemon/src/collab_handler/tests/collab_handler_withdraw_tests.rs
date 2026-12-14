//! G3.3 at the store and the gate: the setting is durable and logged
//! append-only, a repeat changes nothing, nothing but the operator's two
//! entry points can set it, and a change moves the KB's access generation so
//! an open session's cached admission is decided again.

use super::*;

fn open(path: &std::path::Path) -> DocStore {
    let backend = crate::storage::SqliteBackend::open_with_pool_size(path, 1).unwrap();
    DocStore::new(Arc::new(backend), 100)
}

fn log_rows(path: &std::path::Path) -> i64 {
    let conn = sqlite::open(path).unwrap();
    let mut s = conn
        .prepare("SELECT count(*) AS n FROM kb_withdrawn_log")
        .unwrap();
    s.next().unwrap();
    s.read::<i64, _>("n").unwrap()
}

/// Withdrawn survives a restart; a repeat of either act changes and logs
/// nothing; the log refuses edits and deletions.
#[tokio::test]
async fn withdrawal_is_durable_idempotent_and_logged_append_only() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("state.db");
    let store = open(&path);
    assert!(store.set_kb_withdrawn("a", true, "op", "r").await.unwrap());
    assert!(!store
        .set_kb_withdrawn("a", true, "op", "again")
        .await
        .unwrap());
    assert!(store.set_kb_withdrawn("b", true, "op", "r").await.unwrap());
    assert!(store.set_kb_withdrawn("b", false, "op", "r").await.unwrap());
    assert!(!store
        .set_kb_withdrawn("b", false, "op", "again")
        .await
        .unwrap());
    assert!(!store
        .set_kb_withdrawn("c", false, "op", "never")
        .await
        .unwrap());
    drop(store);
    let store = open(&path);
    assert!(store.kb_withdrawn("a").await.unwrap());
    assert!(!store.kb_withdrawn("b").await.unwrap());
    assert_eq!(log_rows(&path), 3, "only changes are logged");
    let conn = sqlite::open(&path).unwrap();
    for sql in [
        "UPDATE kb_withdrawn_log SET reason = 'x'",
        "DELETE FROM kb_withdrawn_log",
    ] {
        assert!(conn.execute(sql).is_err(), "{sql}");
    }
    assert_eq!(log_rows(&path), 3);
}

/// Only a KB this daemon holds can be withdrawn, but a withdrawn id is always
/// restorable: if its collection is later gone or unreadable, the flag must
/// not outlive it and greet a KB made under the same id.
#[tokio::test]
async fn a_withdrawn_id_is_restorable_without_its_kb() {
    let tmp = tempfile::TempDir::new().unwrap();
    let store = open(&tmp.path().join("state.db"));
    let err = operator_set_withdrawn(&store, "ghost", true, "op", "why")
        .await
        .unwrap_err();
    assert!(err.contains("ghost"), "{err}");
    assert!(!store.kb_withdrawn("ghost").await.unwrap(), "nothing set");
    // As if the KB existed when withdrawn and its collection is gone now.
    assert!(store
        .set_kb_withdrawn("ghost", true, "op", "r")
        .await
        .unwrap());
    let out = operator_set_withdrawn(&store, "ghost", false, "op", "clear")
        .await
        .unwrap();
    assert_eq!(out["changed"], true, "{out}");
    assert!(!store.kb_withdrawn("ghost").await.unwrap());
}

/// Both acts move the KB's access generation, after the change is visible:
/// a session that cached "admitted" decides again on its next event.
#[tokio::test]
async fn each_act_moves_the_access_generation() {
    let store = DocStore::new(
        Arc::new(crate::storage::SqliteBackend::open_memory().unwrap()),
        100,
    );
    let g0 = store.kb_access_generation("k");
    store.set_kb_withdrawn("k", true, "op", "r").await.unwrap();
    let g1 = store.kb_access_generation("k");
    assert!(g1 > g0, "withdraw");
    store.set_kb_withdrawn("k", false, "op", "r").await.unwrap();
    assert!(store.kb_access_generation("k") > g1, "restore");
}

/// Principle #16: the setting is reachable from the operator's socket and
/// command only. No other source file in the repository (an RPC handler, an
/// MCP tool, a Scheme primitive) names the functions that set it.
#[test]
fn only_the_operator_can_withdraw() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let allowed = [
        "daemon/src/doc_store.rs",
        "daemon/src/collab_handler/kb_withdraw.rs",
        "daemon/src/collab_handler/mod.rs",
        "daemon/src/operator_socket.rs",
        "daemon/src/withdraw_cli.rs",
        "daemon/src/storage.rs",
    ];
    let (mut found, mut seen) = (Vec::new(), Vec::new());
    let mut stack: Vec<std::path::PathBuf> =
        ["daemon/src", "crates", "shared", "modules", "scheme"]
            .iter()
            .map(|d| repo.join(d))
            .filter(|d| d.is_dir())
            .collect();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !matches!(ext, "rs" | "scm") {
                continue;
            }
            let rel = p
                .strip_prefix(&repo)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel.contains("/tests/") || rel.ends_with("_tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            let names = [
                "set_kb_withdrawn(",
                "operator_set_withdrawn(",
                "\"kb.withdraw\"",
            ];
            if names.iter().any(|n| text.contains(n)) {
                match allowed.contains(&rel.as_str()) {
                    true => seen.push(rel),
                    false => found.push(rel),
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "the withdraw control is reachable from {found:?}"
    );
    for entry in [
        "daemon/src/operator_socket.rs",
        "daemon/src/withdraw_cli.rs",
    ] {
        assert!(
            seen.iter().any(|s| s == entry),
            "the scan never read {entry}: {seen:?}"
        );
    }
}
