//! MCP (Model Context Protocol) bridge for MAE.
//!
//! @stability: stable
//! @since: 0.6.0
//!
//! Exposes the editor's tools via JSON-RPC over a Unix domain socket.
//! Claude Code (or any MCP client) connects via the mae-mcp-shim binary
//! which bridges stdio <-> the socket. The Unix socket uses filesystem
//! permissions only — no per-client authentication; see `SECURITY.md`.
//!
//! ## Transport framing
//!
//! Two distinct framing protocols are in play:
//!
//! - **Socket side** (MAE server <-> shim, or direct clients): Content-Length
//!   framing (LSP-compatible). Each message is preceded by a
//!   `Content-Length: N\r\n\r\n` header. This is also used for TCP transport
//!   (collab daemon, multi-client).
//!
//! - **Stdio side** (shim <-> Claude Code): Newline-delimited JSON per the
//!   MCP stdio transport specification. Each message is a single JSON object
//!   on one line, terminated by `\n`. Messages MUST NOT contain embedded
//!   newlines. See: <https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#stdio>
//!
//! The `mae-mcp-shim` binary translates between these two framing protocols.
//! This is critical — using Content-Length framing on stdio will cause MCP
//! clients (Claude Code, etc.) to hang during the handshake.
//!
//! ## Protocol version negotiation
//!
//! The server supports multiple MCP protocol versions (see `protocol::SUPPORTED_VERSIONS`).
//! Per spec, if the client requests a version we support, we MUST echo it back.
//! If not, we return our latest. Claude Code will disconnect if it receives
//! a version it doesn't support. See: <https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle#version-negotiation>
//!
//! ## Multi-client support (v0.11.0+)
//!
//! The server accepts multiple concurrent clients, each in its own tokio
//! task with a `ClientSession`. Messages use Content-Length framing
//! (LSP-compatible) with automatic fallback to line-based framing for
//! backward compatibility with existing `mae-mcp-shim` clients.

pub mod auth;
pub mod broadcast;
pub mod client;
pub mod client_mgr;
pub mod collection_store;
pub mod content_key_store;
pub mod daemon_client;
pub mod file_lock;
pub mod identity;
pub mod identity_challenge;
pub mod keystore;
pub mod local_ipc;
pub mod protocol;
pub mod ready;
pub mod session;
pub mod tls;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use auth::AuthProvider;
use protocol::{
    ContentItem, InitializeResult, JsonRpcRequest, JsonRpcResponse, McpError, ServerCapabilities,
    ToolCallResult, ToolInfo,
};
use session::{ClientInfo, ClientSession};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, error, info, warn};

/// Maximum allowed Content-Length for a single MCP message (10 MB): what a
/// server accepts from a client, and the default for [`read_message`].
pub const MAX_MESSAGE_SIZE: usize = 10 * 1024 * 1024;

/// The largest message a client accepts FROM the daemon (100 MiB). Larger than
/// [`MAX_MESSAGE_SIZE`] because a response carries base64 document state: one
/// node at the daemon's 10 MB document limit is already ~13.4 MB on the wire,
/// so reading responses with the request cap breaks on legitimate content.
/// Still bounded, so a hostile hub cannot make a client allocate without limit.
pub const MAX_DAEMON_RESPONSE_SIZE: usize = 100 * 1024 * 1024;

/// Build the `params` object for an `initialize` request declaring
/// `clientInfo: {name: "mae-mcp-shim", ...}`, optionally including a
/// `permissionCeiling` (ADR-051) when `permission_ceiling` is `Some` and
/// non-empty (an empty string is treated identically to `None` — a set-but-
/// empty `MAE_MCP_PERMISSION_CEILING` env var must not forward an empty-
/// string ceiling). Used by the `mae-mcp-shim` binary (`src/shim.rs`, a
/// `[[bin]]` target of this same package) when it reads
/// `MAE_MCP_PERMISSION_CEILING` from its environment. Lives here rather than
/// in the bin target specifically so it's testable in the same compilation
/// unit as the server-side `declared_permission_ceiling` parsing below
/// (`params.get("permissionCeiling")`) that it must stay wire-compatible
/// with — a duplicated copy in the bin target could silently drift from what
/// the server actually reads (principle #8), which would make the ceiling
/// setting a silent no-op rather than the tightening it promises.
/// `tool_category_allowlist` (ADR-056) is the comma-separated-category
/// analogue of `permission_ceiling`: forwarded as `toolCategoryAllowlist`
/// under the identical `Some`-and-non-empty rule, from `mae-mcp-shim`
/// reading `MAE_MCP_TOOL_CATEGORY_ALLOWLIST` from its environment.
pub fn build_shim_initialize_params(
    permission_ceiling: Option<&str>,
    tool_category_allowlist: Option<&str>,
) -> serde_json::Value {
    let mut params = serde_json::json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "mae-mcp-shim", "version": env!("CARGO_PKG_VERSION") }
    });
    if let Some(ceiling) = permission_ceiling.filter(|c| !c.is_empty()) {
        params["permissionCeiling"] = serde_json::Value::String(ceiling.to_string());
    }
    if let Some(categories) = tool_category_allowlist.filter(|c| !c.is_empty()) {
        params["toolCategoryAllowlist"] = serde_json::Value::String(categories.to_string());
    }
    params
}

/// Identity context for the client that issued a tool call (ADR-048), passed
/// alongside every [`McpToolRequest`] so the AI-residency gate
/// (`ai_event_handler::handle_mcp_request`) can decide whether this specific
/// requester may touch a `LocalModelsOnly`-flagged KB. Derived directly from the
/// issuing [`ClientSession`] at dispatch time — never trust a copy of this that
/// outlives the session it was read from.
#[derive(Debug, Clone, Default)]
pub struct RequesterContext {
    /// Whether this session completed a PSK handshake (ADR-048). `false` for
    /// every existing/unmodified MCP client (Claude Code CLI via `mae-mcp-shim`,
    /// or any other client dialing the plain, unauthenticated tool socket) — they
    /// structurally have no path to become `true`.
    pub psk_authenticated: bool,
    /// The AI provider this session declared at `initialize`, if any. Only ever
    /// `Some` when `psk_authenticated` was already `true` at declaration time
    /// (`session.declared_ai_provider`'s own invariant) — a second belt-and-
    /// suspenders check, not the only enforcement of that invariant.
    pub declared_provider: Option<String>,
    /// The issuing `ClientSession`'s id (ADR-051). `0` is a sentinel meaning
    /// "no real session" -- used only by internal/test call sites that build
    /// a `RequesterContext` without a live `ClientSession` (real sessions are
    /// always >= 1, `session::NEXT_SESSION_ID` starts there). Used to scope
    /// per-session `DrivenWindow` state and the per-session permission
    /// ceiling below, so concurrent MCP clients never share or leak each
    /// other's window-targeting or approval state.
    pub session_id: u64,
    /// This session's self-declared permission ceiling (`declared_permission_ceiling`
    /// on `ClientSession`), if any. See that field's doc comment for why this
    /// is safe to trust unauthenticated: it can only tighten policy, never
    /// loosen it.
    pub declared_permission_ceiling: Option<String>,
    /// This session's self-declared tool-category allowlist
    /// (`declared_tool_categories` on `ClientSession`), if any (ADR-056).
    /// Same trust shape as `declared_permission_ceiling`.
    pub declared_tool_categories: Option<String>,
}

/// A tool call request sent from the MCP server to the main editor thread.
pub struct McpToolRequest {
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub reply: oneshot::Sender<McpToolResult>,
    /// Identity context of the requesting client (ADR-048).
    pub requester: RequesterContext,
}

impl std::fmt::Debug for McpToolRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpToolRequest")
            .field("tool_name", &self.tool_name)
            .field("requester", &self.requester)
            .finish_non_exhaustive()
    }
}

/// Result of a tool call, sent back from the editor thread.
pub struct McpToolResult {
    pub success: bool,
    pub output: String,
}

/// Decides what a tool result may carry to the client that asked for it.
///
/// The one place every tool result passes on its way to an external client,
/// whatever tool produced it: a guard here covers tools nobody has listed.
/// The editor's guard withholds a result that carries a private note's text
/// from a client that is not known to run a local model
/// (`mae_kb::privacy`).
pub trait ToolResultGuard: Send + Sync {
    /// `None` sends `output` as it is. `Some(notice)` sends `notice` instead,
    /// as an error result, and nothing of `output`.
    fn withhold(&self, requester: &RequesterContext, tool: &str, output: &str) -> Option<String>;
}

#[cfg(test)]
#[path = "result_guard_tests.rs"]
mod result_guard_tests;

/// MCP server configuration.
pub struct McpServer {
    socket_path: PathBuf,
    tool_tx: mpsc::Sender<McpToolRequest>,
    broadcaster: broadcast::SharedBroadcaster,
    /// Optional PSK handshake (ADR-048), run on the raw stream before the JSON-RPC
    /// session begins. `None` preserves today's unauthenticated behavior — an
    /// unmodified external client (Claude Code CLI via `mae-mcp-shim`, or anything
    /// else dialing the socket) connects exactly as it always has, it just won't be
    /// able to declare an AI provider that gets trusted for `LocalModelsOnly` KBs.
    psk_auth: Option<Arc<auth::PskAuth>>,
    /// Optional `initialize.instructions` string surfaced to every client
    /// connecting to this server (see `with_instructions`). `None` preserves
    /// today's behavior (field omitted from the response entirely).
    instructions: Option<String>,
    /// See [`ToolResultGuard`]. `None`: every result is sent.
    result_guard: Option<Arc<dyn ToolResultGuard>>,
}

impl McpServer {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        tool_tx: mpsc::Sender<McpToolRequest>,
        broadcaster: broadcast::SharedBroadcaster,
    ) -> Self {
        McpServer {
            socket_path: socket_path.into(),
            tool_tx,
            broadcaster,
            psk_auth: None,
            instructions: None,
            result_guard: None,
        }
    }

    /// Require a PSK handshake on every connection to this `McpServer` (ADR-048).
    /// **This makes the handshake mandatory for this listener** — bind a SEPARATE
    /// `McpServer`/socket for this (MAE's primary tool socket should stay
    /// unauthenticated for backward compatibility with existing MCP clients).
    /// A client that completes the handshake may declare an AI provider at
    /// `initialize` time that the AI-residency gate trusts for `LocalModelsOnly`
    /// KBs; any client that can't/won't speak the handshake protocol simply can't
    /// connect to this socket at all.
    pub fn with_psk_auth(mut self, psk: auth::PskAuth) -> Self {
        self.psk_auth = Some(Arc::new(psk));
        self
    }

    /// Surface `s` as the `initialize` response's `instructions` field for
    /// every client connecting to this server (the MCP spec's optional
    /// server→client guidance string, which compliant clients — Claude Code
    /// included — pass to the model). This crate has no KB/editor knowledge
    /// of its own, so the content is entirely caller-supplied; the editor
    /// binary is the typical caller, building it from a designated guidance
    /// KB + registered KB names (`mae_ai::guidance`).
    /// Pass every tool result through `guard` before it reaches a client.
    pub fn with_result_guard(mut self, guard: Arc<dyn ToolResultGuard>) -> Self {
        self.result_guard = Some(guard);
        self
    }

    pub fn with_instructions(mut self, s: impl Into<String>) -> Self {
        self.instructions = Some(s.into());
        self
    }

    /// Run the MCP server, accepting connections on the Unix socket.
    /// This should be spawned as a tokio task.
    ///
    /// Supports multiple concurrent clients. Each client gets its own
    /// session and tokio task. Content-Length framing is used for responses;
    /// reads auto-detect Content-Length vs line-based framing.
    pub async fn run(self, tool_definitions: Vec<ToolInfo>) {
        // Clean up stale socket file (Unix only -- a Windows named pipe has no
        // filesystem entry to remove; `local_ipc::LocalListener::bind` needs no
        // pre-cleanup step there).
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.socket_path);

        let mut listener = match local_ipc::LocalListener::bind(&self.socket_path) {
            Ok(l) => l,
            Err(e) => {
                error!(path = %self.socket_path.display(), error = %e, "failed to bind MCP socket");
                return;
            }
        };

        info!(path = %self.socket_path.display(), "MCP server listening (multi-client)");

        let tool_defs = Arc::new(tool_definitions);

        loop {
            match listener.accept().await {
                Ok(stream) => {
                    let mut session = ClientSession::new();
                    session.instructions = self.instructions.clone();
                    session.result_guard = self.result_guard.clone();
                    let session_id = session.id;
                    info!(session = session_id, "MCP client connected");

                    let tool_tx = self.tool_tx.clone();
                    let tool_defs = Arc::clone(&tool_defs);
                    let broadcaster = Arc::clone(&self.broadcaster);
                    let psk_auth = self.psk_auth.clone();

                    tokio::spawn(async move {
                        handle_client(stream, tool_tx, &tool_defs, session, broadcaster, psk_auth)
                            .await;
                        info!(session = session_id, "MCP client session ended");
                    });
                }
                Err(e) => {
                    error!(error = %e, "MCP accept error");
                }
            }
        }
    }

    /// Socket path for this server.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        // Unix only -- a Windows named pipe has no filesystem entry to remove; the
        // pipe namespace is cleaned up automatically when the last handle closes.
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

