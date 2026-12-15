//! ADR-120 D6 for a collab session that carries the activity record (the
//! browser socket, `/ws`): what a session writes, and who wrote it.
//!
//! - **Content updates** (`sync/update`, `kb/node_update`) are counted into a
//!   write span per document. The span's `write_span_open` is committed
//!   **before** the first update is applied, and a span that cannot be opened
//!   refuses the update: no edit reaches the store unrecorded. The span closes
//!   at session end and on a tick every `activity.span_close_secs`, as
//!   `write_span_close` with the WAL range from the editor record and the
//!   update count. Recording every update would be one event per keystroke.
//! - **Structural acts** (add, remove, rollback, checkpoint, delete, a
//!   collection op, a share) are a span of one: opened before the act,
//!   closed with its outcome before the answer.
//! - **Membership, policy, registry and credential acts** are an `admin`
//!   event after the effect, before the answer (D6 rule 1).
//! - **Refusals** go through the record's one coalescing path.
//!
//! An event never carries document text: ids, routes, WAL ids and counts.
//!
//! Not built here (ADR-120 P1b): startup closing of a span a crash left open,
//! from the editor record; a span closing when its document is closed rather
//! than on the tick; reads on this transport; write-ahead for a token mint.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use mae_mcp::protocol::{JsonRpcResponse, McpError};
use serde_json::{json, Value};
use tracing::warn;

use super::method_authz::{Method, WriteClass};
use crate::activity::event::{
    rpc_error_outcome, truncate, Event, EventKind, OutcomeResult, Principal, Transport,
    CLAIM_MAX_BYTES,
};
use crate::activity::now_us;
use crate::activity::store::Entry;
use crate::activity::writer::{ActivityRecord, Unavailable};
use crate::doc_editors::EditorsSince;
use crate::doc_store::DocStore;

/// Most write spans one session holds open at once. At the cap, the oldest
/// is closed before another opens: a session naming many documents costs a
/// bounded amount of memory, and every span is still opened and closed.
pub const MAX_OPEN_SPANS: usize = 256;

/// The document a write lands in, as its handler names it.
///
/// @ai-caution: [activity-record] This must be the document the handler
/// writes, or a span is keyed, ranged and attributed to the wrong one, and the
/// caller chooses which. `kb/node_update` and `kb/history.*` write the node
/// (`kb_id` + `node_id`); `kb/collection_*` write the collection whatever
/// `node_id` says (it stays the event's claim); no `kb/*` handler reads `doc`.
/// `sync/*` and `docs/*` handlers read `doc`, and `sync/share` and
/// `docs/delete` default a missing one to `"default"` (`sync/update` refuses
/// it).
fn written_doc(route: &str, params: &Value) -> Option<String> {
    let s = |k: &str| params.get(k).and_then(Value::as_str);
    let collection = |kb_id: &str| {
        mae_sync::DocAddress::KbCollection {
            kb_id: kb_id.to_string(),
        }
        .to_doc_name()
    };
    if route.starts_with("kb/collection_") {
        return Some(collection(s("kb_id")?));
    }
    if route.starts_with("kb/") {
        let kb_id = s("kb_id")?;
        return Some(match s("node_id") {
            Some(node_id) => mae_sync::kb_node_doc_name(kb_id, node_id),
            None => collection(kb_id),
        });
    }
    Some(s("doc").unwrap_or("default").to_string())
}

/// The longest document name held as a span's key. A longer one (a client's
/// choice, up to the frame size) gets a span of its own, opened before the
/// write and closed after it, so nothing of that size is kept.
pub const MAX_SPAN_KEY_BYTES: usize = 1024;

/// One write a message asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteOp {
    /// The request's JSON-RPC id, for an answer made in its place.
    pub id: Value,
    class: WriteClass,
    route: String,
    doc: Option<String>,
    kb_id: Option<String>,
    node_id: Option<String>,
}

#[derive(Debug)]
struct Span {
    op: WriteOp,
    opened_us: i64,
    /// The document's WAL high-water mark when the span opened: its updates
    /// all have larger ids.
    wal_from: u64,
    updates: u64,
    routes: BTreeMap<String, u64>,
}

