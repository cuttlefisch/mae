#![cfg(unix)]
//! A legacy node document the startup migration cannot move (here its log does
//! not replay) stops the daemon: it exits with status 65, and says which
//! document, why, that it is kept, and what to do. The real binary over a real
//! store. Kills: serving (collab disabled or not) after a halted migration.

use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mae_daemon::doc_editors::{Attribution, EditStamp};
use mae_daemon::storage::{SqliteBackend, StorageBackend};

#[tokio::test]
async fn an_unmoved_legacy_document_stops_the_daemon() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("daemon.toml");
    std::fs::write(
        &cfg,
        format!(
            "socket = \"{d}/kb.sock\"\ndata_dir = \"{d}/data\"\n\n[collab]\nenabled = true\n\n\
             [collab.auth]\nmode = \"none\"\n",
            d = tmp.path().display()
        ),
    )
    .unwrap();
    let dir = tmp.path().join("data/collab");
    std::fs::create_dir_all(&dir).unwrap();
    {
        let backend = Arc::new(SqliteBackend::open(&dir.join("state.db")).unwrap());
        let store = mae_daemon::doc_store::DocStore::new(backend.clone(), 500);
        let mut coll = mae_sync::kb::KbCollectionDoc::new_owned("lg", "SHA256:o", "o");
        coll.add_node("n", "N");
        let by = Attribution::Principal("SHA256:o");
        store
            .share_doc("kbc:lg", &coll.encode_state(), by)
            .await
            .unwrap();
        let stamp = EditStamp::new(by.into(), 0);
        backend
            .wal_append("kb:n", &[0xff, 0xff, 0xff], None, &stamp)
            .await
            .unwrap();
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .args(["--config", &cfg.display().to_string()])
        .env("XDG_RUNTIME_DIR", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut err = String::new();
        let _ = std::io::Read::read_to_string(&mut pipe, &mut err);
        err
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the daemon kept running with an unmoved legacy document");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let err = reader.join().unwrap();
    assert_eq!(status.code(), Some(65), "stderr: {err}");
    // The exit message itself, not only a log line.
    let said = err
        .lines()
        .find(|l| l.starts_with("mae-daemon: "))
        .unwrap_or_else(|| panic!("no exit message: {err}"));
    for part in ["'kb:n'", "WAL replay", "kept in storage untouched", "again"] {
        assert!(said.contains(part), "no '{part}' in: {said}");
    }
}
