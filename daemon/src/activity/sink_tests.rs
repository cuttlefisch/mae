//! The JSON-lines sink (`[activity] json_lines`): each committed event as one
//! line a log store can read, written before the request it records is
//! answered, verifiable against the chain, and never able to fail a commit.

use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::chain::{self, Link};
use super::event::*;
use super::export::{self, Filter};
use super::session::SessionKey;
use super::store::{ActivityDb, Entry};
use super::writer::{ActivityRecord, Signing, Sink, SINK_QUEUE_BATCHES};
use super::{ActivitySettings, JsonLines};

/// A sink a test can read back.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn lines(&self) -> Vec<Value> {
        let bytes = self.0.lock().unwrap().clone();
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).expect("each line is one JSON object"))
            .collect()
    }
}

/// A sink that never returns, as a pipe nobody reads would.
struct Stuck;

impl Write for Stuck {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        loop {
            std::thread::park();
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Wait, bounded, for `f` to hold: the sink runs on its own thread.
/// `f`, within a minute: a bound on a wait, never a budget the test checks.
async fn eventually(f: impl Fn() -> bool) {
    for _ in 0..2400 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(f(), "never held");
}

/// A sink whose every write fails, as a closed stdout would.
struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
}

/// A commit timeout no load reaches: these tests check what a commit
/// does, never how fast. At the 2 s default, a commit on a host running
/// the whole suite was refused, and `a_stuck_sink_never_delays_a_commit`
/// failed for it.
fn settings() -> ActivitySettings {
    ActivitySettings {
        enabled: true,
        json_lines: JsonLines::Stdout,
        commit_timeout_ms: 60_000,
        ..ActivitySettings::default()
    }
}

fn read_of(kb: &str) -> Entry {
    let mut ev = Event::new(EventKind::Read, super::now_us(), Transport::Https);
    ev.kb_id = Some(kb.to_string());
    Entry::of(ev)
}

fn b64(v: &Value) -> Vec<u8> {
    data_encoding::BASE64
        .decode(v.as_str().expect("a base64 string").as_bytes())
        .unwrap()
}

/// Every committed event is one line, in commit order, carrying the exact
/// bytes the chain hashes: its `body_hash` and its `gseq` check out, and the
/// readable `event` is that body.
#[tokio::test]
async fn json_lines_print_each_committed_event_with_its_chain_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let sink = Captured::default();
    let rec = ActivityRecord::start_with_sink(
        &path,
        settings(),
        SessionKey::generate(),
        Some(Box::new(sink.clone()) as Sink),
        SINK_QUEUE_BATCHES,
    );
    let kbs = ["kb-alpha", "kb-beta", "kb-gamma"];
    for kb in kbs {
        rec.commit(read_of(kb)).await.unwrap();
    }
    eventually(|| sink.lines().len() == kbs.len()).await;

    let lines = sink.lines();
    for (i, line) in lines.iter().enumerate() {
        assert_eq!(line["type"], "event");
        let link = Link::parse(&b64(&line["link"])).unwrap();
        let body = b64(&line["body"]);
        assert_eq!(
            link.body_hash,
            chain::body_hash(&body),
            "line {i}: body hash"
        );
        assert_eq!(link.gseq, i as u64 + 1, "line {i}: gseq runs without a gap");
        let decoded: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            line["event"], decoded,
            "line {i}: `event` is the body itself"
        );
        assert_eq!(line["event"]["kb_id"], kbs[i], "line {i}: in commit order");
    }

    // The same bytes as the operator's export: the sink is the export's
    // `event` line plus the readable body, never a second encoding.
    let db = ActivityDb::open(&path).unwrap();
    let mut out = Vec::new();
    export::export(&db, &Filter::default(), false, &mut out).unwrap();
    let exported: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|v: &Value| v["type"] == "event")
        .collect();
    assert_eq!(exported.len(), lines.len());
    for (e, l) in exported.iter().zip(&lines) {
        assert_eq!((&e["link"], &e["body"]), (&l["link"], &l["body"]));
    }
}

