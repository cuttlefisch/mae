//! The operator's socket: `mae-daemon kb member add|remove|list` against a
//! RUNNING daemon, so a membership change (a directory sync, an admin's
//! command) no longer needs the daemon stopped and every editor disconnected.
//!
//! **Who can reach it.** A Unix socket in a private directory of the daemon's
//! data directory: the directory `0700`, the socket `0600`, so only the
//! account the daemon runs as, and never another for even an instant (the
//! socket is born under the process umask before it is narrowed). It serves the membership
//! commands, the review-policy command (`mae-daemon kb review set-policy`),
//! `kb rename`, `kb set-writers`, `kb withdraw`/`kb restore`, `kb seed --update` and
//! `kb review export`, and nothing else. The KB socket the editor talks to does not serve them,
//! and no MCP tool or Scheme primitive calls them (CLAUDE.md principle #16: a
//! control that bounds who may read a KB, or who reviews it, is not on the
//! agent's surface).
//!
//! **What a change does.** The same `operator_change_membership` the offline
//! command runs, under the same checks (the daemon owns the KB, the store
//! signs as it, a real key fingerprint, not the owner), signed as the daemon,
//! with the collection update broadcast to every session subscribed to it, so
//! connected editors see it and a removed member's next request is refused.
//!
//! @ai-caution: [security] Never add a method here that an agent should not
//! have, and never serve these methods on any other socket or listener.

use std::path::{Path, PathBuf};

/// The private directory, in the daemon's data directory, that holds it.
pub const DIR_NAME: &str = "operator";
/// The socket's file name in that directory.
pub const FILE_NAME: &str = "operator.sock";

/// Where a daemon with this data directory listens.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR_NAME).join(FILE_NAME)
}

#[cfg(unix)]
pub use unix::{bind, request, request_export, request_waiting, serve};

/// What `kb.seed_update` hands the daemon's seed runner (G1.1a): the
/// arguments the operator's `kb seed` was given, `--git` made absolute, who
/// ran it, and the live store.
pub struct SeedCall {
    pub args: Vec<String>,
    pub os_user: String,
    pub store: std::sync::Arc<crate::doc_store::DocStore>,
}