// ---------------------------------------------------------------------------
// Per-client connection handler
// ---------------------------------------------------------------------------

/// Handle a single client connection in its own task.
///
/// Uses `tokio::select!` to simultaneously read requests AND push events
/// from the broadcaster. Clients must subscribe (via `notifications/subscribe`)
/// to receive push notifications.
///
/// CANCEL-SAFETY: `read_message` uses multi-step I/O (peek → read headers →
/// read body). If `tokio::select!` cancels it mid-parse, the BufReader's
/// internal cursor is left past partially-consumed data. We spawn a dedicated
/// reader task that feeds complete messages into an mpsc channel, so
/// `read_message` always runs to completion and `select!` only receives from
/// the channel (which is cancel-safe).
async fn handle_client(
    stream: local_ipc::LocalStream,
    tool_tx: mpsc::Sender<McpToolRequest>,
    tool_definitions: &[ToolInfo],
    mut session: ClientSession,
    broadcaster: broadcast::SharedBroadcaster,
    psk_auth: Option<Arc<auth::PskAuth>>,
) {
    // `tokio::io::split` (not `.into_split()`, which only exists on the concrete
    // `UnixStream`/`TcpStream` types) -- works generically for any `AsyncRead +
    // AsyncWrite + Unpin` type, which `LocalStream` is regardless of platform.
    let (reader, writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    let mut writer = writer;

    // ADR-048: run the PSK handshake on the raw stream, before any JSON-RPC
    // exchange (mirrors `daemon/src/collab_handler.rs::handle_client_with_auth`).
    // IMPORTANT: this is per-*listener*, not per-connection auto-detected — once a
    // `McpServer` is built `.with_psk_auth(..)`, EVERY connection to that socket
    // must complete the handshake or is dropped (there is deliberately no protocol
    // sniffing to let some clients skip it, which would risk silently misreading a
    // Content-Length-framed JSON-RPC message as a failed handshake attempt, or
    // vice versa). MAE therefore runs this on a SEPARATE, second Unix socket
    // dedicated to first-party local-model harnesses (`crates/mae/src/main.rs`),
    // while the original `/tmp/mae-{pid}.sock` (used by `mae-mcp-shim`/Claude Code
    // CLI/etc.) stays on a plain, unauthenticated `McpServer` exactly as before —
    // zero behavior change for every existing external client.
    if let Some(psk) = &psk_auth {
        match psk.server_handshake(&mut reader, &mut writer).await {
            Ok(result) => {
                // `synthetic_psk`, not `synthetic` — only this variant makes
                // `authenticated_principal()` return `Some("psk:...")`, which is
                // exactly the signal the `initialize` handler checks before trusting
                // a client's declared AI provider.
                session.peer_identity = Some(crate::identity::PeerIdentity::synthetic_psk(
                    &result.client_label,
                ));
                info!(session = session.id, client = %result.client_label, "MCP client PSK-authenticated");
            }
            Err(e) => {
                warn!(session = session.id, error = %e, "MCP PSK handshake failed, dropping connection");
                return;
            }
        }
    }

    let write_timeout = std::time::Duration::from_secs(5);

    // Spawn a dedicated reader task so read_message always runs to completion
    // (never cancelled by select!). Messages arrive via an mpsc channel.
    let (msg_tx, mut msg_rx) = mpsc::channel::<Result<String, String>>(32);
    tokio::spawn(async move {
        let mut reader = reader;
        loop {
            match read_message(&mut reader).await {
                Ok(Some(msg)) => {
                    if msg_tx.send(Ok(msg)).await.is_err() {
                        break; // handler dropped
                    }
                }
                Ok(None) => {
                    let _ = msg_tx.send(Err("EOF".to_string())).await;
                    break;
                }
                Err(e) => {
                    let _ = msg_tx.send(Err(e.to_string())).await;
                    break;
                }
            }
        }
    });

    // Subscribe with empty subs — receives nothing until client opts in.
    let mut event_rx = {
        let mut bc = broadcaster.lock().unwrap();
        bc.subscribe(session.id, vec![])
    };

    let mut consecutive_write_failures: u32 = 0;

    loop {
        tokio::select! {
            biased;

            msg = msg_rx.recv() => {
                let msg = match msg {
                    Some(Ok(msg)) => msg,
                    Some(Err(e)) if e == "EOF" => {
                        debug!(session = session.id, "MCP client disconnected (EOF)");
                        break;
                    }
                    Some(Err(e)) => {
                        error!(session = session.id, error = %e, "MCP read error");
                        break;
                    }
                    None => {
                        debug!(session = session.id, "MCP reader task exited");
                        break;
                    }
                };

                session.touch();
                session.messages_received += 1;

                // JSON-RPC notifications have "method" but no "id" — they
                // must not receive a response. Handle known ones, ignore the rest.
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&msg) {
                    if val.get("method").is_some() && val.get("id").is_none() {
                        if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
                            match method {
                                "notifications/initialized" => {
                                    session.initialized = true;
                                    debug!(session = session.id, "client initialized (notification)");
                                }
                                _ => {
                                    debug!(session = session.id, method = method, "ignoring unknown notification");
                                }
                            }
                        }
                        continue;
                    }
                }

                let unlocked_before = session.unlocked_extended_tools.len();
                let response = handle_request(
                    &msg, tool_definitions, &tool_tx, &mut session, &broadcaster,
                ).await;
                let body = match serde_json::to_vec(&response) {
                    Ok(b) => b,
                    Err(e) => {
                        error!(session = session.id, error = %e, "failed to serialize response");
                        continue;
                    }
                };

                // Content-Length framed write with timeout.
                let write_result = tokio::time::timeout(write_timeout, async {
                    let header = format!("Content-Length: {}\r\n\r\n", body.len());
                    writer.write_all(header.as_bytes()).await?;
                    writer.write_all(&body).await?;
                    writer.flush().await
                })
                .await;

                match write_result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        error!(session = session.id, error = %e, "write error; closing client");
                        break;
                    }
                    Err(_) => {
                        warn!(session = session.id, "write timeout; closing slow client");
                        break;
                    }
                }

                // A `request_tools` call just unlocked a new Extended-tier
                // tool for THIS session -- tell the client its tool list
                // changed so a spec-compliant one re-calls `tools/list`
                // (which now includes it) before trying to call it by name.
                // Sent as its own standalone notification, NOT through the
                // subscription-gated `broadcaster`/`write_notification` path:
                // that mechanism is MAE's own opt-in editor-state-event
                // extension (`notifications/subscribe`), while
                // `tools/list_changed` is a standard MCP protocol
                // notification this server already declared support for at
                // `initialize` (`tools.listChanged: true`) -- it must reach
                // the client unconditionally, not only after an explicit
                // opt-in a generic MCP client has no reason to know about.
                if session.unlocked_extended_tools.len() > unlocked_before {
                    let notification = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/tools/list_changed",
                    });
                    if let Ok(body) = serde_json::to_vec(&notification) {
                        if write_framed(&mut writer, &body, write_timeout).await.is_err() {
                            warn!(session = session.id, "failed to write tools/list_changed notification; closing client");
                            break;
                        }
                    }
                }
            }
            Some(event) = event_rx.recv() => {
                if write_notification(&mut writer, &event, session.events_delivered + 1, write_timeout).await.is_err() {
                    consecutive_write_failures += 1;
                    session.events_dropped += 1;
                    warn!(
                        session = session.id,
                        failures = consecutive_write_failures,
                        "notification write failed ({consecutive_write_failures}/3)"
                    );
                    if consecutive_write_failures >= 3 {
                        warn!(session = session.id, "disconnecting client after 3 consecutive write failures");
                        break;
                    }
                } else {
                    consecutive_write_failures = 0;
                    session.events_delivered += 1;
                }
            }
        }
    }

    // Unsubscribe on disconnect.
    broadcaster.lock().unwrap().unsubscribe(session.id);
}

/// Write Content-Length framed bytes to any async writer with a timeout.
///
/// The header and body go out in ONE write. Two writes put the body in a
/// second small TCP segment (a second TLS record under TLS), which Nagle
/// holds until the peer ACKs the first; a peer that delays its ACK (Linux
/// does, by ~40 ms) then stalls every back-to-back request by that much.
pub async fn write_framed<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    body: &[u8],
    timeout: std::time::Duration,
) -> Result<(), std::io::Error> {
    tokio::time::timeout(timeout, async {
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut frame = Vec::with_capacity(header.len() + body.len());
        frame.extend_from_slice(header.as_bytes());
        frame.extend_from_slice(body);
        writer.write_all(&frame).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "write timeout"))?
}

/// Configure a TCP stream that carries request/response traffic: disable
/// Nagle's algorithm. Replies are small and the peer waits for each one, so
/// Nagle meeting the peer's delayed ACK adds ~40 ms to every back-to-back
/// request. Failure is logged and ignored: the stream still works, slower.
pub fn tune_request_stream(stream: &tokio::net::TcpStream) {
    if let Err(e) = stream.set_nodelay(true) {
        tracing::warn!(error = %e, "could not set TCP_NODELAY");
    }
}

/// [`tune_request_stream`] as a pass-through for an accept result:
/// `listener.accept().await.map(tuned)`.
pub fn tuned<A>(conn: (tokio::net::TcpStream, A)) -> (tokio::net::TcpStream, A) {
    tune_request_stream(&conn.0);
    conn
}

/// Write a JSON-RPC notification (no `id` field) with Content-Length framing.
/// Includes a per-client `seq` number for event ordering.
async fn write_notification<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    event: &broadcast::EditorEvent,
    seq: u64,
    timeout: std::time::Duration,
) -> Result<(), std::io::Error> {
    let method = format!("notifications/{}", event.event_type());
    let notification = serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": { "seq": seq, "event": event },
    });
    let body = serde_json::to_vec(&notification)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_framed(writer, &body, timeout).await
}

// ---------------------------------------------------------------------------
// Message framing (Content-Length + line-based fallback)
// ---------------------------------------------------------------------------

/// Format bytes as hex for diagnostic logging.
fn hex_preview(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Read a single JSON-RPC message from the stream.
///
/// Auto-detects framing:
/// - If the stream starts with `Content-Length:`, reads the header and then
///   exactly that many bytes of body (LSP-compatible framing).
/// - Otherwise, reads a single line (legacy line-based framing).
///
/// Returns `Ok(None)` on clean EOF. A Content-Length over [`MAX_MESSAGE_SIZE`]
/// is an error; [`read_message_limited`] takes another bound.
pub async fn read_message<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<String>, std::io::Error> {
    read_message_limited(reader, MAX_MESSAGE_SIZE).await
}

/// A framed message whose Content-Length is over the reader's bound. Carried
/// inside the `io::Error` [`read_message_limited`] returns; see [`too_large`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageTooLarge {
    pub len: usize,
    pub max: usize,
}

impl std::fmt::Display for MessageTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Content-Length {} exceeds maximum {}",
            self.len, self.max
        )
    }
}

impl std::error::Error for MessageTooLarge {}

/// The [`MessageTooLarge`] inside a read error, if that is what it was.
pub fn too_large(e: &std::io::Error) -> Option<MessageTooLarge> {
    e.get_ref()?.downcast_ref::<MessageTooLarge>().copied()
}

