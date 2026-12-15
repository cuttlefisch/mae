//! What a transport imposes on a collab session beyond its identity
//! (ADR-099 Amendment 1, B3/B4): an authentication deadline, a cap on open
//! documents, re-authorization of every open document on demand, and the
//! largest reply the transport delivers (#1003).
//!
//! The WebSocket route on the HTTPS listener is the first transport that needs
//! these, and it reaches the SAME session loop and dispatch every other
//! transport uses (`run_session`). That is the point: every `sync/*` and `kb/*`
//! method keeps its one authorization path, so per-frame authorization is
//! inherited rather than re-implemented. This module adds only what the shared
//! loop cannot know on its own — when the credential behind the session
//! expires, how many documents the transport lets one session hold, and how
//! large a reply it delivers (so a paged `kb/join` is sized to fit). A
//! session with no governor (mTLS, PSK, the P2P mesh) behaves exactly as before.
//!
//! @ai-caution: [authz] [`SessionGovernor::admit`] runs BEFORE dispatch and the
//! deadline check there is the authoritative "no frame is applied after the
//! deadline" (B3). The transport's own timer only closes the socket; frames
//! already queued inside the session when it fires are stopped here, not there.

use super::published_view::Caller;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mae_mcp::broadcast::SharedBroadcaster;
use mae_mcp::protocol::{JsonRpcResponse, McpError};
use mae_sync::kb::Transport;
use tokio::sync::mpsc;

use super::delivery_gate;
use crate::doc_store::DocStore;

/// A request from the transport to the session loop it governs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionControl {
    /// The session's credential was renewed: re-authorize every open document
    /// and close, per document, any the principal can no longer read (B3).
    Reauthorize,
}

/// The groups of the session's IdP sign-in, with a version that moves on each
/// renewal: what a draft-read grant by group is decided against (ADR-113
/// Amendment 6). Empty for a session with no IdP sign-in.
pub(crate) type SignInGroups = Arc<std::sync::RwLock<(u64, Arc<[String]>)>>;

/// The session-side half: owned by `run_session`.
pub struct SessionGovernor {
    max_open_docs: usize,
    deadline: Arc<AtomicU64>,
    groups: SignInGroups,
    control: mpsc::Receiver<SessionControl>,
    /// The largest reply the transport delivers, when it caps replies itself
    /// (the WebSocket's `max_outbound_bytes`); `None` leaves the store's bound.
    reply_bound: Option<usize>,
    /// The activity record's writes for this session (ADR-120 D6), when the
    /// transport records them (`/ws`). Taken by the session loop at start.
    write_record: Option<super::write_record::WriteRecorder>,
}

/// The transport-side half: moves the deadline and asks for re-authorization.
#[derive(Clone)]
pub struct GovernorHandle {
    deadline: Arc<AtomicU64>,
    groups: SignInGroups,
    control: mpsc::Sender<SessionControl>,
}

/// Build a governor pair. `deadline_unix` is the credential's expiry (unix
/// seconds); `max_open_docs` of 0 means unlimited; `groups` are the IdP
/// sign-in's (empty without one).
pub fn governor(
    max_open_docs: usize,
    deadline_unix: u64,
    groups: Vec<String>,
) -> (SessionGovernor, GovernorHandle) {
    let deadline = Arc::new(AtomicU64::new(deadline_unix));
    let groups: SignInGroups = Arc::new(std::sync::RwLock::new((0, groups.into())));
    let (tx, rx) = mpsc::channel(4);
    (
        SessionGovernor {
            max_open_docs,
            deadline: Arc::clone(&deadline),
            groups: Arc::clone(&groups),
            control: rx,
            reply_bound: None,
            write_record: None,
        },
        GovernorHandle {
            deadline,
            groups,
            control: tx,
        },
    )
}

impl GovernorHandle {
    /// Move the deadline (a successful renewal, B3).
    pub fn set_deadline(&self, deadline_unix: u64) {
        self.deadline.store(deadline_unix, Ordering::SeqCst);
    }