/// Runs a `kb seed --update` inside the daemon and answers
/// `{"exit": code, "stdout": text, "stderr": text}`: what the command would
/// have printed and returned. The binary supplies it, since the seed command
/// lives there; a daemon given none refuses the method.
pub type SeedRunner = std::sync::Arc<
    dyn Fn(
            SeedCall,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = serde_json::Value> + Send>>
        + Send
        + Sync,
>;

/// How long `kb seed --update` waits for a running daemon to finish one. An
/// update the command stops waiting for goes on in the daemon; it is
/// resumable, and running the command again converges.
pub const SEED_WAIT: std::time::Duration = std::time::Duration::from_secs(2 * 60 * 60);

/// Not on this platform: the socket is a Unix socket with Unix permissions,
/// and a daemon here does not open one. The command then works on the
/// stopped store, and refuses while a daemon holds it, as before.
#[cfg(not(unix))]
pub async fn request(
    _path: &Path,
    _method: &str,
    _params: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    Ok(None)
}

/// As [`request`]; not on this platform either.
#[cfg(not(unix))]
pub async fn request_export(_path: &Path, _kb_id: &str) -> Result<Option<String>, String> {
    Ok(None)
}

/// As [`request`]; not on this platform either.
#[cfg(not(unix))]
pub async fn request_waiting(
    _path: &Path,
    _method: &str,
    _params: serde_json::Value,
    _wait: std::time::Duration,
) -> Result<Option<serde_json::Value>, String> {
    Ok(None)
}

#[cfg(unix)]
mod unix {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use mae_mcp::broadcast::SharedBroadcaster;
    use serde_json::{json, Value};
    use tokio::io::BufReader;
    use tokio::net::unix::OwnedReadHalf;
    use tokio::net::{UnixListener, UnixStream};

    use crate::collab_handler::{
        operator_change_membership_live, operator_list_members, operator_rename_live,
        OperatorMemberOp,
    };
    use crate::doc_store::DocStore;
    use mae_sync::kb::Role;

    /// The largest request the socket reads: a command is a few hundred bytes.
    const MAX_REQUEST: usize = 64 * 1024;
    const IO_TIMEOUT: Duration = Duration::from_secs(10);
    /// The largest answer the CLI reads: a seed update's report lists every
    /// node it changed.
    const MAX_ANSWER: usize = 64 * 1024 * 1024;
    /// How long a chain export may take to build, and to cross the socket.
    const EXPORT_WAIT: Duration = Duration::from_secs(10 * 60);
    /// The most a review export's second frame may claim (4 GiB): far above
    /// any real chain, so only a garbled or hostile length is refused, before
    /// anything is allocated for it.
    const EXPORT_MAX_BYTES: usize = 4 << 30;

    /// `dir`, created `0700` or narrowed to it; refused if it is a symlink or not
    /// a directory, so the socket's directory is never one another account chose.
    fn private_dir(dir: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        match std::fs::symlink_metadata(dir) {
            Ok(m) if !m.file_type().is_dir() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("{} is not a directory", dir.display()),
                ))
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)?;
            }
            Err(e) => return Err(e),
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }

    /// Bind the socket at `path`, owner-only. A leftover file is removed only when
    /// nothing answers on it; a live daemon's socket is never taken over.
    pub async fn bind(path: &Path) -> std::io::Result<UnixListener> {
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        if path.exists() {
            if UnixStream::connect(path).await.is_ok() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!("{} is in use by a running daemon", path.display()),
                ));
            }
            std::fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }

    /// Serve `listener` until the task is dropped: one request per connection.
    pub async fn serve(
        listener: UnixListener,
        doc_store: Arc<DocStore>,
        broadcaster: SharedBroadcaster,
        seed: Option<super::SeedRunner>,
    ) {
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(e) => {
                    // Out of descriptors, say: pause rather than spin.
                    tracing::warn!(error = %e, "operator socket: accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let (store, bc) = (Arc::clone(&doc_store), broadcaster.clone());
            let seed = seed.clone();
            tokio::spawn(async move {
                if let Err(e) = answer(stream, &store, &bc, seed.as_ref()).await {
                    tracing::warn!(error = %e, "operator socket: a request failed");
                }
            });
        }
    }

    async fn answer(
        stream: UnixStream,
        store: &Arc<DocStore>,
        bc: &SharedBroadcaster,
        seed: Option<&super::SeedRunner>,
    ) -> std::io::Result<()> {
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let Some(body) = tokio::time::timeout(
            IO_TIMEOUT,
            mae_mcp::read_message_limited(&mut r, MAX_REQUEST),
        )
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "request"))??
        else {
            return Ok(());
        };
        let reply = match serde_json::from_str::<Value>(&body) {
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let result = match req["method"].as_str() {
                    Some("review.export") => {
                        return export_review(store, &mut w, id, &req["params"]).await
                    }
                    Some("kb.seed_update") => seed_update(store, seed, &req["params"]).await,
                    _ => handle(store, bc, &req).await,
                };
                match result {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    Err(message) => json!({"jsonrpc": "2.0", "id": id,
                        "error": {"code": -32603, "message": message}}),
                }
            }
            Err(_) => json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32700, "message": "not JSON"}}),
        };
        mae_mcp::write_framed(&mut w, reply.to_string().as_bytes(), IO_TIMEOUT).await
    }

    /// `review.export` (ADR-113 E10): a reply, then, when it is a result, the
    /// export as a second frame, verbatim. A chain only grows, so it is not
    /// put inside the reply, whose size the reader bounds.
    async fn export_review(
        store: &DocStore,
        w: &mut tokio::net::unix::OwnedWriteHalf,
        id: Value,
        p: &Value,
    ) -> std::io::Result<()> {
        let text = match p["kb_id"].as_str() {
            Some(kb_id) => crate::review::export_text(store, kb_id)
                .await
                .map_err(|e| e.message),
            None => Err("kb_id is required".to_string()),
        };
        let reply = match &text {
            Ok(_) => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            Err(message) => json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32603, "message": message}}),
        };
        mae_mcp::write_framed(w, reply.to_string().as_bytes(), IO_TIMEOUT).await?;
        match text {
            Ok(text) => mae_mcp::write_framed(w, text.as_bytes(), EXPORT_WAIT).await,
            Err(_) => Ok(()),
        }
    }

    /// One operator command. The identity it signs as is the daemon's own.
    async fn handle(
        store: &DocStore,
        bc: &SharedBroadcaster,
        req: &Value,
    ) -> Result<Value, String> {
        let method = req["method"].as_str().unwrap_or_default();
        let p = &req["params"];
        let text = |k: &str| p[k].as_str().map(str::to_string);
        let kb_id = text("kb_id").ok_or("kb_id is required")?;
        let identity = || {
            store
                .signer()
                .cloned()
                .ok_or("this daemon has no signing identity (collab.auth.mode = \"key\")")
        };
        match method {
            "member.add" => {
                let member = text("member").ok_or("member is required")?;
                let role = match p["role"].as_str() {
                    Some("viewer") => Role::Viewer,
                    Some("editor") => Role::Editor,
                    _ => return Err("role must be viewer or editor".into()),
                };
                let label = text("label").unwrap_or_default();
                let op = OperatorMemberOp::Add {
                    member: &member,
                    role,
                    label: &label,
                };
                let id: Arc<mae_mcp::identity::Identity> = identity()?;
                operator_change_membership_live(store, bc, &id, &kb_id, op).await
            }
            "member.remove" => {
                let member = text("member").ok_or("member is required")?;
                let op = OperatorMemberOp::Remove { member: &member };
                let id: Arc<mae_mcp::identity::Identity> = identity()?;
                operator_change_membership_live(store, bc, &id, &kb_id, op).await
            }
            "member.list" => {
                let (owner, members) = operator_list_members(store, &kb_id).await?;
                let members: Vec<Value> = members
                    .into_iter()
                    .map(|(fp, role)| json!({"member": fp, "role": role}))
                    .collect();
                Ok(json!({"owner": owner, "members": members}))
            }
            // ADR-113: the review policy of a KB this daemon owns (who reviews
            // and approves is a control, so it lives here, not on any
            // listener an agent can reach). `policy` is the object
            // `kb/review.set_policy` takes, validated the same way.
            "review.set_policy" => {
                let os_user = os_user(p)?;
                let mut params = p["policy"].clone();
                let Some(obj) = params.as_object_mut() else {
                    return Err("policy must be a JSON object".into());
                };
                obj.insert("kb_id".into(), json!(kb_id));
                crate::review::operator_set_policy(store, &kb_id, &params, &os_user)
                    .await
                    .map_err(|e| e.message)
            }
            // G3.3: withdraw a KB from this server, or restore it.
            "kb.withdraw" => {
                let os_user = os_user(p)?;
                let withdrawn = p["withdrawn"].as_bool().ok_or("withdrawn is required")?;
                let reason = p["reason"].as_str().ok_or("reason is required")?;
                crate::collab_handler::operator_set_withdrawn(
                    store, &kb_id, withdrawn, &os_user, reason,
                )
                .await
            }
            "kb.rename" | "kb.set_writers" => {
                let id: Arc<mae_mcp::identity::Identity> = identity()?;
                kb_setting(store, bc, (&id, &kb_id), method, p).await
            }
            other => Err(format!("unknown operator method '{other}'")),
        }
    }

    /// `kb seed --update` run by this daemon (G1.1a), through the runner the
    /// binary gave `serve`.
    async fn seed_update(
        store: &Arc<DocStore>,
        seed: Option<&super::SeedRunner>,
        p: &Value,
    ) -> Result<Value, String> {
        let run = seed.ok_or("this daemon does not run seed updates")?;
        let args = p["args"]
            .as_array()
            .ok_or("args is required")?
            .iter()
            .map(|a| a.as_str().map(str::to_string).ok_or("args must be strings"))
            .collect::<Result<Vec<_>, _>>()?;
        let call = super::SeedCall {
            args,
            os_user: os_user(p)?,
            store: Arc::clone(store),
        };
        Ok(run(call).await)
    }

    /// Who the CLI says is acting, recorded with the change: a plausible
    /// login name, never free text (`operator_user::plausible`).
    fn os_user(p: &Value) -> Result<String, &'static str> {
        p["os_user"]
            .as_str()
            .map(str::to_string)
            .filter(|u| crate::operator_user::plausible(u))
            .ok_or("os_user is required, as a login name")
    }

    /// A setting of a KB this daemon owns: its name (#1118, the owner's
    /// signed name) or who writes it (G1.2; read-only takes effect for every
    /// write once this answers).
    async fn kb_setting(
        store: &DocStore,
        bc: &SharedBroadcaster,
        (id, kb_id): (&Arc<mae_mcp::identity::Identity>, &str),
        method: &str,
        p: &Value,
    ) -> Result<Value, String> {
        if method == "kb.rename" {
            let title = p["title"].as_str().ok_or("title is required")?;
            return operator_rename_live(store, bc, id, kb_id, title).await;
        }
        let read_only = match p["writers"].as_str() {
            Some("none") => true,
            Some("members") => false,
            _ => return Err("writers must be none or members".into()),
        };
        let os_user = os_user(p)?;
        crate::collab_handler::operator_set_writers(store, id, kb_id, read_only, &os_user).await
    }

    /// Send one command to the daemon listening at `path`: `Ok(None)` only when
    /// no daemon is there (no socket, or nothing accepting on it), so the caller
    /// can work offline. Any other failure (permission, a full backlog) is an
    /// error, never a silent fallback.
    pub async fn request(
        path: &Path,
        method: &str,
        params: Value,
    ) -> Result<Option<Value>, String> {
        request_waiting(path, method, params, IO_TIMEOUT).await
    }

    /// As [`request`], waiting up to `wait` for the answer: for a command
    /// that runs longer than a membership change (`kb seed --update`).
    pub async fn request_waiting(
        path: &Path,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<Option<Value>, String> {
        Ok(call(path, method, params, wait)
            .await?
            .map(|(result, _)| result))
    }

    /// The running daemon's review chain export of `kb_id`, whole: a frame cut
    /// short is an error. `Ok(None)` as for [`request`].
    pub async fn request_export(path: &Path, kb_id: &str) -> Result<Option<String>, String> {
        let params = json!({"kb_id": kb_id});
        let Some((_, mut r)) = call(path, "review.export", params, EXPORT_WAIT).await? else {
            return Ok(None);
        };
        frame(&mut r, EXPORT_MAX_BYTES, EXPORT_WAIT).await.map(Some)
    }

    async fn frame(
        r: &mut BufReader<OwnedReadHalf>,
        max: usize,
        wait: Duration,
    ) -> Result<String, String> {
        tokio::time::timeout(wait, mae_mcp::read_message_limited(r, max))
            .await
            .map_err(|_| "operator socket: no answer".to_string())?
            .map_err(|e| format!("operator socket: {e}"))?
            .ok_or_else(|| "operator socket: closed without an answer".to_string())
    }

    /// Send one command and read its reply: the result, and the connection for
    /// a method that sends more after it.
    async fn call(
        path: &Path,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<Option<(Value, BufReader<OwnedReadHalf>)>, String> {
        let stream = match UnixStream::connect(path).await {
            Ok(s) => s,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None)
            }
            Err(e) => return Err(format!("operator socket {}: {e}", path.display())),
        };
        let (r, mut w) = stream.into_split();
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        mae_mcp::write_framed(&mut w, body.to_string().as_bytes(), IO_TIMEOUT)
            .await
            .map_err(|e| format!("operator socket: {e}"))?;
        let mut r = BufReader::new(r);
        let reply = frame(&mut r, MAX_ANSWER, wait).await?;
        let v: Value = serde_json::from_str(&reply).map_err(|e| format!("operator socket: {e}"))?;
        match v.get("error") {
            Some(e) => Err(e["message"].as_str().unwrap_or("refused").to_string()),
            None => Ok(Some((v["result"].clone(), r))),
        }
    }
}