/// A session's writes, as the activity record holds them.
pub struct WriteRecorder {
    record: Arc<ActivityRecord>,
    principal: Principal,
    /// What the editor record attributes this session's updates to (the
    /// session's authenticated principal), to read its WAL range back.
    editor: String,
    session: Option<String>,
    spans: HashMap<String, Span>,
    /// The structural act in flight between [`Self::before`] and
    /// [`Self::after`].
    act: Option<Span>,
}

impl WriteRecorder {
    pub fn new(
        record: Arc<ActivityRecord>,
        principal: Principal,
        editor: String,
        session: Option<String>,
    ) -> Self {
        WriteRecorder {
            record,
            principal,
            editor,
            session,
            spans: HashMap::new(),
            act: None,
        }
    }

    /// How often the session loop closes spans that have run their period.
    pub fn tick_every(&self) -> Duration {
        Duration::from_secs(self.record.settings().span_close_secs.max(1))
    }

    /// The write a request asks for, if it asks for one. A request this
    /// cannot read is not a write here: the dispatcher refuses it.
    pub fn classify(msg: &str) -> Option<WriteOp> {
        let v: Value = serde_json::from_str(msg).ok()?;
        let route = v.get("method")?.as_str()?;
        let class = Method::parse(route)?.write_class();
        if class == WriteClass::NoWrite {
            return None;
        }
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        let doc = written_doc(route, &params);
        let s = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
        let (kb_id, node_id) = match doc.as_deref().and_then(mae_sync::DocAddress::parse) {
            Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) => (Some(kb_id), Some(node_id)),
            Some(mae_sync::DocAddress::KbCollection { kb_id }) => (Some(kb_id), s("node_id")),
            _ => (s("kb_id"), s("node_id")),
        };
        Some(WriteOp {
            id: v.get("id").cloned().unwrap_or(Value::Null),
            class,
            route: route.to_string(),
            doc,
            kb_id,
            node_id,
        })
    }

    /// Before `op` is applied. `Err`: it must not be, and the caller is
    /// answered `activity_record_unavailable`.
    pub async fn before(&mut self, op: &WriteOp, store: &DocStore) -> Result<(), Unavailable> {
        if !self.record.healthy() {
            return Err(Unavailable);
        }
        match op.class {
            WriteClass::NoWrite | WriteClass::Admin => Ok(()),
            WriteClass::Update => {
                let Some(doc) = op.doc.clone() else {
                    return Ok(()); // refused by the dispatcher: recorded after
                };
                let period = self.period_us();
                if let Some(span) = self.spans.get(&doc) {
                    if now_us() - span.opened_us < period {
                        return Ok(());
                    }
                    let span = self.spans.remove(&doc).expect("just read");
                    let _ = self.close(&doc, span, None, store, false).await;
                }
                if doc.len() > MAX_SPAN_KEY_BYTES {
                    self.act = Some(self.open(op, &doc, store).await?);
                    return Ok(());
                }
                self.make_room(store).await;
                let span = self.open(op, &doc, store).await?;
                self.spans.insert(doc, span);
                Ok(())
            }
            WriteClass::Act => {
                let Some(doc) = op.doc.clone() else {
                    return Ok(());
                };
                // The act stands alone: an update span on its document closes
                // first, so the act's range is its own.
                if let Some(span) = self.spans.remove(&doc) {
                    let _ = self.close(&doc, span, None, store, false).await;
                }
                self.act = Some(self.open(op, &doc, store).await?);
                Ok(())
            }
        }
    }

    /// After `op` was dispatched and answered `resp`, before that answer is
    /// sent. `Err`: the answer must be replaced by
    /// `activity_record_unavailable` (the effect, if any, is attributed in the
    /// editor record or its own store, from which D6 reconciles it).
    pub async fn after(
        &mut self,
        op: &WriteOp,
        resp: &JsonRpcResponse,
        store: &DocStore,
    ) -> Result<(), Unavailable> {
        let outcome = resp.error.as_ref().map(|e| {
            let v = serde_json::to_value(e).unwrap_or(Value::Null);
            rpc_error_outcome(&v)
        });
        match op.class {
            WriteClass::NoWrite => Ok(()),
            // A span of its own (a document name too long to hold).
            WriteClass::Update if self.act.is_some() => self.close_act(op, outcome, store).await,
            WriteClass::Update => {
                let span = op.doc.as_ref().and_then(|d| self.spans.get_mut(d));
                match (span, outcome) {
                    (Some(span), None) => {
                        span.updates += 1;
                        *span.routes.entry(op.route.clone()).or_default() += 1;
                        Ok(())
                    }
                    // The span's first update was refused: close it with the
                    // refusal, committed before the answer, so an attempt
                    // that changed nothing reads as one.
                    (Some(span), Some(refused)) if span.updates == 0 => {
                        let doc = op.doc.clone().expect("a span has a document");
                        let span = self.spans.remove(&doc).expect("just read");
                        self.close(&doc, span, Some(refused), store, true).await
                    }
                    (_, Some((result, kind))) => self.refusal(op, result, kind).await,
                    (None, None) => Ok(()),
                }
            }
            WriteClass::Act => self.close_act(op, outcome, store).await,
            WriteClass::Admin => match outcome {
                None => {
                    let ev = self.event(EventKind::Admin, op);
                    self.record.commit(Entry::of(ev)).await
                }
                Some((result, kind)) => self.refusal(op, result, kind).await,
            },
        }
    }

    /// Close the one-write span [`Self::before`] opened for `op`, with its
    /// outcome, before the answer. With none open (the write named no
    /// document), a refusal is still recorded.
    async fn close_act(
        &mut self,
        op: &WriteOp,
        outcome: Option<(OutcomeResult, String)>,
        store: &DocStore,
    ) -> Result<(), Unavailable> {
        match (self.act.take(), op.doc.clone()) {
            (Some(span), Some(doc)) => {
                let span = Span {
                    updates: u64::from(outcome.is_none()),
                    ..span
                };
                self.close(&doc, span, outcome, store, true).await
            }
            _ => match outcome {
                Some((result, kind)) => self.refusal(op, result, kind).await,
                None => Ok(()),
            },
        }
    }

    /// At [`MAX_OPEN_SPANS`], close the oldest span.
    async fn make_room(&mut self, store: &DocStore) {
        if self.spans.len() < MAX_OPEN_SPANS {
            return;
        }
        let oldest = self
            .spans
            .iter()
            .min_by_key(|(_, s)| s.opened_us)
            .map(|(d, _)| d.clone());
        if let Some(doc) = oldest {
            let span = self.spans.remove(&doc).expect("just found");
            let _ = self.close(&doc, span, None, store, false).await;
        }
    }

    /// Close every span that has run its period (the tick).
    pub async fn close_aged(&mut self, store: &DocStore) {
        let (now, period) = (now_us(), self.period_us());
        let aged: Vec<String> = self
            .spans
            .iter()
            .filter(|(_, s)| now - s.opened_us >= period)
            .map(|(d, _)| d.clone())
            .collect();
        for doc in aged {
            let span = self.spans.remove(&doc).expect("just listed");
            let _ = self.close(&doc, span, None, store, false).await;
        }
    }

    /// Close every open span: the session is ending.
    pub async fn close_all(&mut self, store: &DocStore) {
        let spans: Vec<(String, Span)> = self.spans.drain().collect();
        for (doc, span) in spans {
            let _ = self.close(&doc, span, None, store, false).await;
        }
    }

    /// The answer a write gets when the record cannot take its event.
    pub fn unavailable(id: Value) -> JsonRpcResponse {
        JsonRpcResponse::error(
            id,
            McpError::activity_record_unavailable(
                "the activity record cannot take this write's event; retry".to_string(),
            ),
        )
    }

    fn period_us(&self) -> i64 {
        let secs = self.record.settings().span_close_secs.max(1);
        i64::try_from(secs).unwrap_or(i64::MAX / 1_000_000) * 1_000_000
    }

    fn event(&self, kind: EventKind, op: &WriteOp) -> Event {
        let mut ev = Event::new(kind, now_us(), Transport::Ws);
        ev.principal = self.principal.clone();
        ev.session = self.session.clone();
        ev.route = Some(op.route.clone());
        ev.kb_id = op.kb_id.as_deref().map(|k| truncate(k, CLAIM_MAX_BYTES));
        ev.node_ids = op
            .node_id
            .as_deref()
            .map(|n| vec![truncate(n, CLAIM_MAX_BYTES)]);
        ev
    }

    /// Commit a span's open. `Err`: the write must not be applied.
    async fn open(&self, op: &WriteOp, doc: &str, store: &DocStore) -> Result<Span, Unavailable> {
        // Without the starting point the span cannot be tied to the editor
        // record, so the write is refused like any other unrecordable one.
        let from = store.wal_high_water(doc).await.map_err(|e| {
            warn!(doc = %doc, error = %e, "activity: a write span's start could not be read");
            Unavailable
        })?;
        let mut ev = self.event(EventKind::WriteSpanOpen, op);
        ev.wal = Some((wal_i64(from), wal_i64(from)));
        self.record.commit(Entry::of(ev.clone())).await?;
        Ok(Span {
            op: op.clone(),
            opened_us: ev.at_us,
            wal_from: from,
            updates: 0,
            routes: BTreeMap::new(),
        })
    }

    /// Record a span's close, with the editor record's WAL range. `wait`:
    /// committed before an answer (an act, or a refused first update);
    /// otherwise queued (the tick, the session's end), and a close that
    /// cannot be queued leaves the span open in the record, as a crash would.
    async fn close(
        &self,
        doc: &str,
        span: Span,
        outcome: Option<(OutcomeResult, String)>,
        store: &DocStore,
        wait: bool,
    ) -> Result<(), Unavailable> {
        let to = match store.editors_since_wal(doc, span.wal_from).await {
            Ok(EditorsSince::Known(rows)) => rows
                .iter()
                .filter(|r| r.editor == self.editor)
                .map(|r| r.last_wal_id)
                .max()
                .unwrap_or(span.wal_from),
            _ => span.wal_from,
        };
        let mut ev = self.event(EventKind::WriteSpanClose, &span.op);
        ev.wal = Some((wal_i64(span.wal_from), wal_i64(to)));
        ev.detail = json!({ "updates": span.updates, "routes": span.routes });
        if let Some((result, kind)) = outcome {
            ev.result = result;
            ev.outcome_kind = Some(kind);
        }
        let done = if wait {
            self.record.commit(Entry::of(ev)).await
        } else {
            self.record.submit(Entry::of(ev)).await
        };
        if done.is_err() {
            warn!(doc = %doc, "activity: a write span's close was not recorded");
        }
        done
    }

    async fn refusal(
        &self,
        op: &WriteOp,
        result: OutcomeResult,
        kind: String,
    ) -> Result<(), Unavailable> {
        let class_kind = match op.class {
            WriteClass::Admin => EventKind::Admin,
            _ => EventKind::Request,
        };
        let mut ev = self.event(class_kind, op);
        ev.result = result;
        ev.outcome_kind = Some(kind);
        self.record.commit_refusal(Entry::of(ev.clone()), &ev).await
    }
}

