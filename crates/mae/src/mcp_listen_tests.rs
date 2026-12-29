//! The listeners' failure modes, on real files.

use super::*;

fn server(socket: &Path) -> McpServer {
    let (tool_tx, _) = tokio::sync::mpsc::channel(1);
    let broadcaster = std::sync::Arc::new(std::sync::Mutex::new(
        mae_mcp::broadcast::EventBroadcaster::new(),
    ));
    McpServer::new(socket, tool_tx, broadcaster)
}

#[tokio::test]
async fn a_listener_that_cannot_bind_is_reported_as_not_listening() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("mae-1.sock");
    assert_eq!(start(server(&good), Vec::new()), good.to_string_lossy());
    // Listening as soon as `start` returns, not once a task has run.
    std::os::unix::net::UnixStream::connect(&good).unwrap();
    let unbindable = dir.path().join("absent/mae-1.sock");
    assert_eq!(start(server(&unbindable), Vec::new()), "");
}

#[tokio::test]
async fn the_agent_psk_is_never_written_through_a_planted_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::write(&target, b"theirs").unwrap();
    let psk_path = dir.path().join("mae-1.psk");
    std::os::unix::fs::symlink(&target, &psk_path).unwrap();

    let socket = dir.path().join("mae-1-agent.sock");
    start_with_psk(server(&socket), &psk_path, "fresh", Vec::new()).unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert_eq!(std::fs::read_to_string(&psk_path).unwrap(), "fresh");
    assert!(psk_path.symlink_metadata().unwrap().is_file());
}