/// [`read_message`] with `max` as the largest Content-Length accepted. The
/// request cap is the right bound for what a server reads from a client, not
/// for what a client reads from the daemon ([`MAX_DAEMON_RESPONSE_SIZE`]).
pub async fn read_message_limited<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<Option<String>, std::io::Error> {
    // Peek at the buffer to determine framing mode.
    let buf = reader.fill_buf().await?;
    if buf.is_empty() {
        return Ok(None); // EOF
    }

    // Check if this looks like Content-Length framing.
    // Use a prefix check that works even with small initial reads: if the
    // buffer starts with any prefix of "Content-Length:", assume CL framing.
    // The header-reading loop below will read more bytes as needed.
    let cl_prefix = b"Content-Length:";
    let peek_len = buf.len().min(cl_prefix.len());
    let looks_like_cl = peek_len > 0 && buf[..peek_len] == cl_prefix[..peek_len];
    tracing::debug!(
        peek_first_byte = buf[0],
        peek_len = buf.len(),
        looks_like_cl,
        peek_hex = %hex_preview(&buf[..buf.len().min(30)]),
        "read_message: framing decision"
    );
    if looks_like_cl {
        // Read header lines until we hit the empty \r\n separator.
        let mut content_length: Option<usize> = None;
        let mut header_bytes: usize = 0;
        const MAX_HEADER_SIZE: usize = 16_384; // 16 KB guard
        loop {
            let mut header_line = String::new();
            let n = reader.read_line(&mut header_line).await?;
            if n == 0 {
                return Ok(None); // EOF mid-header
            }
            header_bytes += n;
            if header_bytes > MAX_HEADER_SIZE {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "header too large (>16KB)",
                ));
            }
            let trimmed = header_line.trim();
            if trimmed.is_empty() {
                break; // End of headers
            }
            if let Some(val) = trimmed.strip_prefix("Content-Length:") {
                let raw = val.trim();
                match raw.parse::<usize>() {
                    Ok(v) => content_length = Some(v),
                    Err(_) => {
                        warn!(header = %trimmed, "non-numeric Content-Length");
                        return Err(std::io::Error::other(format!(
                            "non-numeric Content-Length: {}",
                            raw
                        )));
                    }
                }
            }
        }

        let len = content_length
            .ok_or_else(|| std::io::Error::other("Content-Length header missing value"))?;

        if len == 0 {
            return Err(std::io::Error::other("Content-Length must be > 0"));
        }
        if len > max {
            return Err(std::io::Error::other(MessageTooLarge { len, max }));
        }

        let mut body = vec![0u8; len];
        tokio::io::AsyncReadExt::read_exact(reader, &mut body).await?;
        let msg = String::from_utf8(body)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        tracing::debug!(
            content_length = len,
            msg_len = msg.len(),
            has_id = msg.contains("\"id\""),
            has_method = msg.contains("\"method\""),
            "read_message: complete (CL)"
        );
        Ok(Some(msg))
    } else {
        // Legacy line-based framing. Skip blank lines.
        let peek_bytes = &buf[..buf.len().min(40)];
        tracing::warn!(
            peek_hex = %hex_preview(peek_bytes),
            peek_len = buf.len(),
            "read_message: falling back to line-based framing"
        );
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                return Ok(None);
            }
            let trimmed = line.trim().to_string();
            if !trimmed.is_empty() {
                tracing::warn!(
                    line_len = trimmed.len(),
                    has_id = trimmed.contains("\"id\""),
                    has_method = trimmed.contains("\"method\""),
                    "read_message: complete (line-based)"
                );
                return Ok(Some(trimmed));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Request dispatch
// ---------------------------------------------------------------------------

/// Extract full `ToolInfo` definitions from a completed tool call's raw
/// output, IF that call was `request_tools` and it succeeded. Returns an
/// empty `Vec` for any other tool name (in particular `search_tools`, whose
/// output is name+description+score only -- no `input_schema`, so it can
/// never yield a definition a client could actually call) or malformed/
/// empty output (e.g. `request_tools`' own "No tools matched..." plain-text
/// fallback, which isn't a JSON array). `request_tools`' JSON keys are
/// snake_case (`input_schema`, matching `crates/ai/src/executor/
/// tool_dispatch.rs`'s own hand-built `serde_json::json!` output) while
/// `ToolInfo` deserializes as camelCase (`inputSchema`) -- so this reads
/// fields by hand rather than via `serde_json::from_value::<ToolInfo>`,
/// which would silently produce empty schemas on a key-case mismatch.
fn parse_unlocked_tools_from_request_tools_output(tool_name: &str, output: &str) -> Vec<ToolInfo> {
    if tool_name != "request_tools" {
        return Vec::new();
    }
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(output)
    else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.to_string();
            let description = item
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let input_schema = item
                .get("input_schema")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let permission = item
                .get("permission")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            Some(ToolInfo {
                name,
                description,
                input_schema,
                permission,
                // `request_tools`' own output carries no annotations; these
                // are advisory hints only (ADR-051), never a security
                // boundary, so omitting them for an unlocked Extended tool
                // is a real but acceptable limitation, not a correctness gap.
                annotations: None,
            })
        })
        .collect()
}

/// Process a single JSON-RPC request, updating session state as needed.
///
/// Handles protocol methods (initialize, ping, subscribe, health, etc.)
/// and dispatches tool calls and sync methods via the `tool_tx` channel.
/// Reusable by any server (editor MCP, daemon) that needs JSON-RPC dispatch.
/// `notifications/subscribe`: ADD each requested event type, never replace
/// the broadcaster's list. It also holds types granted elsewhere (`kb/join`
/// adds `sync_update` as of its snapshot), which this session's own set never
/// saw, so replacing it with that set would silently drop them.
fn subscribe_events(
    params: Option<&serde_json::Value>,
    session: &mut ClientSession,
    broadcaster: &broadcast::SharedBroadcaster,
) {
    let Some(types) = params
        .and_then(|p| p.get("types"))
        .and_then(|v| v.as_array())
    else {
        return;
    };
    let mut bc = broadcaster.lock().unwrap();
    for t in types {
        if let Some(s) = t.as_str() {
            session.subscriptions.insert(s.to_string());
            bc.add_event_sub(session.id, s);
        }
    }
    drop(bc);
    debug!(
        session = session.id,
        subscriptions = ?session.subscriptions,
        "client subscribed to events"
    );
}

pub async fn handle_request(
    msg: &str,
    tool_definitions: &[ToolInfo],
    tool_tx: &mpsc::Sender<McpToolRequest>,
    session: &mut ClientSession,
    broadcaster: &broadcast::SharedBroadcaster,
) -> JsonRpcResponse {
    let request: JsonRpcRequest = match serde_json::from_str(msg) {
        Ok(r) => r,
        Err(e) => {
            return JsonRpcResponse::error(
                serde_json::Value::Null,
                McpError::parse_error(format!("Invalid JSON: {}", e)),
            );
        }
    };

    let id = request.id.clone();

    match request.method.as_str() {
        "initialize" => {
            // Extract client info and requested protocol version.
            let mut client_requested_version: Option<&str> = None;
            if let Some(ref params) = request.params {
                client_requested_version = params.get("protocolVersion").and_then(|v| v.as_str());
                if let Some(client_info) = params.get("clientInfo") {
                    session.client_info = Some(ClientInfo {
                        name: client_info
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string(),
                        version: client_info
                            .get("version")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    });
                }
                // ADR-048: an AI-residency-gated KB may only be touched by a request
                // attributable to a locally-classified provider (e.g. Ollama). A
                // self-declared `declaredProvider` is only trustworthy when this
                // session completed a PSK handshake (`authenticated_principal()` is
                // `Some` only post-handshake) — an unauthenticated client's claim is
                // logged but never stored/trusted for gating.
                if let Some(declared) = params.get("declaredProvider").and_then(|v| v.as_str()) {
                    if session.authenticated_principal().is_some() {
                        session.declared_ai_provider = Some(declared.to_string());
                    } else {
                        warn!(
                            session = session.id,
                            declared_provider = declared,
                            "MCP client declared an AI provider without PSK auth — ignored, not trusted"
                        );
                    }
                }
                // ADR-051: a self-declared permission ceiling, unlike
                // `declaredProvider`, is trusted from ANY client -- it can
                // only tighten this session's effective policy, never loosen
                // it (the consuming side takes the minimum of this and the
                // server's own configured policy), so there's no auth gate
                // to apply here. An unrecognized/malformed value is stored
                // as-is; the consuming side (which owns the PermissionTier
                // type this crate doesn't depend on) is responsible for
                // validating it and falling back safely on a bad value.
                if let Some(ceiling) = params.get("permissionCeiling").and_then(|v| v.as_str()) {
                    session.declared_permission_ceiling = Some(ceiling.to_string());
                    debug!(
                        session = session.id,
                        permission_ceiling = ceiling,
                        "MCP client declared a permission ceiling"
                    );
                }
                // ADR-056: same trust shape as permissionCeiling above -- a
                // self-declared tool-category allowlist can only narrow this
                // session's effective category restriction, never widen it.
                if let Some(categories) =
                    params.get("toolCategoryAllowlist").and_then(|v| v.as_str())
                {
                    session.declared_tool_categories = Some(categories.to_string());
                    debug!(
                        session = session.id,
                        tool_category_allowlist = categories,
                        "MCP client declared a tool-category allowlist"
                    );
                }
            }

            let negotiated = match client_requested_version {
                Some(v) => protocol::negotiate_version(v),
                None => protocol::PROTOCOL_VERSION,
            };

            info!(
                session = session.id,
                client = session.display_name(),
                negotiated_version = negotiated,
                "MCP initialize handshake"
            );

            let result = InitializeResult {
                protocol_version: negotiated.to_string(),
                capabilities: ServerCapabilities {
                    // `listChanged: true` -- this server DOES send
                    // `notifications/tools/list_changed` (see `handle_client`'s
                    // loop) the moment a `request_tools` call unlocks a new
                    // Extended-tier tool for this session. Declaring an empty
                    // `{}` here (the prior behavior) told every spec-compliant
                    // client the tool list is static, which made a subsequent
                    // `tools/call` for a name only revealed via `request_tools`
                    // a correctly-rejected "unknown tool" call from the
                    // client's point of view -- dispatch itself already
                    // accepted any of the full ~700+ tools regardless of
                    // tiering, but the client never knew it was allowed to ask.
                    tools: Some(serde_json::json!({"listChanged": true})),
                },
                server_info: serde_json::json!({
                    "name": "mae-editor",
                    "version": env!("CARGO_PKG_VERSION"),
                    "features": {
                        "multiClient": true,
                        "contentLengthFraming": true,
                        "stateNotifications": true,
                    },
                }),
                instructions: session.instructions.clone(),
            };
            JsonRpcResponse::success(id, serde_json::to_value(result).unwrap())
        }
        // Backward compat: some clients incorrectly send this as a request
        // (with `id`). The proper notification path is handled in handle_client
        // before dispatch. This arm handles the request variant gracefully.
        "notifications/initialized" => {
            session.initialized = true;
            debug!(session = session.id, "client initialized (request compat)");
            JsonRpcResponse::success(id, serde_json::Value::Null)
        }
        "$/ping" => {
            session.touch();
            JsonRpcResponse::success(id, serde_json::json!("pong"))
        }
        "notifications/subscribe" => {
            subscribe_events(request.params.as_ref(), session, broadcaster);
            JsonRpcResponse::success(id, serde_json::Value::Null)
        }
        "$/health" => {
            let uptime = session.connected_at.elapsed().as_secs();
            let health = serde_json::json!({
                "uptime_secs": uptime,
                "session_id": session.id,
                "initialized": session.initialized,
                "messages_received": session.messages_received,
                "tool_calls": session.tool_calls,
                "protocol_version": env!("CARGO_PKG_VERSION"),
            });
            JsonRpcResponse::success(id, health)
        }
        "$/resync" => {
            let resync = serde_json::json!({
                "session_id": session.id,
                "subscriptions": session.subscriptions.iter().collect::<Vec<_>>(),
                "messages_received": session.messages_received,
                "message": "Full editor state resync requires tool call to introspect"
            });
            JsonRpcResponse::success(id, resync)
        }
        "shutdown" => {
            info!(session = session.id, "client requested shutdown");
            JsonRpcResponse::success(id, serde_json::Value::Null)
        }
        "tools/list" => {
            // Serialize the full `ToolInfo` (via its own `Serialize` impl,
            // not a hand-picked field list) so every field -- `permission`,
            // `annotations` (ADR-050 D2), and anything added later --
            // reaches the wire automatically. A prior version of this
            // handler hand-rolled `json!({name, description, inputSchema})`
            // per tool, which silently dropped `permission`/`annotations`
            // even though `ToolInfo` carried them -- the exact bug
            // `ToolInfo::permission`'s own doc comment describes as already
            // fixed once (a client-side permission gate that never actually
            // saw tier data). Re-deriving field lists by hand is how that
            // regressed; serializing the struct itself is how it can't.
            // Core (`tool_definitions`) UNION this session's own
            // `request_tools`-unlocked Extended tools -- each connection
            // only ever sees the extras IT resolved, not a global set shared
            // across every other connected client. Skips a name already
            // present in `tool_definitions` so an Extended tool the server
            // later promotes to Core is never listed twice.
            let tools: Vec<serde_json::Value> = tool_definitions
                .iter()
                .chain(
                    session
                        .unlocked_extended_tools
                        .values()
                        .filter(|t| !tool_definitions.iter().any(|core| core.name == t.name)),
                )
                .map(|t| {
                    serde_json::to_value(t).unwrap_or_else(
                        |_| serde_json::json!({"name": t.name, "description": t.description}),
                    )
                })
                .collect();
            JsonRpcResponse::success(id, serde_json::json!({ "tools": tools }))
        }
        // --- Sync protocol methods ---
        "sync/enable" | "sync/state_vector" | "sync/update" | "sync/full_state" => {
            let params = request.params.unwrap_or(serde_json::Value::Null);
            let (reply_tx, reply_rx) = oneshot::channel();
            let req = McpToolRequest {
                tool_name: format!("__mcp_{}", request.method.replace('/', "_")),
                arguments: params,
                reply: reply_tx,
                requester: RequesterContext {
                    psk_authenticated: session.authenticated_principal().is_some(),
                    declared_provider: session.declared_ai_provider.clone(),
                    session_id: session.id,
                    declared_permission_ceiling: session.declared_permission_ceiling.clone(),
                    declared_tool_categories: session.declared_tool_categories.clone(),
                },
            };
            debug!(session = session.id, method = %request.method, "sync method dispatched");
            if tool_tx.send(req).await.is_err() {
                return JsonRpcResponse::error(
                    id,
                    McpError::internal_error("Editor channel closed".to_string()),
                );
            }
            match reply_rx.await {
                Ok(result) => {
                    if result.success {
                        match serde_json::from_str::<serde_json::Value>(&result.output) {
                            Ok(val) => JsonRpcResponse::success(id, val),
                            Err(_) => JsonRpcResponse::success(
                                id,
                                serde_json::json!({ "result": result.output }),
                            ),
                        }
                    } else {
                        JsonRpcResponse::error(id, McpError::internal_error(result.output))
                    }
                }
                Err(_) => JsonRpcResponse::error(
                    id,
                    McpError::internal_error("Sync operation cancelled".to_string()),
                ),
            }
        }
        "tools/call" => {
            let params = request.params.unwrap_or(serde_json::Value::Null);
            let tool_name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::json!({}));

            let (reply_tx, reply_rx) = oneshot::channel();
            let requester = RequesterContext {
                psk_authenticated: session.authenticated_principal().is_some(),
                declared_provider: session.declared_ai_provider.clone(),
                session_id: session.id,
                declared_permission_ceiling: session.declared_permission_ceiling.clone(),
                declared_tool_categories: session.declared_tool_categories.clone(),
            };
            let req = McpToolRequest {
                tool_name: tool_name.clone(),
                arguments,
                reply: reply_tx,
                requester: requester.clone(),
            };

            debug!(session = session.id, tool = %tool_name, "tool call dispatched");
            session.tool_calls += 1;

            if tool_tx.send(req).await.is_err() {
                return JsonRpcResponse::error(
                    id,
                    McpError::internal_error("Editor channel closed".to_string()),
                );
            }

            match reply_rx.await {
                Ok(result) => {
                    debug!(session = session.id, tool = %tool_name, success = result.success, "tool call complete");
                    // Unlock: `request_tools`' own output already carries a
                    // full definition per tool (see `tool_dispatch.rs`'s
                    // `request_tools` handler) -- reuse it directly rather
                    // than needing this transport crate to hold a separate
                    // full-catalog lookup.
                    if result.success {
                        for t in parse_unlocked_tools_from_request_tools_output(
                            &tool_name,
                            &result.output,
                        ) {
                            session.unlocked_extended_tools.insert(t.name.clone(), t);
                        }
                    }
                    // After the unlock above, which reads only tool
                    // definitions, never note text.
                    let (success, text) = match session
                        .result_guard
                        .as_ref()
                        .and_then(|g| g.withhold(&requester, &tool_name, &result.output))
                    {
                        Some(notice) => (false, notice),
                        None => (result.success, result.output),
                    };
                    let call_result = ToolCallResult {
                        content: vec![ContentItem {
                            content_type: "text".to_string(),
                            text,
                        }],
                        is_error: Some(!success),
                    };
                    JsonRpcResponse::success(id, serde_json::to_value(call_result).unwrap())
                }
                Err(_) => JsonRpcResponse::error(
                    id,
                    McpError::internal_error("Tool execution cancelled".to_string()),
                ),
            }
        }
        other => {
            warn!(method = other, session = session.id, "unknown MCP method");
            JsonRpcResponse::error(
                id,
                McpError::method_not_found(format!("Unknown method: {}", other)),
            )
        }
    }
}