    /// The current deadline, unix seconds.
    pub fn deadline(&self) -> u64 {
        self.deadline.load(Ordering::SeqCst)
    }

    /// Replace the sign-in's groups with a renewed credential's, moving the
    /// version so every cached published-view decision is made again. Set
    /// BEFORE [`GovernorHandle::reauthorize`], which reads them.
    pub fn set_groups(&self, groups: Vec<String>) {
        let mut g = self.groups.write().unwrap_or_else(|e| e.into_inner());
        *g = (g.0 + 1, groups.into());
    }

    /// Ask the session to re-authorize its open documents. `false` when the
    /// session has already ended.
    pub async fn reauthorize(&self) -> bool {
        self.control.send(SessionControl::Reauthorize).await.is_ok()
    }
}

/// What the session loop does with one inbound message.
pub(crate) enum Admission {
    /// Dispatch it as usual.
    Dispatch,
    /// Do not dispatch; answer with this (requests only — a notification gets
    /// nothing).
    Refuse(Box<JsonRpcResponse>),
    /// The credential has expired: apply nothing, end the session.
    Expired,
}

impl SessionGovernor {
    /// The transport delivers no reply over `max` bytes (#1003): a reply the
    /// session sizes itself, such as a `kb/join` page, is filled to this, and
    /// `initialize` announces it as `limits.max_outbound_bytes`.
    pub fn with_reply_bound(mut self, max: usize) -> Self {
        self.reply_bound = Some(max);
        self
    }

    /// Record this session's writes in the activity record (ADR-120 D6).
    pub fn with_write_record(mut self, rec: super::write_record::WriteRecorder) -> Self {
        self.write_record = Some(rec);
        self
    }

    /// The session's write recorder, taken once by the session loop.
    pub(crate) fn take_write_record(&mut self) -> Option<super::write_record::WriteRecorder> {
        self.write_record.take()
    }

    /// The transport's reply cap, if it has one.
    pub(crate) fn reply_bound(&self) -> Option<usize> {
        self.reply_bound
    }

    /// The session's sign-in groups now, and their version: none, at version
    /// 0, for a session with no governor (no IdP sign-in).
    pub(crate) fn sign_in_groups(governor: Option<&Self>) -> (u64, Arc<[String]>) {
        governor.map_or_else(
            || (0, Arc::from(Vec::new())),
            |g| g.groups.read().unwrap_or_else(|e| e.into_inner()).clone(),
        )
    }

    /// The shared cell, for the delivery gate.
    pub(crate) fn groups_cell(&self) -> SignInGroups {
        Arc::clone(&self.groups)
    }

    fn expired(&self, now_unix: u64) -> bool {
        now_unix >= self.deadline.load(Ordering::SeqCst)
    }

    /// Decide whether `msg` may be dispatched (B3's deadline, B4's cap).
    ///
    /// The cap counts documents the session already holds (`open`). A request
    /// that names a document it does not hold is refused once it holds
    /// `max_open_docs`, before anything runs — so the refusal is independent of
    /// the named document's KB and discloses nothing about it.
    pub(crate) fn admit(&self, msg: &str, open: &HashSet<String>, now_unix: u64) -> Admission {
        if self.expired(now_unix) {
            return Admission::Expired;
        }
        if self.max_open_docs == 0 || open.len() < self.max_open_docs {
            return Admission::Dispatch;
        }
        let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(msg)
        else {
            return Admission::Dispatch;
        };
        // `kb/query.*` reads through the store and subscribes the session to
        // nothing, so it never counts against the cap.
        let method = obj.get("method").and_then(|m| m.as_str()).unwrap_or("");
        if method.starts_with("kb/query.") {
            return Admission::Dispatch;
        }
        let params = obj.get("params").cloned().unwrap_or_default();
        let (units, joined) = open_units(open);
        if units < self.max_open_docs {
            return Admission::Dispatch;
        }
        match requested_doc(&params) {
            Some(doc) if !open.contains(&doc) && !in_joined_kb(&doc, &joined) => {
                let id = obj.get("id").cloned().unwrap_or_default();
                Admission::Refuse(Box::new(JsonRpcResponse::error(
                    id,
                    McpError::too_many_open_docs(
                        format!(
                            "this session already holds its {} open documents",
                            self.max_open_docs
                        ),
                        self.max_open_docs,
                    ),
                )))
            }
            _ => Admission::Dispatch,
        }
    }

