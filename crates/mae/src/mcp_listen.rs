//! Starting the editor's MCP listeners.

use std::io;
use std::path::Path;

use mae_mcp::protocol::ToolInfo;
use mae_mcp::McpServer;
use tracing::error;

/// Bind and serve `server`. Returns the address to give clients, empty when the
/// bind failed: the path then belongs to whatever else is there.
pub(crate) fn start(server: McpServer, tools: Vec<ToolInfo>) -> String {
    let path = server.socket_path().to_string_lossy().into_owned();
    match server.bind() {
        Ok(listener) => {
            tokio::spawn(server.serve(listener, tools));
            path
        }
        Err(e) => {
            error!(path = %path, error = %e, "failed to bind MCP socket");
            String::new()
        }
    }
}

/// Write `psk` to `psk_path`, then [`start`] `server` behind its handshake. The
/// file is written first: the socket must never appear without its key.
pub(crate) fn start_with_psk(
    server: McpServer,
    psk_path: &Path,
    psk: &str,
    tools: Vec<ToolInfo>,
) -> io::Result<String> {
    mae_mcp::socket_owner::write_psk(psk_path, psk)?;
    Ok(start(
        server.with_psk_auth(mae_mcp::auth::PskAuth::new(psk)),
        tools,
    ))
}

#[cfg(all(test, unix))]
#[path = "mcp_listen_tests.rs"]
mod tests;