/// A sink that cannot be written never fails or delays a commit: the event is
/// committed, the request may be answered, and the failure is counted.
#[tokio::test]
async fn a_failing_sink_never_fails_the_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let rec = ActivityRecord::start_with_sink(
        &path,
        settings(),
        SessionKey::generate(),
        Some(Box::new(Broken) as Sink),
        SINK_QUEUE_BATCHES,
    );
    rec.commit(read_of("kb-alpha")).await.unwrap();
    rec.commit(read_of("kb-beta")).await.unwrap();
    eventually(|| rec.json_lines_failed() == 2).await;
    assert!(rec.healthy(), "a sink failure is not a record failure");
    let db = ActivityDb::open(&path).unwrap();
    assert_eq!(db.last_gseq().unwrap(), 2, "both events are in the record");
}

/// A sink nobody reads never holds a commit: each is acknowledged, the record stays healthy, and the batches the
/// full queue could not take are counted, still in the record.
#[tokio::test]
async fn a_stuck_sink_never_delays_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let rec = ActivityRecord::start_with_sink(
        &path,
        settings(),
        SessionKey::generate(),
        Some(Box::new(Stuck) as Sink),
        2,
    );
    // A commit held by the sink would fail at `commit_timeout_ms`
    // (`Unavailable`): each succeeding is the check, with no clock in it.
    for i in 0..6 {
        rec.commit(read_of(&format!("kb-{i}"))).await.unwrap();
    }
    assert!(rec.healthy());
    // One batch is in the stuck write and two wait in the queue: the rest
    // are dropped, counted.
    assert!(
        rec.json_lines_dropped() >= 3,
        "{}",
        rec.json_lines_dropped()
    );
    let db = ActivityDb::open(&path).unwrap();
    assert_eq!(db.last_gseq().unwrap(), 6, "every event is in the record");
}

/// `json_lines` parses from daemon.toml, refuses anything but its three
/// values, and is left out of the settings digest while off: a configuration
/// that does not use it keeps the digest it had.
#[test]
fn json_lines_setting_parses_and_keeps_the_digest_while_off() {
    let parse = |s: &str| toml::from_str::<ActivitySettings>(s);
    assert_eq!(parse("").unwrap().json_lines, JsonLines::Off);
    assert_eq!(
        parse("json_lines = \"stdout\"").unwrap().json_lines,
        JsonLines::Stdout
    );
    assert_eq!(
        parse("json_lines = \"stderr\"").unwrap().json_lines,
        JsonLines::Stderr
    );
    assert!(parse("json_lines = \"file\"").is_err());
    assert!(parse("json_lines = true").is_err());

    let off = serde_json::to_value(ActivitySettings::default()).unwrap();
    assert!(off.get("json_lines").is_none(), "off is not serialized");
    let on = ActivitySettings {
        json_lines: JsonLines::Stderr,
        ..ActivitySettings::default()
    };
    assert_ne!(on.digest(), ActivitySettings::default().digest());
}

/// What the record's copies failed to write is read where its counters are
/// (D13): `activity status` carries the head lines lost and the JSON lines
/// failed and dropped, each as counted, beside the heads that failed.
#[tokio::test]
async fn the_status_reports_what_the_copies_failed_to_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let rec = ActivityRecord::start_with(
        &path,
        settings(),
        SessionKey::generate(),
        Some(Box::new(Broken) as Sink),
        SINK_QUEUE_BATCHES,
        Some(Signing {
            identity: Arc::new(mae_mcp::identity::Identity::generate("daemon")),
            lines: Box::new(Broken) as Sink,
        }),
    );
    rec.commit(read_of("kb-alpha")).await.unwrap();
    rec.commit(read_of("kb-beta")).await.unwrap();
    // The first batch's head prints a line for each chain, both lost.
    eventually(|| rec.json_lines_failed() == 2 && rec.head_lines_lost() >= 2).await;
    let v = rec.status().to_value();
    assert_eq!(v["json_lines_failed"], 2, "{v}");
    assert_eq!(v["head_lines_lost"], rec.head_lines_lost(), "{v}");
    assert_eq!(v["json_lines_dropped"], 0, "{v}");
    assert_eq!(v["heads_failed"], 0, "{v}");
    assert_eq!(v["healthy"], true, "{v}");
}