fn wal_i64(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod written_doc_tests {
    use super::written_doc;
    use serde_json::json;

    fn node(kb: &str, n: &str) -> Option<String> {
        Some(mae_sync::kb_node_doc_name(kb, n))
    }

    fn coll(kb: &str) -> Option<String> {
        Some(
            mae_sync::DocAddress::KbCollection {
                kb_id: kb.to_string(),
            }
            .to_doc_name(),
        )
    }

    /// Each route is keyed on the document its handler writes, whatever else
    /// the caller sends: a stray `doc` on a node write, or a stray `node_id`
    /// on a collection write, must not choose the span.
    #[test]
    fn a_span_is_keyed_on_the_document_the_handler_writes() {
        let stray = json!({"kb_id": "k", "node_id": "n", "doc": "stray"});
        for route in [
            "kb/node_update",
            "kb/history.checkpoint",
            "kb/history.rollback",
        ] {
            assert_eq!(written_doc(route, &stray), node("k", "n"), "{route}");
        }
        for route in [
            "kb/collection_op",
            "kb/collection_node_add",
            "kb/collection_node_remove",
        ] {
            assert_eq!(written_doc(route, &stray), coll("k"), "{route}");
        }
        assert_ne!(node("k", "n"), coll("k"), "the oracle tells them apart");
        let p = json!({"doc": "a.txt", "kb_id": "k", "node_id": "n"});
        assert_eq!(written_doc("sync/update", &p).as_deref(), Some("a.txt"));
        for route in ["sync/share", "docs/delete"] {
            assert_eq!(written_doc(route, &json!({})).as_deref(), Some("default"));
        }
        assert_eq!(
            written_doc("kb/node_update", &json!({"node_id": "n"})),
            None
        );
    }
}