    /// The next control request, or never when the transport is gone.
    pub(crate) async fn next_control(gov: &mut Option<SessionGovernor>) -> SessionControl {
        match gov {
            Some(g) => match g.control.recv().await {
                Some(c) => c,
                None => std::future::pending().await,
            },
            None => std::future::pending().await,
        }
    }
}

/// What the open-document cap counts (B4): a joined KB is ONE unit, since
/// `kb/join` delivers every node of it under that one subscription; any other
/// open document is one unit each. Returns the count and the joined KB ids.
/// Counting each node instead made a KB larger than the cap unjoinable, and
/// any KB joined near it block every later open.
fn open_units(open: &HashSet<String>) -> (usize, HashSet<String>) {
    let joined: HashSet<String> = open
        .iter()
        .filter_map(|d| match mae_sync::DocAddress::parse(d) {
            Some(mae_sync::DocAddress::KbCollection { kb_id }) => Some(kb_id),
            _ => None,
        })
        .collect();
    let units = open.iter().filter(|d| !in_joined_kb(d, &joined)).count() + joined.len();
    (units, joined)
}

/// A node document of a KB the session has joined: covered by the join.
fn in_joined_kb(doc: &str, joined: &HashSet<String>) -> bool {
    matches!(
        mae_sync::DocAddress::parse(doc),
        Some(mae_sync::DocAddress::KbNode { kb_id, .. }) | Some(mae_sync::DocAddress::KbCollection { kb_id })
            if joined.contains(&kb_id)
    )
}

/// The document a request names, from the envelope's own addressing (ADR-099
/// D2): `params.doc` on `sync/*`/`docs/*`, a node on `kb/*` with `node_id`, the
/// collection on any other `kb/*` with a `kb_id`. `None` names no document.
pub(crate) fn requested_doc(params: &serde_json::Value) -> Option<String> {
    if let Some(doc) = params.get("doc").and_then(|d| d.as_str()) {
        return Some(doc.to_string());
    }
    let kb_id = params.get("kb_id").and_then(|k| k.as_str())?;
    Some(match params.get("node_id").and_then(|n| n.as_str()) {
        Some(node_id) => mae_sync::kb_node_doc_name(kb_id, node_id),
        None => mae_sync::DocAddress::KbCollection {
            kb_id: kb_id.to_string(),
        }
        .to_doc_name(),
    })
}

/// Why a renewed session may no longer hold KB `kb_id`'s documents, if it may
/// not: `not_member` (it lost read access), or `published_view_only` (it is now
/// a reader, ADR-113 Amendment 5, for instance because the renewed sign-in no
/// longer holds a draft-read group, Amendment 6). A reader is sent no KB
/// document at all, so every one it holds is closed, as the delivery gate
/// refuses them.
async fn closed_by_renewal(
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    transport: Transport,
) -> Option<&'static str> {
    if !delivery_gate::may_read(doc_store, kb_id, caller.principal, transport).await {
        return Some("not_member");
    }
    super::published_view::is_reader(doc_store, kb_id, caller, transport)
        .await
        .then_some("published_view_only")
}

