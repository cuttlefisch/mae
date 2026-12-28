//! Tests against a fake language server: a real subprocess (`sh`) speaking the
//! framed protocol, so the reader, writer and process lifetime are the real ones.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::client::{LspClient, LspServerConfig};
use crate::manager::{run_lsp_task, LspCommand, LspTaskEvent};

fn frame(body: serde_json::Value) -> String {
    let body = body.to_string();
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
}

fn init_reply() -> String {
    frame(serde_json::json!({"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}))
}

/// A server that waits for the first byte of `initialize`, writes `out`, then
/// records everything else it is sent in `log` and stays alive.
fn server(out: &str, log: &Path, settings: Option<serde_json::Value>) -> LspServerConfig {
    LspServerConfig {
        command: "sh".into(),
        args: vec![
            "-c".into(),
            r#"dd bs=1 count=1 >/dev/null 2>&1; printf '%s' "$1"; exec cat >"$2""#.into(),
            "fake-lsp".into(),
            out.into(),
            log.display().to_string(),
        ],
        root_uri: None,
        init_options: settings,
    }
}

fn log_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("mae-fake-lsp-{}-{name}", std::process::id()))
}

async fn next_event(rx: &mut mpsc::Receiver<LspTaskEvent>) -> LspTaskEvent {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("event in time")
        .expect("channel open")
}

#[tokio::test]
async fn a_transport_error_drops_the_client_so_it_restarts() {
    let log = log_path("restart");
    let out = format!("{}Content-Length: nope\r\n\r\n", init_reply());
    let configs = HashMap::from([("x".to_string(), server(&out, &log, None))]);
    let (cmd_tx, cmd_rx) = mpsc::channel(16);
    let (evt_tx, mut evt_rx) = mpsc::channel(16);
    tokio::spawn(run_lsp_task(configs, cmd_rx, evt_tx));
    let open = || LspCommand::DidOpen {
        uri: "file:///a".into(),
        language_id: "x".into(),
        text: String::new(),
    };

    for round in 0..2 {
        cmd_tx.send(open()).await.unwrap();
        let e = next_event(&mut evt_rx).await;
        assert!(
            matches!(e, LspTaskEvent::ServerStarted { .. }),
            "{round}: {e:?}"
        );
        let e = next_event(&mut evt_rx).await;
        assert!(matches!(e, LspTaskEvent::Error { .. }), "{round}: {e:?}");
        let e = next_event(&mut evt_rx).await;
        assert!(
            matches!(e, LspTaskEvent::ServerExited { .. }),
            "{round}: {e:?}"
        );
    }
    let _ = std::fs::remove_file(log);
}

#[tokio::test]
async fn server_requests_are_answered() {
    let log = log_path("requests");
    let out = format!(
        "{}{}{}{}",
        init_reply(),
        frame(
            serde_json::json!({"jsonrpc":"2.0","id":"cfg","method":"workspace/configuration",
            "params":{"items":[{"section":"yaml.schemas"},{"section":"absent"},{}]}})
        ),
        frame(
            serde_json::json!({"jsonrpc":"2.0","id":7,"method":"client/registerCapability",
            "params":{"registrations":[]}})
        ),
        frame(serde_json::json!({"jsonrpc":"2.0","id":8,"method":"no/such"})),
    );
    let settings = serde_json::json!({"yaml":{"schemas":{"k":"v"}}});
    let _client = LspClient::start(server(&out, &log, Some(settings.clone())))
        .await
        .expect("start");

    let expected = [
        serde_json::json!({"jsonrpc":"2.0","id":"cfg","result":[{"k":"v"}, null, settings]}),
        serde_json::json!({"jsonrpc":"2.0","id":7,"result":null}),
    ];
    let mut seen = String::new();
    for _ in 0..200 {
        seen = std::fs::read_to_string(&log).unwrap_or_default();
        if seen.contains("-32601") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let replies: Vec<serde_json::Value> = seen
        .split("Content-Length:")
        .filter_map(|part| part.split_once("\r\n\r\n"))
        .filter_map(|(_, body)| serde_json::from_str(body).ok())
        .collect();
    for e in &expected {
        assert!(replies.contains(e), "missing {e} in {seen}");
    }
    assert!(
        replies
            .iter()
            .any(|r| r["id"] == 8 && r["error"]["code"] == -32601),
        "{seen}"
    );
    let _ = std::fs::remove_file(log);
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A server that writes its pid, initializes, then ignores `shutdown`/`exit`.
async fn deaf_server(name: &str) -> (LspClient, u32) {
    let pid_file = log_path(name);
    let config = LspServerConfig {
        command: "sh".into(),
        args: vec![
            "-c".into(),
            r#"echo $$ >"$2"; dd bs=1 count=1 >/dev/null 2>&1; printf '%s' "$1"; exec sleep 30"#
                .into(),
            "fake-lsp".into(),
            init_reply(),
            pid_file.display().to_string(),
        ],
        root_uri: None,
        init_options: None,
    };
    let client = LspClient::start(config).await.expect("start");
    let pid = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _ = std::fs::remove_file(pid_file);
    (client, pid)
}

async fn assert_dies(pid: u32) {
    for _ in 0..200 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("language server {pid} is still running");
}

#[tokio::test]
async fn shutdown_kills_a_server_that_does_not_exit() {
    let (mut client, pid) = deaf_server("shutdown").await;
    client.shutdown().await.unwrap();
    assert_dies(pid).await;
    drop(client);
}

#[tokio::test]
async fn dropping_the_client_kills_the_server() {
    let (client, pid) = deaf_server("drop").await;
    assert!(alive(pid));
    drop(client);
    assert_dies(pid).await;
}