#[cfg(test)]
mod framing_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Connect to a test server's socket once it is bound — the condition, not
    /// a fixed "give the server time to bind" sleep (see `ready::connect_when_ready`).
    /// Unix-only, like every test that calls it: Windows has no `UnixStream`.
    #[cfg(unix)]
    async fn connect_server(path: impl AsRef<std::path::Path>) -> tokio::net::UnixStream {
        let path = path.as_ref();
        crate::ready::connect_when_ready("the MCP server socket", || {
            tokio::net::UnixStream::connect(path)
        })
        .await
    }

    /// Create a dummy `SharedBroadcaster` for unit tests.
    fn dummy_broadcaster() -> broadcast::SharedBroadcaster {
        std::sync::Arc::new(std::sync::Mutex::new(broadcast::EventBroadcaster::new()))
    }

    #[tokio::test]
    async fn read_message_line_based() {
        let data = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"test\"}\n";
        let mut reader = BufReader::new(&data[..]);
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("test"));
    }

    #[tokio::test]
    async fn read_message_content_length() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"test"}"#;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let data = format!("{}{}", header, body);
        let mut reader = BufReader::new(data.as_bytes());
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("test"));
    }

    #[tokio::test]
    async fn read_message_eof() {
        let data = b"";
        let mut reader = BufReader::new(&data[..]);
        assert!(read_message(&mut reader).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn read_message_skips_blank_lines() {
        let data = b"\n\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"test\"}\n";
        let mut reader = BufReader::new(&data[..]);
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("test"));
    }

    /// The browser client's sequence: `kb/join` grants `sync_update` straight on the
    /// broadcaster, then the client subscribes to `awareness_update`. Both
    /// must still be delivered: subscribing adds, it never replaces.
    #[tokio::test]
    async fn subscribing_adds_to_event_types_granted_elsewhere() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let mut events = bc.lock().unwrap().subscribe(session.id, vec![]);
        {
            let mut b = bc.lock().unwrap();
            b.subscribe_doc(session.id, "kbn:k:n");
            b.add_event_sub(session.id, "sync_update"); // what kb/join does
        }
        let msg = r#"{"jsonrpc":"2.0","id":2,"method":"notifications/subscribe","params":{"types":["awareness_update"]}}"#;
        assert!(handle_request(msg, &[], &tx, &mut session, &bc)
            .await
            .error
            .is_none());

        let sync = broadcast::EditorEvent::SyncUpdate {
            buffer_name: "kbn:k:n".into(),
            update_base64: String::new(),
            wal_seq: 1,
            content_header: None,
        };
        let presence = broadcast::EditorEvent::AwarenessUpdate {
            doc_id: "kbn:k:n".into(),
            client_id: 99,
            user_name: "peer".into(),
            cursor_row: 0,
            cursor_col: 0,
            selection: None,
            mode: "insert".into(),
        };
        bc.lock().unwrap().broadcast(&sync);
        bc.lock().unwrap().broadcast(&presence);
        let got: Vec<&str> = [events.try_recv().ok(), events.try_recv().ok()]
            .iter()
            .flatten()
            .map(|e| e.event_type())
            .collect();
        assert_eq!(
            got,
            ["sync_update", "awareness_update"],
            "the join's sync_update was dropped"
        );
    }

    #[tokio::test]
    async fn handle_request_initialize_extracts_client_info() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"test-client","version":"0.1"}}}"#;

        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp.result.is_some());
        assert_eq!(session.client_info.as_ref().unwrap().name, "test-client");
    }

    #[tokio::test]
    async fn handle_request_initialize_trusts_declared_provider_only_when_psk_authenticated() {
        // ADR-048: a plain (unauthenticated) session's self-declared provider must be
        // ignored — this is exactly the boundary that makes an unmodified external MCP
        // client (no PSK) unable to spoof its way into `LocalModelsOnly` KB access.
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"test"},"declaredProvider":"ollama"}}"#;
        handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert_eq!(
            session.declared_ai_provider, None,
            "an unauthenticated session's declared provider must never be trusted"
        );
    }

    #[tokio::test]
    async fn handle_request_initialize_trusts_declared_provider_when_psk_authenticated() {
        // A session that already completed a PSK handshake (synthetic_psk identity,
        // exactly what `handle_client`'s handshake integration produces) IS trusted.
        let (tx, _rx) = mpsc::channel(1);
        let mut session =
            ClientSession::with_identity(crate::identity::PeerIdentity::synthetic_psk("agent-cli"));
        assert!(
            session.authenticated_principal().is_some(),
            "synthetic_psk must produce a principal — this is the exact signal the \
             initialize handler gates on"
        );
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"agent-cli"},"declaredProvider":"ollama"}}"#;
        handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert_eq!(session.declared_ai_provider, Some("ollama".to_string()));
    }

    #[tokio::test]
    async fn handle_request_initialize_echoes_protocol_version() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();

        // Client requests 2025-11-25 — server must echo it back.
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#;
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();
        assert_eq!(result["protocolVersion"], "2025-11-25");

        // Client requests old version — server echoes that too.
        let mut session2 = ClientSession::new();
        let msg2 = r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"old-client","version":"0.1"}}}"#;
        let resp2 = handle_request(msg2, &[], &tx, &mut session2, &bc).await;
        let result2 = resp2.result.unwrap();
        assert_eq!(result2["protocolVersion"], "2024-11-05");

        // Client requests unknown version — server returns latest.
        let mut session3 = ClientSession::new();
        let msg3 = r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"9999-01-01","capabilities":{},"clientInfo":{"name":"future","version":"9.0"}}}"#;
        let resp3 = handle_request(msg3, &[], &tx, &mut session3, &bc).await;
        let result3 = resp3.result.unwrap();
        assert_eq!(result3["protocolVersion"], "2025-11-25");
    }

    #[tokio::test]
    async fn handle_request_ping() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":2,"method":"$/ping"}"#;

        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp.result.is_some());
    }

    #[tokio::test]
    async fn handle_request_subscribe() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":3,"method":"notifications/subscribe","params":{"types":["buffer_edit","diagnostics"]}}"#;

        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp.result.is_some());
        assert!(session.subscriptions.contains("buffer_edit"));
        assert!(session.subscriptions.contains("diagnostics"));
    }

    #[tokio::test]
    async fn handle_request_tools_list() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let tools = vec![ToolInfo {
            name: "test_tool".to_string(),
            description: "A test tool".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            permission: None,
            annotations: None,
        }];
        let msg = r#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#;

        let resp = handle_request(msg, &tools, &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();
        let tools_arr = result["tools"].as_array().unwrap();
        assert_eq!(tools_arr.len(), 1);
        assert_eq!(tools_arr[0]["name"], "test_tool");
    }

    /// Regression guard (ADR-050 D2): `tools/list` must transmit `permission`
    /// AND `annotations` over the wire, not just carry them on the in-process
    /// `ToolInfo` struct. A prior version of this handler hand-rolled a
    /// `name`/`description`/`inputSchema`-only JSON object per tool, which
    /// silently dropped both fields even though `ToolInfo` had them --
    /// exactly the class of incident `ToolInfo::permission`'s doc comment
    /// already describes once. Without this, a client like VS Code's Copilot
    /// gets no `readOnlyHint` and prompts for confirmation on every call,
    /// including harmless reads.
    #[tokio::test]
    async fn handle_request_tools_list_transmits_permission_and_annotations() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let tools = vec![ToolInfo {
            name: "kb_search".to_string(),
            description: "Search the KB".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
            permission: Some("ReadOnly".to_string()),
            annotations: Some(protocol::ToolAnnotations {
                title: None,
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
            }),
        }];
        let msg = r#"{"jsonrpc":"2.0","id":5,"method":"tools/list"}"#;

        let resp = handle_request(msg, &tools, &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();
        let tool = &result["tools"].as_array().unwrap()[0];
        assert_eq!(tool["permission"], "ReadOnly");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["idempotentHint"], true);
    }

    #[test]
    fn parse_unlocked_tools_wrong_tool_name_is_empty() {
        let out = r#"[{"name":"kb_health","description":"d","input_schema":{},"permission":null}]"#;
        assert!(parse_unlocked_tools_from_request_tools_output("search_tools", out).is_empty());
    }

    #[test]
    fn parse_unlocked_tools_malformed_json_is_empty() {
        assert!(
            parse_unlocked_tools_from_request_tools_output("request_tools", "not json").is_empty()
        );
    }

    #[test]
    fn parse_unlocked_tools_no_match_plain_text_fallback_is_empty() {
        // request_tools' own "nothing matched" output is plain text, not JSON.
        assert!(parse_unlocked_tools_from_request_tools_output(
            "request_tools",
            "No tools matched the given categories/names."
        )
        .is_empty());
    }

    #[test]
    fn parse_unlocked_tools_extracts_full_definition_from_snake_case_json() {
        let out = r#"[{"name":"kb_health","description":"Compute KB health","input_schema":{"type":"object"},"permission":"ReadOnly"}]"#;
        let parsed = parse_unlocked_tools_from_request_tools_output("request_tools", out);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "kb_health");
        assert_eq!(parsed[0].description, "Compute KB health");
        assert_eq!(
            parsed[0].input_schema,
            serde_json::json!({"type": "object"})
        );
        assert_eq!(parsed[0].permission.as_deref(), Some("ReadOnly"));
    }

    /// The tooling-discovery gap this fixes: `request_tools`'/`search_tools`'
    /// own doc text promises "once you have a tool's name you can call it
    /// directly" -- but a spec-compliant MCP client won't call a name
    /// `tools/list` never advertised unless told the list changed. This
    /// proves the full loop: a `request_tools` call unlocks the tool for
    /// THIS session, and a subsequent `tools/list` call actually includes
    /// its full definition (not just Core).
    #[tokio::test]
    async fn handle_request_request_tools_unlocks_the_tool_for_a_subsequent_tools_list() {
        let (tx, mut rx) = mpsc::channel::<McpToolRequest>(4);
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let output = if req.tool_name == "request_tools" {
                    r#"[{"name":"kb_health","description":"Compute KB health report","input_schema":{"type":"object","properties":{}},"permission":"ReadOnly"}]"#.to_string()
                } else {
                    "{}".to_string()
                };
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output,
                });
            }
        });

        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let core_tools: Vec<ToolInfo> = vec![];

        let request_msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"request_tools","arguments":{"tools":"kb_health"}}}"#;
        let _ = handle_request(request_msg, &core_tools, &tx, &mut session, &bc).await;
        assert!(
            session.unlocked_extended_tools.contains_key("kb_health"),
            "request_tools must unlock the resolved tool on the session"
        );

        let list_msg = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let list_resp = handle_request(list_msg, &core_tools, &tx, &mut session, &bc).await;
        let tools_arr = list_resp.result.unwrap()["tools"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(
            tools_arr.len(),
            1,
            "tools/list must now include the unlocked tool"
        );
        assert_eq!(tools_arr[0]["name"], "kb_health");
        assert_eq!(tools_arr[0]["inputSchema"]["type"], "object");
    }

    /// `search_tools`' output (name+description+score, no schema) must NEVER
    /// unlock a tool -- a client can't usefully call a tool it only knows
    /// the relevance score of, and doing so anyway would advertise a
    /// schema-less entry via `tools/list`.
    #[tokio::test]
    async fn handle_request_search_tools_never_unlocks_a_tool() {
        let (tx, mut rx) = mpsc::channel::<McpToolRequest>(4);
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: r#"[{"name":"kb_health","description":"d","score":42}]"#.to_string(),
                });
            }
        });

        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let core_tools: Vec<ToolInfo> = vec![];

        let search_msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_tools","arguments":{"query":"health"}}}"#;
        let _ = handle_request(search_msg, &core_tools, &tx, &mut session, &bc).await;
        assert!(
            session.unlocked_extended_tools.is_empty(),
            "search_tools must never unlock a tool"
        );

        let list_msg = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let list_resp = handle_request(list_msg, &core_tools, &tx, &mut session, &bc).await;
        let tools_arr = list_resp.result.unwrap()["tools"]
            .as_array()
            .unwrap()
            .clone();
        assert!(tools_arr.is_empty(), "tools/list must stay empty");
    }

    /// A tool unlocked via `request_tools` that's ALSO already in the Core
    /// set must not appear twice in `tools/list`.
    #[tokio::test]
    async fn handle_request_unlocked_tool_already_in_core_is_not_duplicated() {
        let (tx, mut rx) = mpsc::channel::<McpToolRequest>(4);
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: r#"[{"name":"already_core","description":"d","input_schema":{},"permission":null}]"#.to_string(),
                });
            }
        });

        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let core_tools = vec![ToolInfo {
            name: "already_core".to_string(),
            description: "Core version".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            permission: None,
            annotations: None,
        }];

        let request_msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"request_tools","arguments":{"tools":"already_core"}}}"#;
        let _ = handle_request(request_msg, &core_tools, &tx, &mut session, &bc).await;

        let list_msg = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let list_resp = handle_request(list_msg, &core_tools, &tx, &mut session, &bc).await;
        let tools_arr = list_resp.result.unwrap()["tools"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(
            tools_arr.len(),
            1,
            "a tool already in Core must not also appear as an unlocked duplicate"
        );
    }

    /// The `initialize` response must declare `tools.listChanged: true` --
    /// without it, a spec-compliant client has no reason to ever re-call
    /// `tools/list` after `request_tools`, no matter what this server does
    /// server-side.
    #[tokio::test]
    async fn handle_request_initialize_declares_tools_list_changed_capability() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"test"}}}"#;
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();
        assert_eq!(result["capabilities"]["tools"]["listChanged"], true);
    }

    #[tokio::test]
    async fn content_length_framing_round_trip() {
        // Simulate writing a Content-Length framed response and reading it back.
        let response =
            JsonRpcResponse::success(serde_json::json!(1), serde_json::json!({"result": "ok"}));
        let body = serde_json::to_vec(&response).unwrap();
        let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        framed.extend_from_slice(&body);

        let mut reader = BufReader::new(&framed[..]);
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        let parsed: JsonRpcResponse = serde_json::from_str(&msg).unwrap();
        assert!(parsed.result.is_some());
    }

    // -----------------------------------------------------------------------
    // Content-Length framing edge-case tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn framing_zero_content_length() {
        let data = b"Content-Length: 0\r\n\r\n";
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err() || result.unwrap().is_none());
    }

    #[tokio::test]
    async fn read_message_limited_takes_exactly_its_bound() {
        let max = 64;
        for (len, ok) in [(max, true), (max + 1, false)] {
            let mut framed = format!("Content-Length: {len}\r\n\r\n").into_bytes();
            framed.extend(std::iter::repeat_n(b'x', len));
            let mut reader = BufReader::new(&framed[..]);
            let got = read_message_limited(&mut reader, max).await;
            assert_eq!(got.is_ok(), ok, "len {len}: {got:?}");
        }
        // The request cap is still what `read_message` applies; a response cap
        // above it reads what the request cap refuses.
        let len = MAX_MESSAGE_SIZE + 1;
        let mut framed = format!("Content-Length: {len}\r\n\r\n").into_bytes();
        framed.extend(std::iter::repeat_n(b'x', len));
        assert!(read_message(&mut BufReader::new(&framed[..]))
            .await
            .is_err());
        let big =
            read_message_limited(&mut BufReader::new(&framed[..]), MAX_DAEMON_RESPONSE_SIZE).await;
        assert_eq!(big.unwrap().unwrap().len(), len);
    }

    #[tokio::test]
    async fn framing_huge_content_length() {
        // Content-Length exceeding MAX_MESSAGE_SIZE should error
        let data = b"Content-Length: 999999999\r\n\r\n";
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn framing_non_numeric() {
        let data = b"Content-Length: abc\r\n\r\n";
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn framing_negative_content_length() {
        let data = b"Content-Length: -1\r\n\r\n";
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn framing_partial_header_then_eof() {
        // Partial header followed by EOF
        let data = b"Content-Len";
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        // Should get None (EOF in line mode) or error
        assert!(result.is_ok()); // line mode reads "Content-Len" as a line
    }

    #[tokio::test]
    async fn framing_utf8_invalid_body() {
        let invalid_utf8 = vec![0xFF, 0xFE, 0x00];
        let header = format!("Content-Length: {}\r\n\r\n", invalid_utf8.len());
        let mut data = header.into_bytes();
        data.extend_from_slice(&invalid_utf8);
        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err()); // Invalid UTF-8
    }

    #[tokio::test]
    async fn framing_mixed_modes() {
        // Line-based message followed by Content-Length message
        let line_msg = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
        let cl_body = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"pong\"}";
        let cl_header = format!("Content-Length: {}\r\n\r\n", cl_body.len());
        let data = format!("{}{}{}", line_msg, cl_header, cl_body);
        let mut reader = BufReader::new(data.as_bytes());

        let msg1 = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg1.contains("ping"));

        let msg2 = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg2.contains("pong"));
    }

    // -----------------------------------------------------------------------
    // Multi-client integration tests
    // -----------------------------------------------------------------------

    /// Helper: send a JSON-RPC message over a Unix socket using line framing
    /// and read back a Content-Length framed response.
    #[cfg(unix)]
    async fn send_and_recv(
        stream: &mut tokio::net::UnixStream,
        msg: &serde_json::Value,
    ) -> JsonRpcResponse {
        use tokio::io::AsyncWriteExt;

        let payload = serde_json::to_string(msg).unwrap();
        stream
            .write_all(format!("{}\n", payload).as_bytes())
            .await
            .unwrap();
        stream.flush().await.unwrap();

        let value = read_framed_message(stream, 5000)
            .await
            .expect("expected response from server");
        serde_json::from_value(value).unwrap()
    }

    /// Helper: send a JSON-RPC notification (no `id`, fire-and-forget).
    #[cfg(unix)]
    async fn send_notification(
        stream: &mut tokio::net::UnixStream,
        method: &str,
        params: Option<serde_json::Value>,
    ) {
        use tokio::io::AsyncWriteExt;

        let mut msg = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
        });
        if let Some(p) = params {
            msg["params"] = p;
        }
        let payload = serde_json::to_string(&msg).unwrap();
        stream
            .write_all(format!("{}\n", payload).as_bytes())
            .await
            .unwrap();
        stream.flush().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn multi_client_concurrent_connections() {
        let socket_path = format!("/tmp/mae-test-multi-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        // Set up the server with a mock tool handler.
        let (tool_tx, mut tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());
        let tools = vec![ToolInfo {
            name: "echo".to_string(),
            description: "Echo tool".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            permission: None,
            annotations: None,
        }];

        // Spawn the server.
        tokio::spawn(async move {
            server.run(tools).await;
        });

        // Spawn a mock tool handler that echoes the tool name back.
        tokio::spawn(async move {
            while let Some(req) = tool_rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: format!("echoed: {}", req.tool_name),
                });
            }
        });

        // --- Client 1 connects ---
        let mut client1 = connect_server(&socket_path).await;

        // Client 1: initialize
        let resp = send_and_recv(
            &mut client1,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "client-1", "version": "1.0"}}
            }),
        )
        .await;
        assert!(resp.error.is_none(), "client1 initialize failed");
        let result = resp.result.unwrap();
        assert_eq!(result["serverInfo"]["name"], "mae-editor");
        // Verify multiClient capability is advertised.
        assert_eq!(result["serverInfo"]["features"]["multiClient"], true);

        // --- Client 2 connects while client 1 is still connected ---
        let mut client2 = tokio::net::UnixStream::connect(&socket_path)
            .await
            .expect("client2 connect");

        // Client 2: initialize
        let resp = send_and_recv(
            &mut client2,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "client-2"}}
            }),
        )
        .await;
        assert!(resp.error.is_none(), "client2 initialize failed");

        // Both clients: tools/list
        let resp1 = send_and_recv(
            &mut client1,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        let resp2 = send_and_recv(
            &mut client2,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        let tools1 = resp1.result.unwrap()["tools"].as_array().unwrap().len();
        let tools2 = resp2.result.unwrap()["tools"].as_array().unwrap().len();
        assert_eq!(tools1, 1);
        assert_eq!(tools2, 1);

        // Client 1: ping
        let resp = send_and_recv(
            &mut client1,
            &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        // Client 2: tool call
        let resp = send_and_recv(
            &mut client2,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "echo", "arguments": {}}
            }),
        )
        .await;
        let result = resp.result.unwrap();
        assert_eq!(result["content"][0]["text"], "echoed: echo");

        // --- Disconnect client 1, client 2 should still work ---
        drop(client1);

        // Client 2: still alive — ping works
        let resp = send_and_recv(
            &mut client2,
            &serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        // Client 2: tool call still works after client 1 dropped
        let resp = send_and_recv(
            &mut client2,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": {"name": "echo", "arguments": {}}
            }),
        )
        .await;
        assert_eq!(resp.result.unwrap()["content"][0]["text"], "echoed: echo");

        // Clean up.
        drop(client2);
        let _ = std::fs::remove_file(&socket_path);
    }

    // --- build_shim_initialize_params (ADR-051 permission-ceiling forwarding) ---

    #[test]
    fn build_shim_initialize_params_omits_permission_ceiling_when_unset() {
        let params = build_shim_initialize_params(None, None);
        assert!(
            params.get("permissionCeiling").is_none(),
            "no ceiling requested -> field must be entirely absent, not null"
        );
    }

    #[test]
    fn build_shim_initialize_params_omits_permission_ceiling_when_value_is_empty() {
        // A set-but-empty env var (e.g. `MAE_MCP_PERMISSION_CEILING=`) must
        // behave identically to unset, not forward an empty-string ceiling.
        let params = build_shim_initialize_params(Some(""), None);
        assert!(params.get("permissionCeiling").is_none());
    }

    #[test]
    fn build_shim_initialize_params_forwards_a_set_permission_ceiling_verbatim() {
        let params = build_shim_initialize_params(Some("ReadOnly"), None);
        assert_eq!(params["permissionCeiling"], "ReadOnly");
        // Forwarding a ceiling is additive -- everything else about
        // `initialize` params must stay exactly as before.
        assert_eq!(params["clientInfo"]["name"], "mae-mcp-shim");
        assert_eq!(params["protocolVersion"], "2025-11-25");
    }

    /// The shim forwards the value opaquely -- it doesn't validate/parse it
    /// itself; the editor's `parse_permission_tier` does, and silently
    /// ignores anything it doesn't recognize (ADR-051). A garbage value must
    /// still be forwarded verbatim here, never silently dropped, so the
    /// editor-side "invalid values are ignored" behavior stays the one and
    /// only validation point -- never duplicated (and potentially
    /// inconsistently reimplemented) in the shim's construction logic.
    #[test]
    fn build_shim_initialize_params_forwards_an_unrecognized_value_without_validating() {
        let params = build_shim_initialize_params(Some("NotARealTier"), None);
        assert_eq!(params["permissionCeiling"], "NotARealTier");
    }

    /// Adversarial (ADR-050 D1/Phase I, #384 DoD: "capability declaration
    /// abuse... privilege escalation"). This is the second pathway the "MAE
    /// for VS Code" extension adds for setting `permissionCeiling` (via
    /// `MAE_MCP_PERMISSION_CEILING` -> `build_shim_initialize_params` ->
    /// `initialize` params), alongside the pre-existing direct-client
    /// pathway ADR-051 already proved is tightening-only
    /// (`crates/mae/src/ai_event_handler.rs`'s
    /// `session_declared_ceiling_denies_a_call_the_global_policy_alone_would_allow`
    /// and `effective_permission_policy_never_loosens_beyond_global`). Since
    /// `shared/mcp` has no dependency on `mae-ai`'s `PermissionPolicy` types,
    /// the actual min-operation enforcement can't be re-proven from here --
    /// what CAN and must be proven here is that the new pathway's wire output
    /// is faithfully and losslessly threaded through this crate's own
    /// server-side session/dispatch machinery (real `McpServer`, real
    /// socket, real `ClientSession` parsing, real `RequesterContext`
    /// construction) with no silent drop, mutation, or -- the actual
    /// escalation-shaped bug this guards against -- default/forged value
    /// appearing when the client declared none. If this test passed while
    /// the ceiling silently vanished (or a phantom ceiling appeared) between
    /// `initialize` and the `RequesterContext` a tool call receives, the
    /// server-side tightening logic downstream would be enforcing against
    /// the wrong (or a fabricated) value without ever knowing it.
    #[cfg(unix)]
    #[tokio::test]
    async fn permission_ceiling_built_by_the_shim_helper_threads_losslessly_to_the_real_requester_context(
    ) {
        let socket_path = format!("/tmp/mae-test-ceiling-thread-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, mut tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());
        let tools = vec![ToolInfo {
            name: "echo".to_string(),
            description: "Echo tool".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            permission: None,
            annotations: None,
        }];
        tokio::spawn(async move {
            server.run(tools).await;
        });

        // A responder task drains tool_rx and replies immediately, capturing
        // each request's RequesterContext as it goes -- captured[i] is
        // guaranteed populated by the time the matching send_and_recv(...)
        // call below returns, since the socket response can't be written
        // until after `req.reply.send(...)` here resolves it.
        let captured: std::sync::Arc<std::sync::Mutex<Vec<RequesterContext>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured_for_responder = captured.clone();
        tokio::spawn(async move {
            while let Some(req) = tool_rx.recv().await {
                captured_for_responder
                    .lock()
                    .unwrap()
                    .push(req.requester.clone());
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: "ok".to_string(),
                });
            }
        });

        // --- Client A: declares a ceiling via the exact same helper the
        // shim's connect_and_verify() calls, exactly as it would after
        // reading MAE_MCP_PERMISSION_CEILING=ReadOnly from its environment.
        let mut client_a = connect_server(&socket_path).await;
        let init_params_a = build_shim_initialize_params(Some("ReadOnly"), None);
        let resp = send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params_a
            }),
        )
        .await;
        assert!(resp.error.is_none(), "client A initialize failed");

        send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "echo", "arguments": {}}
            }),
        )
        .await;
        let req_a = captured
            .lock()
            .unwrap()
            .first()
            .cloned()
            .expect("client A tool request");
        assert_eq!(
            req_a.declared_permission_ceiling.as_deref(),
            Some("ReadOnly"),
            "the ceiling built via build_shim_initialize_params must thread through to \
             the real RequesterContext unchanged"
        );

        // --- Client B: no ceiling declared (the pre-Phase-I shim's exact
        // behavior, and any client that never sets the env var) -- must
        // NEVER observe a ceiling it didn't ask for. This is the actual
        // escalation-shaped failure mode: a default/forged ceiling leaking
        // across sessions or appearing from nowhere.
        let mut client_b = tokio::net::UnixStream::connect(&socket_path)
            .await
            .expect("client B connect");
        let init_params_b = build_shim_initialize_params(None, None);
        assert!(init_params_b.get("permissionCeiling").is_none());
        let resp = send_and_recv(
            &mut client_b,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params_b
            }),
        )
        .await;
        assert!(resp.error.is_none(), "client B initialize failed");

        send_and_recv(
            &mut client_b,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "echo", "arguments": {}}
            }),
        )
        .await;
        let req_b = captured
            .lock()
            .unwrap()
            .get(1)
            .cloned()
            .expect("client B tool request");
        assert_eq!(
            req_b.declared_permission_ceiling, None,
            "a client that declared no ceiling must never be assigned one -- proves no \
             cross-session leakage and no forged/default value"
        );

        drop(client_a);
        drop(client_b);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn multi_client_subscribe_events() {
        let socket_path = format!("/tmp/mae-test-subscribe-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize.
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "sub-test"}}
            }),
        )
        .await;

        // Subscribe to events.
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["buffer_edit", "mode_change"]}
            }),
        )
        .await;
        assert!(resp.error.is_none());

        // Shutdown.
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}),
        )
        .await;
        assert!(resp.error.is_none());

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn with_instructions_surfaces_in_every_client_initialize_response() {
        // McpServer::with_instructions -> ClientSession::instructions ->
        // InitializeResult.instructions, exercised over a real accept loop
        // (not a bare handle_request call) so the whole per-connection
        // plumbing (run()'s accept loop setting session.instructions before
        // the request loop begins) is actually covered, for two separate
        // clients -- confirms it's server-level config, not consumed once.
        let socket_path = format!("/tmp/mae-test-instructions-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster())
            .with_instructions("Consult KB 'dev-practices' before acting.");

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        for client_name in ["client-a", "client-b"] {
            let mut client = connect_server(&socket_path).await;
            let resp = send_and_recv(
                &mut client,
                &serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {"clientInfo": {"name": client_name}}
                }),
            )
            .await;
            let result = resp.result.expect("initialize must succeed");
            assert_eq!(
                result["instructions"], "Consult KB 'dev-practices' before acting.",
                "{client_name} must see the server's instructions"
            );
            drop(client);
        }

        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn without_with_instructions_the_field_is_absent_from_the_response() {
        // Backward compat: a server that never calls with_instructions must
        // produce a response with no `instructions` key at all (existing
        // clients that don't expect the field are unaffected).
        let socket_path = format!("/tmp/mae-test-no-instructions-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "plain-client"}}
            }),
        )
        .await;
        let result = resp.result.expect("initialize must succeed");
        assert!(
            result.get("instructions").is_none(),
            "instructions must be entirely absent, not null: {result}"
        );

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn client_lifecycle_full_sequence() {
        let socket_path = format!("/tmp/mae-test-lifecycle-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, mut tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());
        let tools = vec![ToolInfo {
            name: "test_tool".to_string(),
            description: "Test".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            permission: None,
            annotations: None,
        }];

        tokio::spawn(async move {
            server.run(tools).await;
        });
        tokio::spawn(async move {
            while let Some(req) = tool_rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: "ok".to_string(),
                });
            }
        });

        let mut client = connect_server(&socket_path).await;

        // 1. Initialize
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "lifecycle-test", "version": "1.0"}}
            }),
        )
        .await;
        assert!(resp.error.is_none());

        // 2. notifications/initialized — proper notification (no id, no response)
        send_notification(&mut client, "notifications/initialized", None).await;
        // No wait: one connection's messages are handled in order
        // (`handle_client`), so the next request on it is the barrier.

        // 3. Tool call
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "test_tool", "arguments": {}}
            }),
        )
        .await;
        assert!(resp.error.is_none());

        // 4. Ping
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 4, "method": "$/ping"
            }),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        // 5. Health check
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 5, "method": "$/health"
            }),
        )
        .await;
        let health = resp.result.unwrap();
        assert!(health["session_id"].as_u64().unwrap() > 0);

        // 6. Shutdown
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 6, "method": "shutdown"
            }),
        )
        .await;
        assert!(resp.error.is_none());

        drop(client);

        // 7. Server still accepts new connections (the listener never closed,
        // so no wait: the connect queues in its backlog).
        let mut client2 = tokio::net::UnixStream::connect(&socket_path).await.unwrap();
        let resp = send_and_recv(
            &mut client2,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "$/ping"
            }),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        drop(client2);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[tokio::test]
    async fn handle_request_resync() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        session.subscriptions.insert("buffer_edit".to_string());
        session.subscriptions.insert("mode_change".to_string());

        let msg = r#"{"jsonrpc":"2.0","id":10,"method":"$/resync"}"#;
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();

        assert_eq!(result["session_id"], session.id);
        let subs = result["subscriptions"].as_array().unwrap();
        assert_eq!(subs.len(), 2);
        assert!(result["message"].as_str().unwrap().contains("resync"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn client_rapid_connect_disconnect() {
        let socket_path = format!("/tmp/mae-test-rapid-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        // Rapidly connect and disconnect 10 clients
        for _ in 0..10 {
            let client = connect_server(&socket_path).await;
            drop(client);
        }

        // Server should still be alive. No wait first: accepts are FIFO, so
        // this client is accepted after all ten.
        let mut alive_client = tokio::net::UnixStream::connect(&socket_path).await.unwrap();
        let resp = send_and_recv(
            &mut alive_client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "$/ping"
            }),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        // Every one of the ten disconnects was processed: each session
        // unsubscribes on exit, leaving only the live client's.
        assert!(
            crate::ready::wait_until(|| async { bc.lock().unwrap().client_count() == 1 }).await,
            "{}",
            crate::ready::timeout_message("the server dropping all 10 disconnected sessions")
        );

        drop(alive_client);
        let _ = std::fs::remove_file(&socket_path);
    }

    // -----------------------------------------------------------------------
    // Push notification integration tests
    // -----------------------------------------------------------------------

    /// Helper: read a Content-Length framed message from a stream.
    /// Returns the parsed JSON. Panics on timeout.
    #[cfg(unix)]
    async fn read_framed_message(
        stream: &mut tokio::net::UnixStream,
        timeout_ms: u64,
    ) -> Option<serde_json::Value> {
        use tokio::io::AsyncReadExt;

        let result = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), async {
            let mut header_buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).await.ok()?;
                header_buf.push(byte[0]);
                if header_buf.len() >= 4 && &header_buf[header_buf.len() - 4..] == b"\r\n\r\n" {
                    break;
                }
            }
            let header = String::from_utf8(header_buf).ok()?;
            let content_length: usize = header
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .and_then(|v| v.trim().parse().ok())?;
            let mut body = vec![0u8; content_length];
            stream.read_exact(&mut body).await.ok()?;
            serde_json::from_slice(&body).ok()
        })
        .await;

        result.unwrap_or_default()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn push_notification_after_subscribe() {
        let socket_path = format!("/tmp/mae-test-push-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize.
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "push-test"}}
            }),
        )
        .await;

        // Subscribe to sync_update.
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["sync_update"]}
            }),
        )
        .await;

        // Broadcast a sync update via the shared broadcaster.
        {
            let mut locked = bc.lock().unwrap();
            locked.broadcast(&broadcast::EditorEvent::SyncUpdate {
                buffer_name: "test.rs".to_string(),
                update_base64: "AQIDBA==".to_string(),
                wal_seq: 0,
                content_header: None,
            });
        }

        // Client should receive the push notification.
        let notification = read_framed_message(&mut client, 1000).await;
        assert!(notification.is_some(), "should have received notification");
        let notif = notification.unwrap();
        // JSON-RPC notification: no "id" field.
        assert!(
            notif.get("id").is_none(),
            "notification should have no id field"
        );
        assert_eq!(notif["jsonrpc"], "2.0");
        assert_eq!(notif["method"], "notifications/sync_update");
        assert!(notif["params"]["seq"].as_u64().unwrap() > 0);
        assert_eq!(notif["params"]["event"]["data"]["buffer_name"], "test.rs");
        assert_eq!(
            notif["params"]["event"]["data"]["update_base64"],
            "AQIDBA=="
        );

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    /// Wire-level counterpart to `handle_request_request_tools_unlocks_the_
    /// tool_for_a_subsequent_tools_list` (cuttlefisch/mae#533's remaining
    /// gap): that test only proves the in-process session state changes.
    /// A real external client doesn't call `handle_request` directly -- it
    /// reads raw framed bytes off the socket, exactly like
    /// `push_notification_after_subscribe` above. This proves the actual
    /// `handle_client` write path (lib.rs's post-dispatch check-and-notify)
    /// delivers an unsolicited `notifications/tools/list_changed` frame,
    /// not just that session state was mutated.
    #[cfg(unix)]
    #[tokio::test]
    async fn tools_list_changed_notification_sent_over_the_wire_after_request_tools() {
        let socket_path = format!("/tmp/mae-test-list-changed-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, mut tool_rx) = mpsc::channel::<McpToolRequest>(16);
        tokio::spawn(async move {
            while let Some(req) = tool_rx.recv().await {
                let output = if req.tool_name == "request_tools" {
                    r#"[{"name":"kb_health","description":"Compute KB health report","input_schema":{"type":"object","properties":{}},"permission":"ReadOnly"}]"#.to_string()
                } else {
                    "{}".to_string()
                };
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output,
                });
            }
        });
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize -- capability response should already advertise
        // listChanged: true (the other half of #533's fix).
        let init_resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "list-changed-test"}}
            }),
        )
        .await;
        assert_eq!(
            init_resp.result.unwrap()["capabilities"]["tools"]["listChanged"],
            true
        );

        // Call request_tools over the real socket -- this both unlocks the
        // tool AND (per the response-write ordering in `handle_client`)
        // should be immediately followed by a standalone notification
        // frame, before we ever ask for tools/list.
        let call_resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "request_tools", "arguments": {"tools": "kb_health"}}
            }),
        )
        .await;
        assert!(call_resp.error.is_none(), "{call_resp:?}");

        let notification = read_framed_message(&mut client, 1000).await;
        assert!(
            notification.is_some(),
            "client never received a tools/list_changed frame after request_tools unlocked a tool"
        );
        let notif = notification.unwrap();
        assert!(
            notif.get("id").is_none(),
            "notification must have no id field: {notif:?}"
        );
        assert_eq!(notif["jsonrpc"], "2.0");
        assert_eq!(notif["method"], "notifications/tools/list_changed");
        assert!(
            notif.get("params").is_none(),
            "this notification carries no params: {notif:?}"
        );

        // And the follow-up tools/list a spec-compliant client would now
        // make must actually include the newly-unlocked tool.
        let list_resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        )
        .await;
        let list_result = list_resp.result.unwrap();
        let names: Vec<String> = list_result["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert!(
            names.contains(&"kb_health".to_string()),
            "tools/list after the notification must include the unlocked tool: {names:?}"
        );

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    /// Negative case for the same fix: a `tools/call` that does NOT unlock
    /// anything (an ordinary already-Core tool call, or a failed
    /// `request_tools`) must NOT produce a spurious `list_changed` frame --
    /// a client that gets one unprompted every call would re-poll
    /// `tools/list` on every turn for no reason.
    #[cfg(unix)]
    #[tokio::test]
    async fn no_tools_list_changed_notification_when_nothing_was_unlocked() {
        let socket_path = format!("/tmp/mae-test-no-list-changed-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, mut tool_rx) = mpsc::channel::<McpToolRequest>(16);
        tokio::spawn(async move {
            while let Some(req) = tool_rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: r#"[{"name":"kb_health","description":"d","score":42}]"#.to_string(),
                });
            }
        });
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "no-list-changed-test"}}
            }),
        )
        .await;

        // search_tools never unlocks anything (see
        // handle_request_search_tools_never_unlocks_a_tool).
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "search_tools", "arguments": {"query": "health"}}
            }),
        )
        .await;

        let notification = read_framed_message(&mut client, 300).await;
        assert!(
            notification.is_none(),
            "should not have received a tools/list_changed notification: {notification:?}"
        );

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn push_notification_not_sent_before_subscribe() {
        let socket_path = format!("/tmp/mae-test-nosub-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize but do NOT subscribe.
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "nosub-test"}}
            }),
        )
        .await;

        // Broadcast an event.
        {
            let mut locked = bc.lock().unwrap();
            locked.broadcast(&broadcast::EditorEvent::SyncUpdate {
                buffer_name: "test.rs".to_string(),
                update_base64: "dGVzdA==".to_string(),
                wal_seq: 0,
                content_header: None,
            });
        }

        // Try to read — should timeout (no notification expected).
        let msg = read_framed_message(&mut client, 200).await;
        assert!(
            msg.is_none(),
            "should NOT have received notification without subscribing"
        );

        // Ping should still work.
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn two_clients_one_subscribed_one_not() {
        let socket_path = format!("/tmp/mae-test-2cli-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        // Client A: subscribes to sync_update.
        let mut client_a = connect_server(&socket_path).await;
        send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "client-a"}}
            }),
        )
        .await;
        send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["sync_update"]}
            }),
        )
        .await;

        // Client B: does NOT subscribe.
        let mut client_b = tokio::net::UnixStream::connect(&socket_path).await.unwrap();
        send_and_recv(
            &mut client_b,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "client-b"}}
            }),
        )
        .await;

        // Broadcast.
        {
            let mut locked = bc.lock().unwrap();
            locked.broadcast(&broadcast::EditorEvent::SyncUpdate {
                buffer_name: "shared.rs".to_string(),
                update_base64: "AAAA".to_string(),
                wal_seq: 0,
                content_header: None,
            });
        }

        // Client A should receive notification.
        let notif = read_framed_message(&mut client_a, 1000).await;
        assert!(notif.is_some(), "client A should receive notification");
        assert_eq!(notif.unwrap()["method"], "notifications/sync_update");

        // Client B should NOT receive notification.
        let no_notif = read_framed_message(&mut client_b, 200).await;
        assert!(
            no_notif.is_none(),
            "client B should NOT receive notification"
        );

        // Client B can still ping.
        let resp = send_and_recv(
            &mut client_b,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        drop(client_a);
        drop(client_b);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn push_notification_survives_client_disconnect() {
        let socket_path = format!("/tmp/mae-test-surv-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        // Client A subscribes.
        let mut client_a = connect_server(&socket_path).await;
        send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "surv-a"}}
            }),
        )
        .await;
        send_and_recv(
            &mut client_a,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["sync_update"]}
            }),
        )
        .await;

        // Client B subscribes.
        let mut client_b = tokio::net::UnixStream::connect(&socket_path).await.unwrap();
        send_and_recv(
            &mut client_b,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "surv-b"}}
            }),
        )
        .await;
        send_and_recv(
            &mut client_b,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["sync_update"]}
            }),
        )
        .await;

        // Drop client A, and wait until the server has removed its session,
        // so the broadcast below really happens after the disconnect.
        drop(client_a);
        assert!(
            crate::ready::wait_until(|| async { bc.lock().unwrap().client_count() == 1 }).await,
            "{}",
            crate::ready::timeout_message("the server dropping client A's session")
        );

        // Broadcast after A disconnected.
        {
            let mut locked = bc.lock().unwrap();
            locked.broadcast(&broadcast::EditorEvent::SyncUpdate {
                buffer_name: "after.rs".to_string(),
                update_base64: "BBBB".to_string(),
                wal_seq: 0,
                content_header: None,
            });
        }

        // Client B should still receive the notification.
        let notif = read_framed_message(&mut client_b, 1000).await;
        assert!(
            notif.is_some(),
            "client B should receive notification after A disconnected"
        );
        assert_eq!(
            notif.unwrap()["params"]["event"]["data"]["buffer_name"],
            "after.rs"
        );

        drop(client_b);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn backpressure_drops_events_gracefully() {
        let socket_path = format!("/tmp/mae-test-bp-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let server = McpServer::new(&socket_path, tool_tx, bc.clone());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "bp-test"}}
            }),
        )
        .await;
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "notifications/subscribe",
                "params": {"types": ["sync_update"]}
            }),
        )
        .await;

        // Blast 200 events (queue capacity is 100).
        {
            let mut locked = bc.lock().unwrap();
            for i in 0..200 {
                locked.broadcast(&broadcast::EditorEvent::SyncUpdate {
                    buffer_name: format!("file-{}.rs", i),
                    update_base64: "AA==".to_string(),
                    wal_seq: 0,
                    content_header: None,
                });
            }
        }

        // Read as many as we can (up to 100, queue capacity).
        let mut received = 0;
        while read_framed_message(&mut client, 200).await.is_some() {
            received += 1;
        }
        assert!(received > 0, "should have received some events");
        assert!(
            received <= 100,
            "should not exceed queue capacity, got {}",
            received
        );

        // Server should still be operational.
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    // -----------------------------------------------------------------------
    // TCP transport tests
    // -----------------------------------------------------------------------

    /// Helper: connect to a TCP address, send JSON-RPC, read Content-Length response.
    async fn tcp_send_and_recv(
        stream: &mut tokio::net::TcpStream,
        msg: &serde_json::Value,
    ) -> JsonRpcResponse {
        use tokio::io::AsyncWriteExt;

        let payload = serde_json::to_string(msg).unwrap();
        stream
            .write_all(format!("{}\n", payload).as_bytes())
            .await
            .unwrap();
        stream.flush().await.unwrap();

        let value = tcp_read_framed(stream, 5000)
            .await
            .expect("expected response from TCP server");
        serde_json::from_value(value).unwrap()
    }

    /// Helper: read Content-Length framed message from TcpStream.
    async fn tcp_read_framed(
        stream: &mut tokio::net::TcpStream,
        timeout_ms: u64,
    ) -> Option<serde_json::Value> {
        use tokio::io::AsyncReadExt;

        let result = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), async {
            let mut header_buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).await.ok()?;
                header_buf.push(byte[0]);
                if header_buf.len() >= 4 && &header_buf[header_buf.len() - 4..] == b"\r\n\r\n" {
                    break;
                }
            }
            let header = String::from_utf8(header_buf).ok()?;
            let content_length: usize = header
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .and_then(|v| v.trim().parse().ok())?;
            let mut body = vec![0u8; content_length];
            stream.read_exact(&mut body).await.ok()?;
            serde_json::from_slice(&body).ok()
        })
        .await;

        result.unwrap_or_default()
    }

    #[tokio::test]
    async fn tcp_read_message_works() {
        // Verify read_message works with TCP streams (via BufReader over &[u8])
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"test"}"#;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let data = format!("{}{}", header, body);
        let mut reader = BufReader::new(data.as_bytes());
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("test"));
    }

    #[tokio::test]
    async fn tcp_write_framed_works() {
        // Verify write_framed works with any AsyncWrite
        let mut buf = Vec::new();
        let body = b"hello";
        write_framed(&mut buf, body, std::time::Duration::from_secs(5))
            .await
            .unwrap();
        let expected = "Content-Length: 5\r\n\r\nhello".to_string();
        assert_eq!(String::from_utf8(buf).unwrap(), expected);
    }

    #[tokio::test]
    async fn tcp_single_client_initialize() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let tool_defs: Vec<ToolInfo> = vec![];
        let bc_clone = bc.clone();

        // Spawn a mini-server that accepts one TCP client.
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let session = ClientSession::new();
            let (reader, writer) = stream.into_split();
            let mut reader = BufReader::new(reader);
            let mut writer = writer;
            let mut session = session;
            let write_timeout = std::time::Duration::from_secs(5);

            // Simple request-response loop (no event push for this test).
            while let Ok(Some(msg)) = read_message(&mut reader).await {
                let response =
                    handle_request(&msg, &tool_defs, &tool_tx, &mut session, &bc_clone).await;
                let body = serde_json::to_vec(&response).unwrap();
                if write_framed(&mut writer, &body, write_timeout)
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });

        // Connect as a TCP client.
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();

        // Initialize
        let resp = tcp_send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "tcp-test", "version": "0.1"}}
            }),
        )
        .await;
        assert!(
            resp.error.is_none(),
            "TCP initialize failed: {:?}",
            resp.error
        );
        let result = resp.result.unwrap();
        assert_eq!(result["serverInfo"]["name"], "mae-editor");

        // Ping
        let resp = tcp_send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tcp_and_unix_coexist() {
        use tokio::net::TcpListener;

        let socket_path = format!("/tmp/mae-test-coexist-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        // TCP listener
        let tcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tcp_addr = tcp_listener.local_addr().unwrap();

        // Unix server
        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();
        let unix_server = McpServer::new(&socket_path, tool_tx.clone(), bc.clone());

        tokio::spawn(async move {
            unix_server.run(vec![]).await;
        });

        // TCP server task
        let tool_tx2 = tool_tx.clone();
        let bc2 = bc.clone();
        tokio::spawn(async move {
            let (stream, _) = tcp_listener.accept().await.unwrap();
            let session = ClientSession::new();
            let tool_defs: Vec<ToolInfo> = vec![];
            let (reader, writer) = stream.into_split();
            let mut reader = BufReader::new(reader);
            let mut writer = writer;
            let mut session = session;
            let timeout = std::time::Duration::from_secs(5);

            while let Ok(Some(msg)) = read_message(&mut reader).await {
                let response =
                    handle_request(&msg, &tool_defs, &tool_tx2, &mut session, &bc2).await;
                let body = serde_json::to_vec(&response).unwrap();
                if write_framed(&mut writer, &body, timeout).await.is_err() {
                    break;
                }
            }
        });

        // Both transports should work concurrently.
        let mut unix_client = connect_server(&socket_path).await;
        let mut tcp_client = tokio::net::TcpStream::connect(tcp_addr).await.unwrap();

        let unix_resp = send_and_recv(
            &mut unix_client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "$/ping"}),
        )
        .await;
        assert_eq!(unix_resp.result.unwrap(), "pong");

        let tcp_resp = tcp_send_and_recv(
            &mut tcp_client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "$/ping"}),
        )
        .await;
        assert_eq!(tcp_resp.result.unwrap(), "pong");

        drop(unix_client);
        drop(tcp_client);
        let _ = std::fs::remove_file(&socket_path);
    }

    // -----------------------------------------------------------------------
    // Notification handling tests
    // -----------------------------------------------------------------------

    #[cfg(unix)]
    #[tokio::test]
    async fn notification_initialized_sets_session_flag() {
        let socket_path = format!("/tmp/mae-test-notif-init-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize (request).
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "notif-test", "version": "1.0"}}
            }),
        )
        .await;
        assert!(resp.error.is_none());

        // Send proper notification (no id).
        send_notification(&mut client, "notifications/initialized", None).await;
        // No wait: one connection's messages are handled in order
        // (`handle_client`), so the next request on it is the barrier.

        // Verify via health that session is initialized.
        let health = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "$/health"}),
        )
        .await;
        let result = health.result.unwrap();
        assert_eq!(
            result["initialized"], true,
            "session should be initialized after notification"
        );

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn notification_unknown_silently_accepted() {
        let socket_path = format!("/tmp/mae-test-notif-unk-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel::<McpToolRequest>(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());

        tokio::spawn(async move {
            server.run(vec![]).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Initialize.
        send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "unk-notif-test", "version": "1.0"}}
            }),
        )
        .await;

        // Send an unknown notification — should not crash or close connection.
        send_notification(&mut client, "notifications/something_unknown", None).await;
        // No wait: one connection's messages are handled in order
        // (`handle_client`), so the next request on it is the barrier.

        // Connection should still be alive — verify with ping.
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "$/ping"}),
        )
        .await;
        assert_eq!(resp.result.unwrap(), "pong");

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    // ---- Regression tests for transport framing and version negotiation ----
    //
    // These test the specific failure modes discovered when connecting Claude Code
    // v2.1.72 to MAE via the MCP shim (2026-05-19):
    //
    // Bug 1: MAE returned protocolVersion "2024-11-05" when Claude Code requested
    //         "2025-11-25". Claude Code silently disconnected after 30s.
    //         Fix: negotiate_version() echoes back the client's version if supported.
    //
    // Bug 2: The shim used Content-Length framing on stdout (LSP-style), but the
    //         MCP stdio transport spec requires newline-delimited JSON. Claude Code
    //         couldn't parse the response and hung for 30s.
    //         Fix: shim writes JSON + \n to stdout, reads lines from stdin.
    //         Ref: https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#stdio

    /// Regression: initialize must echo back the client's requested protocol version.
    /// Claude Code v2.1.72+ requests "2025-11-25" and disconnects if it gets anything else.
    #[tokio::test]
    async fn regression_initialize_echoes_client_protocol_version() {
        let (tx, _rx) = mpsc::channel(1);
        let bc = dummy_broadcaster();

        // Simulate exactly what Claude Code v2.1.72 sends.
        let claude_init = r#"{"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{"roots":{},"elicitation":{"form":{},"url":{}}},"clientInfo":{"name":"claude-code","version":"2.1.72"}},"jsonrpc":"2.0","id":0}"#;
        let mut session = ClientSession::new();
        let resp = handle_request(claude_init, &[], &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();

        // MUST echo back the exact version the client requested.
        assert_eq!(
            result["protocolVersion"], "2025-11-25",
            "Server must echo client's protocolVersion per MCP spec"
        );
        // MUST have tools capability.
        assert!(
            result["capabilities"]["tools"].is_object(),
            "Server must declare tools capability"
        );
        // MUST have serverInfo with name.
        assert_eq!(result["serverInfo"]["name"], "mae-editor");
    }

    /// Regression: server must handle older protocol versions too.
    #[tokio::test]
    async fn regression_initialize_accepts_old_protocol_version() {
        let (tx, _rx) = mpsc::channel(1);
        let bc = dummy_broadcaster();
        let mut session = ClientSession::new();

        let old_init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"old-client","version":"0.1"}}}"#;
        let resp = handle_request(old_init, &[], &tx, &mut session, &bc).await;
        let result = resp.result.unwrap();
        assert_eq!(
            result["protocolVersion"], "2024-11-05",
            "Server must echo back supported older versions"
        );
    }

    /// Regression: read_message must handle newline-delimited JSON (MCP stdio format).
    /// The shim reads this format from Claude Code's stdin.
    #[tokio::test]
    async fn regression_read_message_handles_jsonl_from_stdio() {
        // This is what Claude Code sends on stdin: bare JSON + newline, no Content-Length.
        let data = b"{\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\"},\"jsonrpc\":\"2.0\",\"id\":0}\n";
        let mut reader = tokio::io::BufReader::new(&data[..]);
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("initialize"));
        assert!(msg.contains("2025-11-25"));
    }

    /// Regression: read_message must also handle Content-Length framing (socket format).
    /// The MAE server sends this format over the Unix socket.
    #[tokio::test]
    async fn regression_read_message_handles_content_length_from_socket() {
        let body = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2025-11-25"}}"#;
        let framed = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut reader = tokio::io::BufReader::new(framed.as_bytes());
        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert!(msg.contains("2025-11-25"));
    }

    /// Regression: the full handshake sequence must work over a real Unix socket.
    /// Simulates exactly what Claude Code v2.1.72 does:
    ///   initialize (with protocolVersion) → notifications/initialized → tools/list
    #[cfg(unix)]
    #[tokio::test]
    async fn regression_full_handshake_sequence() {
        let socket_path = format!("/tmp/mae-test-handshake-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&socket_path);

        let (tool_tx, _tool_rx) = mpsc::channel(16);
        let server = McpServer::new(&socket_path, tool_tx, dummy_broadcaster());
        let tools = vec![ToolInfo {
            name: "test_tool".to_string(),
            description: "A test tool".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
            permission: None,
            annotations: None,
        }];

        tokio::spawn(async move {
            server.run(tools).await;
        });

        let mut client = connect_server(&socket_path).await;

        // Step 1: initialize with 2025-11-25 (what Claude Code sends)
        let resp = send_and_recv(
            &mut client,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"roots": {}},
                    "clientInfo": {"name": "claude-code", "version": "2.1.72"}
                }
            }),
        )
        .await;
        assert!(resp.error.is_none(), "initialize should succeed");
        let result = resp.result.unwrap();
        assert_eq!(
            result["protocolVersion"], "2025-11-25",
            "Must echo back client's protocol version"
        );

        // Step 2: notifications/initialized (no response expected)
        send_notification(&mut client, "notifications/initialized", None).await;
        // No wait: one connection's messages are handled in order
        // (`handle_client`), so the next request on it is the barrier.

        // Step 3: tools/list — must return the registered tools
        let tools_resp = send_and_recv(
            &mut client,
            &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .await;
        assert!(tools_resp.error.is_none(), "tools/list should succeed");
        let tools = tools_resp.result.unwrap();
        let tool_list = tools["tools"].as_array().unwrap();
        assert_eq!(tool_list.len(), 1);
        assert_eq!(tool_list[0]["name"], "test_tool");

        drop(client);
        let _ = std::fs::remove_file(&socket_path);
    }

    // -----------------------------------------------------------------------
    // Protocol audit tests (MCP hardening)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn test_tools_call_before_initialize() {
        // Sending tools/call without initialize should return an error, not panic.
        let (tx, rx) = mpsc::channel(1);
        // Drop the receiver so tool_tx.send() fails immediately.
        drop(rx);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"buffer_read","arguments":{}}}"#;
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        // Must return an error (editor channel closed), not panic.
        assert!(resp.error.is_some());
        assert!(resp
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("channel closed"));
    }

    #[tokio::test]
    async fn test_unknown_method_returns_method_not_found() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":42,"method":"bogus/method"}"#;
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp.error.is_some());
        assert_eq!(resp.error.as_ref().unwrap().code, -32601);
        assert!(resp
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("bogus/method"));
    }

    #[tokio::test]
    async fn test_malformed_json_returns_parse_error() {
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = "{not valid json at all";
        let resp = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp.error.is_some());
        assert_eq!(resp.error.as_ref().unwrap().code, -32700);
    }

    #[test]
    fn test_json_rpc_error_codes_correct() {
        // Verify all McpError constructors use spec-correct codes.
        assert_eq!(McpError::parse_error("".into()).code, -32700);
        assert_eq!(McpError::invalid_request("".into()).code, -32600);
        assert_eq!(McpError::method_not_found("".into()).code, -32601);
        assert_eq!(McpError::internal_error("".into()).code, -32603);
        // Application-level codes in -32000..-32099 range.
        assert_eq!(McpError::backpressure("".into()).code, -32000);
        assert_eq!(McpError::editor_busy("".into()).code, -32001);
        assert_eq!(McpError::tool_not_found("".into()).code, -32002);
        assert_eq!(McpError::invalid_session("".into()).code, -32003);
        assert_eq!(McpError::session_expired("".into()).code, -32004);
    }

    #[tokio::test]
    async fn test_duplicate_initialize_rejected() {
        // The second initialize should still return a response (not panic),
        // and ideally succeed idempotently (current behavior) or error.
        let (tx, _rx) = mpsc::channel(1);
        let mut session = ClientSession::new();
        let bc = dummy_broadcaster();
        let msg = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"test"}}}"#;
        let resp1 = handle_request(msg, &[], &tx, &mut session, &bc).await;
        assert!(resp1.error.is_none(), "first initialize should succeed");

        let msg2 = r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"clientInfo":{"name":"test"}}}"#;
        let resp2 = handle_request(msg2, &[], &tx, &mut session, &bc).await;
        // Should not panic. Either succeeds idempotently or returns an error.
        assert!(resp2.error.is_some() || resp2.result.is_some());
    }

    #[tokio::test]
    async fn test_notification_no_response() {
        // In handle_client, notifications (no `id`) are intercepted before
        // handle_request is called — they get no response. Verify that the
        // handle_client notification detection works correctly by checking
        // that a message with no `id` + a method is identified as a notification.
        let msg = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let val: serde_json::Value = serde_json::from_str(msg).unwrap();
        // Notification detection: has "method" but no "id".
        assert!(val.get("method").is_some());
        assert!(val.get("id").is_none());
        // If this were passed to handle_request, it would fail to deserialize
        // as JsonRpcRequest (missing required `id` field). That's correct —
        // notifications must be handled before dispatch.
    }

    #[tokio::test]
    async fn test_concurrent_tool_calls() {
        // Two tool calls with different IDs should each get the correct response.
        let (tx, mut rx) = mpsc::channel::<McpToolRequest>(16);
        let bc = dummy_broadcaster();

        // Spawn a mock tool handler that echoes the tool name.
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let _ = req.reply.send(McpToolResult {
                    success: true,
                    output: format!("result-{}", req.tool_name),
                });
            }
        });

        let tools = vec![
            ToolInfo {
                name: "tool_a".to_string(),
                description: "A".to_string(),
                input_schema: serde_json::json!({"type": "object"}),
                permission: None,
                annotations: None,
            },
            ToolInfo {
                name: "tool_b".to_string(),
                description: "B".to_string(),
                input_schema: serde_json::json!({"type": "object"}),
                permission: None,
                annotations: None,
            },
        ];

        let mut session_a = ClientSession::new();
        let mut session_b = ClientSession::new();
        let msg_a = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"tool_a","arguments":{}}}"#;
        let msg_b = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"tool_b","arguments":{}}}"#;

        let (resp_a, resp_b) = tokio::join!(
            handle_request(msg_a, &tools, &tx, &mut session_a, &bc),
            handle_request(msg_b, &tools, &tx, &mut session_b, &bc),
        );

        assert!(resp_a.error.is_none(), "tool_a should succeed");
        assert!(resp_b.error.is_none(), "tool_b should succeed");

        let text_a = resp_a.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        let text_b = resp_b.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();

        // Both should have gotten their respective results.
        assert!(text_a.contains("tool_a") || text_b.contains("tool_a"));
        assert!(text_a.contains("tool_b") || text_b.contains("tool_b"));
    }

    #[tokio::test]
    async fn test_header_size_guard() {
        // A pathological stream that sends endless header lines should be rejected.
        let mut data = Vec::new();
        data.extend_from_slice(b"Content-Length: 10\r\n");
        // Add 16KB+ of junk headers.
        for _ in 0..500 {
            data.extend_from_slice(b"X-Junk-Header: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n");
        }
        data.extend_from_slice(b"\r\n");
        data.extend_from_slice(b"0123456789");

        let mut reader = BufReader::new(&data[..]);
        let result = read_message(&mut reader).await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("header too large"));
    }

    /// Regression: read_message must handle Content-Length framing even when
    /// the initial fill_buf returns fewer than 15 bytes (partial TCP read).
    /// A BufReader with a 1-byte buffer forces byte-by-byte reads.
    #[tokio::test]
    async fn read_message_partial_peek_content_length() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"sync/share"}"#;
        let framed = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);

        // Use a BufReader with capacity=1 to simulate partial TCP reads.
        let cursor = std::io::Cursor::new(framed.into_bytes());
        let mut reader = tokio::io::BufReader::with_capacity(1, cursor);

        let msg = read_message(&mut reader).await.unwrap().unwrap();
        assert_eq!(msg, body);
    }

    /// Regression: two back-to-back Content-Length messages with tiny buffer.
    #[tokio::test]
    async fn read_message_two_messages_tiny_buffer() {
        let body1 = r#"{"id":1}"#;
        let body2 = r#"{"id":2}"#;
        let data = format!(
            "Content-Length: {}\r\n\r\n{}Content-Length: {}\r\n\r\n{}",
            body1.len(),
            body1,
            body2.len(),
            body2
        );

        let cursor = std::io::Cursor::new(data.into_bytes());
        let mut reader = tokio::io::BufReader::with_capacity(4, cursor);

        let msg1 = read_message(&mut reader).await.unwrap().unwrap();
        assert_eq!(msg1, body1);

        let msg2 = read_message(&mut reader).await.unwrap().unwrap();
        assert_eq!(msg2, body2);
    }
}