/// Re-authorize every open KB document for `principal` (B3), closing each one
/// it can no longer read: unsubscribed, dropped from `session_docs`, and its
/// connection count released. Returns the closed `(doc, kb_id)` pairs for the
/// caller to report. Non-KB documents carry no KB gate and are kept.
///
/// One `kb_access` decision per KB, not per document — a joined KB holds a
/// document per node. A decision that errors (the collection is gone or
/// unreadable) closes the KB's documents: fail closed.
pub(crate) async fn reauthorize_open_docs(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    (session_id, caller, transport): (u64, Caller<'_>, Transport),
    session_docs: &mut HashSet<String>,
) -> Vec<(String, String, &'static str)> {
    let mut decided: HashMap<String, Option<&'static str>> = HashMap::new();
    let mut lost = Vec::new();
    for doc in session_docs.iter() {
        let Some(kb_id) = delivery_gate::kb_of(doc) else {
            continue;
        };
        if !decided.contains_key(&kb_id) {
            let why = closed_by_renewal(doc_store, &kb_id, caller, transport).await;
            decided.insert(kb_id.clone(), why);
        }
        if let Some(why) = decided[&kb_id] {
            lost.push((doc.clone(), kb_id, why));
        }
    }
    let docs: Vec<String> = lost.iter().map(|(d, _, _)| d.clone()).collect();
    delivery_gate::close_docs(doc_store, broadcaster, session_id, session_docs, &docs).await;
    lost
}

/// How a notification the daemon sends names its document: `doc`, the
/// envelope's document name, always; `kb_id` for any KB document and
/// `node_id` for a node document, read from the address itself. One helper,
/// so every notification naming a document addresses it the same way.
fn doc_address(doc: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut params = serde_json::Map::new();
    params.insert("doc".into(), doc.into());
    match mae_sync::DocAddress::parse(doc) {
        Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) => {
            params.insert("kb_id".into(), kb_id.into());
            params.insert("node_id".into(), node_id.into());
        }
        Some(mae_sync::DocAddress::KbCollection { kb_id }) => {
            params.insert("kb_id".into(), kb_id.into());
        }
        _ => {}
    }
    params
}

/// The notification closing one document for a session (B3/B4).
pub(crate) fn doc_closed(doc: &str, reason: &str) -> serde_json::Value {
    let mut params = doc_address(doc);
    params.insert("reason".into(), reason.into());
    serde_json::json!({ "jsonrpc": "2.0", "method": "session/doc_closed", "params": params })
}

/// Another session's y-protocols presence on `doc`, as the receiver gets it
/// (B5): the same method the sender used, `sync/awareness`, with the update as
/// sent and the daemon-stamped principal of each client id in it.
pub(crate) fn awareness_relayed(
    doc: &str,
    update_base64: &str,
    principals: &std::collections::BTreeMap<String, String>,
) -> serde_json::Value {
    let mut params = doc_address(doc);
    params.insert("update".into(), update_base64.into());
    params.insert("principals".into(), serde_json::json!(principals));
    serde_json::json!({ "jsonrpc": "2.0", "method": "sync/awareness", "params": params })
}

/// Serialize `value` and write it as one framed message. `Err` means the
/// client is gone and the session should end.
pub(crate) async fn write_json<W, T>(
    writer: &mut W,
    value: &T,
    timeout: std::time::Duration,
) -> Result<(), ()>
where
    W: tokio::io::AsyncWrite + Unpin,
    T: serde::Serialize,
{
    let body = serde_json::to_vec(value).map_err(|_| ())?;
    mae_mcp::write_framed(writer, &body, timeout)
        .await
        .map_err(|_| ())
}

/// Handle one [`SessionControl`] inside the session loop: re-authorize and
/// tell the client, per document, which it lost (`not_member`, B3). `Err`
/// means the client is gone.
pub(crate) async fn apply_control<W: tokio::io::AsyncWrite + Unpin>(
    control: SessionControl,
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    who: (u64, Caller<'_>, Transport),
    session_docs: &mut HashSet<String>,
    (writer, timeout): (&mut W, std::time::Duration),
) -> Result<(), ()> {
    match control {
        SessionControl::Reauthorize => {
            let lost = reauthorize_open_docs(doc_store, broadcaster, who, session_docs).await;
            for (doc, kb_id, reason) in &lost {
                tracing::info!(session = who.0, doc = %doc, kb_id = %kb_id,
                    "re-authorization: document closed ({reason})");
                write_json(writer, &doc_closed(doc, reason), timeout).await?;
            }
            Ok(())
        }
    }
}
