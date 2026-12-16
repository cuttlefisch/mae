//! ADR-120 D6 on the browser socket (`/ws`), through the real binary: every
//! write a session makes is in the activity record, under the person or
//! service that made it, and a write the record cannot take is not applied.
//!
//! - content updates are a write span: opened before the first update is
//!   applied, closed with the editor record's WAL range and the update count;
//! - a structural act is a span of one, with its outcome;
//! - a membership act is an `admin` event;
//! - a refused write is recorded as refused, with its kind;
//! - no event carries document text.

mod daemon_harness;
mod ws_common;

use std::time::Duration;

use mae_sync::encoding::update_to_base64;
use serde_json::{json, Value};
use ws_common::*;

const OWNER: &str = "SHA256:activity-owner";
const EDITOR: &str = "SHA256:activity-editor";
const STRANGER: &str = "SHA256:activity-stranger";
/// Text written into the node. No event may carry it.
const TEXT: &str = "never-in-the-record-7f3a";

fn ok(v: &Value) -> bool {
    v.get("error").is_none() && v.get("result").is_some()
}

fn kind(v: &Value) -> String {
    v["error"]["data"]["kind"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

/// No span tick fires within a test (an hour): a test that wants one says so
/// with [`daemon_with`]. A 60 s tick fired mid-test on a loaded host and
/// closed spans the test counted on staying open.
async fn daemon(commit_timeout_ms: u64) -> Daemon {
    daemon_with(commit_timeout_ms, 3600).await
}

async fn daemon_with(commit_timeout_ms: u64, span_close_secs: u64) -> Daemon {
    spawn(Opts {
        oauth_extra: format!(
            "[activity]\nenabled = true\ncommit_timeout_ms = {commit_timeout_ms}\n\
             span_close_secs = {span_close_secs}\n"
        ),
        ..Opts::default()
    })
    .await
}

/// The owner shares `kb` with one node `n1` and adds the editor.
async fn shared(d: &Daemon, kb: &str) -> Ws {
    let mut owner = connect_bearer(d, &d.token(OWNER, 3600)).await;
    let r = owner
        .call(1, "kb/share", kb_share(kb, &[("n1", "one", "body")]))
        .await;
    assert!(ok(&r), "{r}");
    let add = json!({"kb_id": kb, "member": EDITOR, "role": "editor", "label": "e"});
    let r = owner.call(2, "kb/add_member", add).await;
    assert!(ok(&r), "{r}");
    owner
}

/// The events of `principal`'s sessions, in commit order.
fn of(events: &[Value], principal: &str) -> Vec<Value> {
    events
        .iter()
        .filter(|e| e["principal"]["id"] == principal && e["transport"] == "ws")
        .cloned()
        .collect()
}

/// The record, once `pred` holds of it, within a minute: a span closed at
/// session end is queued, not waited for.
async fn record_until(d: &Daemon, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    for _ in 0..600 {
        let all = activity_events(d);
        if pred(&all) {
            return all;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the record never held what was expected");
}

/// An editor's three updates over one socket are one span: its open is
/// committed before the first is applied, and its close carries the WAL range
/// the editor record holds and the count of each route. A checkpoint is a
/// span of its own, a stranger's update is recorded as refused, the owner's
/// membership act is an `admin` event, and the text written is in no event.
#[tokio::test]
async fn a_socket_edit_is_a_span_with_its_wal_range_and_no_text() {
    let d = daemon(10_000).await;
    let _owner = shared(&d, "ka").await;

    let mut ws = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    let joined = ws.call(1, "kb/join", json!({"kb_id": "ka"})).await;
    assert!(ok(&joined), "{joined}");
    let mut doc = node_writer(&joined, "n1", EDITOR, epoch_of(&joined));
    for (i, title) in [format!("{TEXT}-a"), format!("{TEXT}-b")]
        .iter()
        .enumerate()
    {
        let update = update_to_base64(&doc.set_title(title));
        // A stray `doc` the handler never reads must not re-key the span.
        let p = json!({"kb_id": "ka", "node_id": "n1", "update": update, "doc": "stray"});
        let r = ws.call(10 + i as u64, "kb/node_update", p).await;
        assert!(ok(&r), "{r}");
    }
    let update = update_to_base64(&doc.set_title(&format!("{TEXT}-c")));
    let doc_name = mae_sync::kb_node_doc_name("ka", "n1");
    let p = json!({"doc": doc_name, "kb_id": "ka", "update": update});
    let r = ws.call(12, "sync/update", p).await;
    assert!(ok(&r), "{r}");
    let p = json!({"kb_id": "ka", "node_id": "n1", "name": format!("{TEXT}-name")});
    let r = ws.call(13, "kb/history.checkpoint", p).await;
    assert!(ok(&r), "{r}");
    // A delete naming no document acts on the handler's "default": recorded.
    let _ = ws.call(14, "docs/delete", json!({})).await;

    let mut stranger = connect_bearer(&d, &d.token(STRANGER, 3600)).await;
    let p = json!({"kb_id": "ka", "node_id": "n1", "update": update});
    let r = stranger.call(1, "kb/node_update", p).await;
    assert_eq!(kind(&r), "not_member", "{r}");
    drop(ws);
    drop(stranger);

    let all = record_until(&d, |all| {
        of(all, EDITOR)
            .iter()
            .filter(|e| e["kind"] == "write_span_close")
            .count()
            == 3
    })
    .await;
    let text = serde_json::to_string(&all).unwrap();
    assert!(!text.contains(TEXT), "an event carries document text");

    // `kb/join` can file a join request, a membership act: an `admin` event.
    let (joins, editor): (Vec<Value>, Vec<Value>) = of(&all, EDITOR)
        .into_iter()
        .partition(|e| e["kind"] == "admin");
    assert_eq!(joins.len(), 1, "{joins:#?}");
    assert_eq!(joins[0]["route"], "kb/join");
    let kinds: Vec<&str> = editor.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    // The update span opens; the checkpoint closes it (an act stands alone),
    // then opens and closes its own.
    assert_eq!(
        kinds,
        [
            "write_span_open",
            "write_span_close",
            "write_span_open",
            "write_span_close",
            "write_span_open",
            "write_span_close"
        ],
        "{editor:#?}"
    );
    assert_eq!(editor[4]["route"], "docs/delete");
    assert_eq!(editor[5]["route"], "docs/delete");
    let (open, close) = (&editor[0], &editor[1]);
    for e in [open, close] {
        assert_eq!(e["kb_id"], "ka");
        assert_eq!(e["node_ids"], json!(["n1"]));
        assert_eq!(e["route"], "kb/node_update", "a span is named by its first");
        assert_eq!(e["principal"]["kind"], "service", "a self-issued token");
        assert!(e["session"].is_string(), "the connection's session id");
        assert_eq!(e["outcome"]["result"], "ok");
    }
    assert_eq!(open["session"], close["session"]);
    assert_eq!(close["detail"]["updates"], 3);
    assert_eq!(
        close["detail"]["routes"],
        json!({"kb/node_update": 2, "sync/update": 1})
    );
    let (from, to) = (&close["wal"]["from"], &close["wal"]["to"]);
    assert_eq!(
        &open["wal"]["from"], from,
        "the close names the open's start"
    );
    let span = to.as_i64().unwrap() - from.as_i64().unwrap();
    assert!(span >= 3, "three updates past the start: {from}..{to}");

    let (cp_open, cp_close) = (&editor[2], &editor[3]);
    assert_eq!(cp_open["route"], "kb/history.checkpoint");
    assert_eq!(cp_close["detail"]["updates"], 1);
    assert_eq!(cp_close["outcome"]["result"], "ok");

    // The stranger's first write was refused: its span opened and closed as
    // that refusal, with nothing written.
    let stranger = of(&all, STRANGER);
    let last = stranger.last().expect("the stranger's attempt");
    assert_eq!(last["kind"], "write_span_close", "{stranger:#?}");
    assert_eq!(last["outcome"]["result"], "refused");
    assert_eq!(last["outcome"]["kind"], "not_member");
    assert_eq!(last["detail"]["updates"], 0);
    assert_eq!(last["wal"]["from"], last["wal"]["to"]);

    let admin = of(&all, OWNER)
        .into_iter()
        .find(|e| e["kind"] == "admin" && e["route"] == "kb/add_member")
        .expect("the owner's add_member, as an admin event");
    assert_eq!(admin["kb_id"], "ka");
}

/// While the record cannot take an event, an edit over the socket is refused
/// `activity_record_unavailable` and is **not applied**: its span could not
/// be opened, so the update never reached the store.
#[tokio::test]
async fn an_edit_the_record_cannot_take_is_refused_and_not_applied() {
    // The commit timeout decides only the commit the held lock blocks: it is
    // far above any unblocked commit, even on a loaded host. At 300 ms the
    // socket's own upgrade was refused under load before the test began.
    let d = daemon(5_000).await;
    let _owner = shared(&d, "kb").await;
    let mut ws = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    let joined = ws.call(1, "kb/join", json!({"kb_id": "kb"})).await;
    assert!(ok(&joined), "{joined}");
    let mut doc = node_writer(&joined, "n1", EDITOR, epoch_of(&joined));
    let update = update_to_base64(&doc.set_title(TEXT));
    let p = json!({"kb_id": "kb", "node_id": "n1", "update": update});

    let path = find_file(d.root(), "activity.db").expect("the activity record");
    let held = mae_daemon::activity::store::ActivityDb::open(&path).unwrap();
    held.connection().execute("BEGIN IMMEDIATE").unwrap();
    let r = ws.call(2, "kb/node_update", p).await;
    held.connection().execute("ROLLBACK").unwrap();
    assert_eq!(kind(&r), "activity_record_unavailable", "{r}");

    let mut fresh = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    let rejoined = fresh.call(1, "kb/join", json!({"kb_id": "kb"})).await;
    assert!(ok(&rejoined), "{rejoined}");
    let title = node_writer(&rejoined, "n1", EDITOR, epoch_of(&rejoined)).title();
    assert_eq!(title, "one", "the refused update was applied");
}

/// A span closes on the tick, every `span_close_secs`, while its session is
/// still open: a long editing session is not one span the length of the day,
/// and an edit is in the record within a period even if the socket never
/// closes. The next update opens a new span.
#[tokio::test]
async fn an_open_session_closes_its_span_on_the_tick() {
    let d = daemon_with(10_000, 1).await;
    let _owner = shared(&d, "kt").await;
    let mut ws = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    let joined = ws.call(1, "kb/join", json!({"kb_id": "kt"})).await;
    assert!(ok(&joined), "{joined}");
    let mut doc = node_writer(&joined, "n1", EDITOR, epoch_of(&joined));
    let edit = |doc: &mut mae_sync::kb::KbNodeDoc, t: &str| {
        let u = update_to_base64(&doc.set_title(t));
        json!({"kb_id": "kt", "node_id": "n1", "update": u})
    };
    let r = ws.call(2, "kb/node_update", edit(&mut doc, "first")).await;
    assert!(ok(&r), "{r}");
    let closes = |all: &[Value]| {
        of(all, EDITOR)
            .into_iter()
            .filter(|e| e["kind"] == "write_span_close")
            .collect::<Vec<_>>()
    };
    let all = record_until(&d, |all| closes(all).len() == 1).await;
    assert_eq!(closes(&all)[0]["detail"]["updates"], 1);

    let r = ws.call(3, "kb/node_update", edit(&mut doc, "second")).await;
    assert!(ok(&r), "{r}");
    let all = record_until(&d, |all| closes(all).len() == 2).await;
    let opens = of(&all, EDITOR)
        .into_iter()
        .filter(|e| e["kind"] == "write_span_open")
        .count();
    assert_eq!(opens, 2, "the update after a close opens a new span");
    drop(ws);
}

/// A session that writes more documents than `MAX_OPEN_SPANS` holds at most
/// that many spans open: the oldest is closed, recorded, to make room, so a
/// session naming many documents costs bounded memory.
#[tokio::test]
async fn a_session_holds_a_bounded_number_of_open_spans() {
    use mae_sync::text::TextSync;
    let max = mae_daemon::collab_handler::write_record::MAX_OPEN_SPANS;
    let d = daemon(10_000).await;
    let mut ws = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    for i in 0..=max {
        let mut t = TextSync::with_client_id("", 7);
        let u = update_to_base64(&t.insert(0, "x"));
        let p = json!({"doc": format!("cap-{i}.txt"), "update": u});
        let r = ws.call(i as u64 + 1, "sync/update", p).await;
        assert!(ok(&r), "{r}");
    }
    let closes = |all: &[Value]| {
        of(all, EDITOR)
            .into_iter()
            .filter(|e| e["kind"] == "write_span_close")
            .count()
    };
    let all = record_until(&d, |all| closes(all) >= 1).await;
    assert_eq!(
        closes(&all),
        1,
        "only the oldest is closed; the socket is open"
    );
    let opens = of(&all, EDITOR)
        .into_iter()
        .filter(|e| e["kind"] == "write_span_open")
        .count();
    assert_eq!(opens, max + 1);
    drop(ws);
}

/// A document name longer than a span key may be is never held: its write is
/// a span of its own, closed before the answer, with the socket still open.
#[tokio::test]
async fn a_long_document_name_is_not_held_open() {
    use mae_sync::text::TextSync;
    let limit = mae_daemon::collab_handler::write_record::MAX_SPAN_KEY_BYTES;
    let d = daemon(10_000).await;
    let mut ws = connect_bearer(&d, &d.token(EDITOR, 3600)).await;
    let mut t = TextSync::with_client_id("", 7);
    let u = update_to_base64(&t.insert(0, "x"));
    let doc = format!("{}.txt", "l".repeat(limit + 1));
    let r = ws
        .call(1, "sync/update", json!({"doc": doc, "update": u}))
        .await;
    assert!(ok(&r), "{r}");
    let close = |all: &[Value]| {
        of(all, EDITOR)
            .into_iter()
            .filter(|e| e["kind"] == "write_span_close")
            .count()
    };
    let all = record_until(&d, |all| close(all) == 1).await;
    let mine = of(&all, EDITOR);
    let c = mine
        .iter()
        .find(|e| e["kind"] == "write_span_close")
        .unwrap();
    assert_eq!(c["detail"]["updates"], 1);
    assert_eq!(c["outcome"]["result"], "ok");
    drop(ws);
}
