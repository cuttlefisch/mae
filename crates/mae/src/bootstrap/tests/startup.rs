//! Bootstrap tests: recent-file history lists and the daemon-connection handshake.

use super::super::*;

#[test]
fn parse_history_list_round_trips_escaped_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("history.scm");
    std::fs::write(
        &path,
        concat!(
            ";; MAE generated history file. Do not edit by hand.\n\n",
            r#"(recent-files-add! "/home/user/say \"hi\".txt")"#,
            "\n",
            r#"(recent-files-add! "C:\\weird\\path.txt")"#,
            "\n",
            r#"(recent-projects-add! "/home/user/proj a")"#,
            "\n",
        ),
    )
    .unwrap();

    assert_eq!(
        parse_history_list(&path),
        [
            PathBuf::from("/home/user/say \"hi\".txt"),
            PathBuf::from(r"C:\weird\path.txt"),
        ]
    );
}

/// Adversarial case for the exit-time merge: serializing only the session's
/// own list would drop `old2`, added by another running `mae` process.
#[test]
fn merge_history_list_preserves_disk_only_entries() {
    let disk_files = vec![PathBuf::from("/old1"), PathBuf::from("/old2")];
    let mut session_files = mae_core::RecentFiles::new(100);
    session_files.push(PathBuf::from("/old1")); // re-touched this session
    session_files.push(PathBuf::from("/new1"));

    let merged = merge_history_list(disk_files, &session_files);

    let result: Vec<PathBuf> = merged.list().iter().cloned().collect();
    assert_eq!(
        result,
        ["/new1", "/old1", "/old2"].map(PathBuf::from),
        "session recency wins for touched entries; disk-only entries survive as older"
    );
}

/// #323: `daemon_version_skew` (main.rs) was already implemented, unit-tested,
/// and — this is the load-bearing part — already CALLED here on every daemon
/// connect (not just when the user thinks to run `:collab-doctor`). But the
/// call site only reached `tracing::warn!`, a log line invisible during normal
/// use — exactly the "daemon silently serves stale data with nothing surfacing
/// it" gap #323 reports. Real fake daemon socket (not a synthetic call to
/// daemon_version_skew in isolation) speaking real Content-Length JSON-RPC,
/// responding to `daemon/status` with a version that differs from this
/// editor's own — asserts the mismatch reaches the durable notification bus.
#[test]
#[cfg(unix)]
fn init_daemon_connection_notifies_on_a_real_version_mismatch() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixListener;

    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("mae-daemon-fake.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();

    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;

        // Read one Content-Length-framed JSON-RPC request (real framing, the
        // same the daemon's own server side speaks).
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length: ") {
                content_length = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body).unwrap();
        let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(req["method"], "daemon/status");

        // Respond with a version that DIFFERS from this editor's own build.
        let resp = serde_json::json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "result": { "version": "0.0.1-fake-old-daemon", "primary_exists": false },
        });
        let resp_body = serde_json::to_vec(&resp).unwrap();
        write!(writer, "Content-Length: {}\r\n\r\n", resp_body.len()).unwrap();
        writer.write_all(&resp_body).unwrap();
        writer.flush().unwrap();
    });

    let mut editor = mae_core::Editor::new();
    editor.kb.daemon_enabled = true;
    editor.kb.daemon_socket = socket_path;

    init_daemon_connection(&mut editor);
    server.join().unwrap();

    let notes = editor.notifications.active_sorted();
    let hit = notes
        .iter()
        .find(|n| n.source == "daemon" && n.title.contains("version differs"));
    assert!(
        hit.is_some(),
        "a durable notification must be raised for a real daemon version \
         mismatch, not just a tracing log line; got: {:?}",
        notes.iter().map(|n| &n.title).collect::<Vec<_>>()
    );
    assert_eq!(
        hit.unwrap().severity,
        mae_core::notifications::Severity::Warning
    );
    assert!(
        hit.unwrap()
            .body
            .as_ref()
            .is_some_and(|b| b.contains("0.0.1-fake-old-daemon")),
        "the notification body must name the mismatched daemon version"
    );
}
