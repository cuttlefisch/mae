//! Every `tools/call` result passes the session's `ToolResultGuard` before it
//! reaches the client, and the guard sees who asked.

use super::*;
use std::sync::{Arc, Mutex};

/// Withholds any output containing `SECRET`, and records who asked.
#[derive(Default)]
struct Guard {
    seen: Mutex<Vec<(u64, String)>>,
}

impl ToolResultGuard for Guard {
    fn withhold(&self, requester: &RequesterContext, tool: &str, output: &str) -> Option<String> {
        self.seen
            .lock()
            .unwrap()
            .push((requester.session_id, tool.to_string()));
        output.contains("SECRET").then(|| "withheld".to_string())
    }
}

/// One `tools/call` through `handle_request`, answered by a fake editor with
/// `output`.
async fn call(session: &mut ClientSession, output: &str) -> serde_json::Value {
    let (tx, mut rx) = mpsc::channel::<McpToolRequest>(1);
    let output = output.to_string();
    let editor = tokio::spawn(async move {
        let req = rx.recv().await.unwrap();
        let _ = req.reply.send(McpToolResult {
            success: true,
            output,
        });
    });
    let bc = Arc::new(Mutex::new(broadcast::EventBroadcaster::new()));
    let msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"kb_get","arguments":{"id":"x"}}}"#;
    let resp = handle_request(msg, &[], &tx, session, &bc).await;
    editor.await.unwrap();
    resp.result.expect("a tool result")
}

#[tokio::test]
async fn a_result_the_guard_withholds_never_reaches_the_client() {
    let guard = Arc::new(Guard::default());
    let mut session = ClientSession::new();
    session.result_guard = Some(guard.clone());

    let r = call(&mut session, "the SECRET text").await;
    let text = r["content"][0]["text"].as_str().unwrap();
    assert_eq!(text, "withheld");
    assert!(!r.to_string().contains("SECRET"), "{r}");
    assert_eq!(r["isError"], true);

    // A result the guard passes is sent unchanged, as a success.
    let r = call(&mut session, "public text").await;
    assert_eq!(r["content"][0]["text"], "public text");
    assert_eq!(r["isError"], false);

    // The guard was asked about both, with the session and the tool.
    let seen = guard.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [(session.id, "kb_get".into()), (session.id, "kb_get".into())]
    );
}

#[tokio::test]
async fn a_session_without_a_guard_sends_every_result() {
    let mut session = ClientSession::new();
    let r = call(&mut session, "the SECRET text").await;
    assert_eq!(r["content"][0]["text"], "the SECRET text");
}
