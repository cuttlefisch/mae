//! The writer (ADR-120 D5): one task drains a bounded queue in group commits,
//! and every request awaits its own event's commit before it is answered.
//!
//! - **Group commit with no timer.** The writer takes everything waiting, up
//!   to [`MAX_BATCH_EVENTS`], into one transaction; while it commits, the next
//!   batch gathers.
//! - **Fail closed.** A full queue makes a request wait for space, and the
//!   wait for space and for the commit together are bounded by
//!   `commit_timeout_ms`. Past it, or with the writer failed, the caller gets
//!   [`Unavailable`] and must send nothing of its answer.
//! - **Recovery by itself (D13).** A failed batch is retried, and the first
//!   successful commit returns the record to healthy. A record whose file
//!   cannot be opened starts unhealthy and keeps trying to open it.
//!
//! @ai-caution: [security] [`ActivityRecord::commit`] returning `Ok` is the
//! ONLY permission to answer a recorded request. Answering after a timeout,
//! or before awaiting it, is an answered read with no record: the gap the
//! requirement forbids.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use super::coalesce::Coalescer;
use super::event::{Chain, Event, EventKind, OutcomeResult};
use super::head::SignedHead;
use super::session::SessionKey;
use super::store::{ActivityDb, Entry, Tip};
use super::ActivitySettings;

/// D5: a batch is everything waiting, up to this many events.
pub const MAX_BATCH_EVENTS: usize = 512;
/// The refusal kind a request gets when its event could not be committed.
pub const UNAVAILABLE_KIND: &str = "activity_record_unavailable";
/// D13's stable log messages.
pub const LOG_UNAVAILABLE: &str = "activity_record_unavailable";
pub const LOG_RECOVERED: &str = "activity_record_recovered";
/// How long a clean stop waits for requests already in flight to commit their
/// events before it writes `daemon_stop`. Each is bounded by its own commit
/// timeout once its dispatch ends; this bounds a dispatch that does not end
/// (a stalled upload). Ten seconds, plus the writer's own five-second stop,
/// stays well inside systemd's default 90-second stop timeout, so a stuck
/// request cannot turn a clean stop into a kill that loses `daemon_stop`.
pub const STOP_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// D13's log message when [`STOP_DRAIN_TIMEOUT`] passed with requests still
/// in flight: their events may land after `daemon_stop`, or not at all.
pub const LOG_STOP_DRAIN_TIMEOUT: &str = "activity_record_stop_drain_timeout";

/// The record could not take an event in time: refuse the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unavailable;

enum Msg {
    Append {
        entry: Box<Entry>,
        events: usize,
        ack: Option<oneshot::Sender<bool>>,
    },
    Stop(oneshot::Sender<()>),
    /// Wakes the writer to sign a head if one is due (D7's tick).
    Tick,
}

/// What `activity status` reports (D13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub healthy: bool,
    pub unavailable_total: u64,
    pub queue_depth: usize,
    pub last_commit_age_ms: Option<u64>,
    /// Seconds since this writer last signed a head; `None` before the first,
    /// and always without a key (D13's `last_head_age_s`).
    pub last_head_age_s: Option<u64>,
    pub tips: Option<(Tip, Tip)>,
    /// Batches whose head could not be signed or stored: each committed its
    /// events without one, and the next batch tried again.
    pub heads_failed: u64,
    /// Head lines lost to a failing or stalled stdout (D13).
    pub head_lines_lost: u64,
    /// Committed events the JSON-lines sink failed to write.
    pub json_lines_failed: u64,
    /// Committed events dropped from the JSON-lines stream, its queue full.
    pub json_lines_dropped: u64,
}

impl Status {
    /// `activity status --json`'s object (D13's fields and the counters
    /// beside them), less `enabled`, which the caller knows.
    pub fn to_value(&self) -> serde_json::Value {
        let tip = |t: Option<&Tip>| match t {
            Some(t) => serde_json::json!({"seq": t.seq, "entry_hash": t.entry_hash}),
            None => serde_json::json!({"seq": null, "entry_hash": null}),
        };
        serde_json::json!({
            "healthy": self.healthy,
            "unavailable_total": self.unavailable_total,
            "queue_depth": self.queue_depth,
            "last_commit_age_ms": self.last_commit_age_ms,
            "last_head_age_s": self.last_head_age_s,
            "heads_failed": self.heads_failed,
            "head_lines_lost": self.head_lines_lost,
            "json_lines_failed": self.json_lines_failed,
            "json_lines_dropped": self.json_lines_dropped,
            "chains": {
                "long": tip(self.tips.as_ref().map(|t| &t.0)),
                "short": tip(self.tips.as_ref().map(|t| &t.1)),
            },
        })
    }
}

/// What the writer signs heads with (D7) and where their lines go (D13).
pub struct Signing {
    pub identity: Arc<mae_mcp::identity::Identity>,
    /// stdout in the daemon, outside the log formatter.
    pub lines: Sink,
}

/// Whether a head is due at `now_us`: on the first batch, at shutdown, and
/// once `interval_secs` have passed since the last head (D7).
pub fn head_due(
    now_us: i64,
    last_head_us: Option<i64>,
    interval_secs: u64,
    stopping: bool,
) -> bool {
    let interval_us = i64::try_from(interval_secs.saturating_mul(1_000_000)).unwrap_or(i64::MAX);
    stopping || last_head_us.is_none_or(|last| now_us.saturating_sub(last) >= interval_us)
}

/// D13's log message when the record runs with no key to sign its heads.
pub const LOG_UNSIGNED: &str = "activity_record_unsigned";
/// The log message when a due head could not be signed or stored: the
/// events committed without it, and `heads_failed` counts each batch.
pub const LOG_HEAD_FAILED: &str = "activity_record_head_failed";

/// The writer's signing state: what it signs with, where the lines go, and
/// what it last signed and printed.
struct HeadState {
    identity: Arc<mae_mcp::identity::Identity>,
    lines: LineTx,
    interval_secs: u64,
    /// When a head was last due and checked; `None` before the first batch,
    /// and after a head that failed, so the next batch is due.
    last_check_us: Option<i64>,
    /// The tips the last printed lines named; `None` before the first head.
    printed: Option<(Tip, Tip)>,
}

/// Throughput figures for the benchmark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub batches: u64,
    pub events: u64,
    pub bytes: u64,
    pub max_batch: u64,
}

#[derive(Default)]
struct Shared {
    healthy: AtomicBool,
    unavailable_total: AtomicU64,
    queue_depth: AtomicUsize,
    pre_auth_in_flight: AtomicUsize,
    /// Recorded requests between [`ActivityRecord::begin`] and the end of
    /// their commit (D5): what a clean stop waits for.
    requests_in_flight: AtomicUsize,
    /// Set by a clean stop: no request begins after it.
    closing: AtomicBool,
    /// Woken when `requests_in_flight` reaches zero.
    idle: tokio::sync::Notify,
    /// Woken after each batch is answered ([`ActivityRecord::until_drained`]).
    drained: tokio::sync::Notify,
    /// `commit_timeout_ms`, here so a test can change it on a running record.
    commit_timeout_ms: AtomicU64,
    /// Batches the writer has taken off the queue, so a test can wait until
    /// it holds one.
    #[cfg(test)]
    batches_taken: tokio::sync::watch::Sender<u64>,
    last_commit_us: AtomicI64,
    batches: AtomicU64,
    events: AtomicU64,
    bytes: AtomicU64,
    max_batch: AtomicU64,
    tips: Mutex<Option<(Tip, Tip)>>,
    /// When this writer last signed a head, unix microseconds; 0 before.
    last_head_us: AtomicI64,
    /// A test's request that the next batch or tick find a head due.
    force_head: AtomicBool,
    /// A test's pause after a batch is answered, milliseconds: whatever the
    /// writer still does then is what a caller can read before it happens.
    #[cfg(test)]
    pause_after_answer_ms: AtomicU64,
    /// A test's stall once the writer holds the lock and before it appends,
    /// milliseconds: a writer the scheduler has not run again, forced.
    #[cfg(test)]
    pause_before_append_ms: AtomicU64,
    /// Head lines that could not be written or were dropped (D13). Each head
    /// is still in the record and its export.
    head_lines_lost: AtomicU64,
    /// Batches committed without the head that was due ([`Status::heads_failed`]).
    heads_failed: AtomicU64,
    /// Set while heads fail, so the failure is logged once per streak.
    head_failing: AtomicBool,
    /// Committed events the JSON-lines sink could not write.
    json_lines_failed: AtomicU64,
    /// Committed events not handed to the JSON-lines sink because its queue
    /// was full (a reader that stopped reading).
    json_lines_dropped: AtomicU64,
}

impl Shared {
    /// D13: the transition to unhealthy logs once, at ERROR.
    fn fail(&self, why: &str) {
        if self.healthy.swap(false, Ordering::SeqCst) {
            tracing::error!(reason = %why, "{LOG_UNAVAILABLE}");
        }
    }

    /// D13: the first successful commit after a failure logs once, at INFO.
    fn recover(&self) {
        if !self.healthy.swap(true, Ordering::SeqCst) {
            tracing::info!("{LOG_RECOVERED}");
        }
    }
}

/// The running record: the queue's sending end, health, and what the
/// entry points need to build their events.
pub struct ActivityRecord {
    tx: mpsc::Sender<Msg>,
    shared: Arc<Shared>,
    settings: ActivitySettings,
    session_key: SessionKey,
    coalescer: Coalescer,
    writer: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for ActivityRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivityRecord").finish_non_exhaustive()
    }
}

impl ActivityRecord {
    /// Start the writer on the record at `path`. A file that cannot be opened
    /// does not stop the daemon: the record starts unhealthy, every recorded
    /// request is refused, and the writer keeps trying to open it (D13).
    pub fn start(path: &Path, settings: ActivitySettings, session_key: SessionKey) -> Arc<Self> {
        let sink = json_sink(&settings);
        Self::start_with_sink(path, settings, session_key, sink, SINK_QUEUE_BATCHES)
    }

    /// [`start`](Self::start) with the JSON-lines sink given: a test captures
    /// it, the daemon passes stdout or stderr. `sink_queue`: how many
    /// committed batches may wait for the sink before more are dropped.
    pub fn start_with_sink(
        path: &Path,
        settings: ActivitySettings,
        session_key: SessionKey,
        sink: Option<Sink>,
        sink_queue: usize,
    ) -> Arc<Self> {
        Self::start_with(path, settings, session_key, sink, sink_queue, None)
    }

    /// [`start_with_sink`](Self::start_with_sink), signing heads with
    /// `signing` when given. Without it the record runs unsigned: every event
    /// is still recorded and chained, and no head is written.
    pub fn start_with(
        path: &Path,
        settings: ActivitySettings,
        session_key: SessionKey,
        sink: Option<Sink>,
        sink_queue: usize,
        signing: Option<Signing>,
    ) -> Arc<Self> {
        let shared = Arc::new(Shared::default());
        shared
            .commit_timeout_ms
            .store(settings.commit_timeout_ms, Ordering::SeqCst);
        let sink = sink.map(|s| spawn_sink(s, sink_queue, Arc::clone(&shared), write_lines));
        let heads = signing.map(|s| HeadState {
            identity: s.identity,
            lines: spawn_sink(s.lines, sink_queue, Arc::clone(&shared), write_head_lines),
            interval_secs: settings.head_interval_secs,
            last_check_us: None,
            printed: None,
        });
        let db = match ActivityDb::open(path) {
            Ok(db) => {
                shared.healthy.store(true, Ordering::SeqCst);
                *shared.tips.lock().unwrap_or_else(|e| e.into_inner()) = db.tips().ok();
                Some(db)
            }
            Err(e) => {
                tracing::error!(reason = %e, "{LOG_UNAVAILABLE}");
                None
            }
        };
        let (tx, rx) = mpsc::channel(settings.queue_capacity.max(1));
        let writer = {
            let shared = Arc::clone(&shared);
            let path = path.to_path_buf();
            std::thread::Builder::new()
                .name("activity-writer".into())
                .spawn(move || run_writer(rx, db, path, shared, (sink, heads)))
                .expect("spawning the activity writer thread")
        };
        Arc::new(ActivityRecord {
            tx,
            coalescer: Coalescer::new(&settings),
            shared,
            settings,
            session_key,
            writer: Mutex::new(Some(writer)),
        })
    }

    pub fn settings(&self) -> &ActivitySettings {
        &self.settings
    }

    pub fn session_key(&self) -> &SessionKey {
        &self.session_key
    }

    pub fn coalescer(&self) -> &Coalescer {
        &self.coalescer
    }

    /// D13: `true` while the record takes events.
    pub fn healthy(&self) -> bool {
        self.shared.healthy.load(Ordering::SeqCst)
    }

    /// Begin a recorded request: a ticket held until its event's commit is
    /// done, which a clean stop waits for. `None` once the stop has begun: the
    /// caller refuses the request `503` and counts it with
    /// [`Self::shed_refusal`], so a refusal made while the stop waits lands in
    /// an aggregate before `daemon_stop` (D6: never dropped).
    ///
    /// The count is raised before `closing` is read, and the stop sets
    /// `closing` before it reads the count (both `SeqCst`), so a request
    /// either is seen by the stop's wait or sees the stop.
    pub fn begin(&self) -> Option<InFlight> {
        self.shared
            .requests_in_flight
            .fetch_add(1, Ordering::SeqCst);
        let ticket = InFlight(Arc::clone(&self.shared));
        if self.shared.closing.load(Ordering::SeqCst) {
            return None;
        }
        Some(ticket)
    }

    /// Recorded requests begun and not yet done with their commit.
    pub fn requests_in_flight(&self) -> usize {
        self.shared.requests_in_flight.load(Ordering::SeqCst)
    }

    /// D6 during an outage or a stop: a refusal made while the record is
    /// unhealthy is not queued (each would wait out the commit timeout and
    /// land later as a duplicate), and a request arriving once a clean stop
    /// has begun is not taken on. Either is answered
    /// `503 activity_record_unavailable` and counted, as that answer, into its
    /// kind's aggregate: coalesced, never dropped. Counted in
    /// `unavailable_total` like any `503` of the record.
    pub fn shed_refusal(&self, ev: &Event, now_us: i64) {
        let mut ev = ev.clone();
        ev.result = OutcomeResult::Refused;
        ev.outcome_kind = Some(UNAVAILABLE_KIND.to_string());
        self.coalescer.aggregate(&ev, now_us);
        self.shared.unavailable_total.fetch_add(1, Ordering::SeqCst);
    }

    /// How many refusals made before authentication are waiting on the queue
    /// now (D6 caps them at half of it).
    pub fn pre_auth_in_flight(&self) -> usize {
        self.shared.pre_auth_in_flight.load(Ordering::SeqCst)
    }

    /// Submit `entry` and wait until it has committed, within
    /// `commit_timeout_ms` for the space and the commit together.
    pub async fn commit(&self, entry: Entry) -> Result<(), Unavailable> {
        self.commit_as(entry, false).await
    }

    /// [`commit`](Self::commit) for a refusal made before authentication,
    /// counted against D6's half of the queue while it waits.
    pub async fn commit_as(&self, entry: Entry, pre_auth: bool) -> Result<(), Unavailable> {
        let (ack, done) = oneshot::channel();
        let events = entry_events(&entry);
        let limit = self.commit_timeout();
        if pre_auth {
            self.shared
                .pre_auth_in_flight
                .fetch_add(1, Ordering::SeqCst);
        }
        let result = tokio::time::timeout(limit, async {
            let msg = Msg::Append {
                entry: Box::new(entry),
                events,
                ack: Some(ack),
            };
            self.send(msg, events).await?;
            match done.await {
                Ok(true) => Ok(()),
                _ => Err(Unavailable),
            }
        })
        .await;
        if pre_auth {
            self.shared
                .pre_auth_in_flight
                .fetch_sub(1, Ordering::SeqCst);
        }
        match result {
            Ok(Ok(())) => Ok(()),
            _ => {
                self.shared.unavailable_total.fetch_add(1, Ordering::SeqCst);
                self.shared
                    .fail("an event was not committed within commit_timeout_ms");
                Err(Unavailable)
            }
        }
    }

    /// A refusal is coalesced (D6): the first of its window commits before its
    /// answer; the rest are counted and answered at once. Past half the queue,
    /// a refusal made before authentication goes into its kind's aggregate.
    /// While the record is unhealthy, a refusal is not queued at all: it is
    /// counted into the aggregate and answered `503` ([`Self::shed_refusal`]).
    /// The one path for a refusal, on the HTTPS listener and in a session.
    pub async fn commit_refusal(&self, entry: Entry, ev: &Event) -> Result<(), Unavailable> {
        let now = super::now_us();
        if !self.healthy() {
            self.shed_refusal(ev, now);
            return Err(Unavailable);
        }
        let pre_auth = ev.principal.id.is_none();
        let half = self.settings().queue_capacity / 2;
        let aggregate = pre_auth && self.pre_auth_in_flight() >= half.max(1);
        let admit = self.coalescer().admit(ev, now, aggregate);
        // Kept for the sweep (and a clean stop's drain), not queued from a
        // task of its own that a stop would not wait for.
        self.coalescer().requeue(admit.flushed);
        if !admit.commit {
            return Ok(());
        }
        let committed = self.commit_as(entry, pre_auth).await;
        if committed.is_err() {
            // The window's first was never recorded: close it, or the
            // refusals after it would be answered with their real body
            // during the outage.
            self.coalescer().abandon(ev, now);
        }
        committed
    }

    /// Queue `entry` without waiting for its commit: a coalesced window's
    /// count, whose refusals were already answered (D6). Waits for space.
    pub async fn submit(&self, entry: Entry) -> Result<(), Unavailable> {
        let events = entry_events(&entry);
        let msg = Msg::Append {
            entry: Box::new(entry),
            events,
            ack: None,
        };
        self.send(msg, events).await
    }

    /// D6's sweep: queue every ended window's count, each within
    /// `commit_timeout_ms`. One that cannot be queued in time goes back to the
    /// coalescer with every one after it, for the next sweep: a held writer
    /// delays a count and never drops it, and the sweep never stalls on it.
    /// Returns how many went back.
    pub async fn flush_coalesced(&self, now_us: i64) -> usize {
        let limit = self.commit_timeout();
        let mut ready = self.coalescer.drain_expired(now_us).into_iter();
        while let Some(entry) = ready.next() {
            // A send cut off by the timeout sent nothing (`mpsc` is cancel
            // safe), so the copy that goes back is the only one.
            let queued = tokio::time::timeout(limit, self.submit(entry.clone())).await;
            if !matches!(queued, Ok(Ok(()))) {
                let back: Vec<Entry> = std::iter::once(entry).chain(ready).collect();
                let n = back.len();
                self.coalescer.requeue(back);
                return n;
            }
        }
        0
    }

    fn commit_timeout(&self) -> Duration {
        Duration::from_millis(self.shared.commit_timeout_ms.load(Ordering::SeqCst))
    }

    /// For tests: resolves once the record is healthy and every queued event
    /// has committed, so a held writer that was released has caught up. Its
    /// recovery takes a busy wait or a retry pause, which the next call must
    /// not race.
    #[doc(hidden)]
    pub async fn until_drained(&self) {
        loop {
            let notified = self.shared.drained.notified();
            tokio::pin!(notified);
            // Registered before the state is read, as in `until_idle`.
            notified.as_mut().enable();
            if self.healthy() && self.shared.queue_depth.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }

    /// For tests: replace the commit timeout, so one that expires at once on
    /// a held writer does not also bound the commits after it is released.
    #[doc(hidden)]
    pub fn set_commit_timeout_for_test(&self, ms: u64) {
        self.shared.commit_timeout_ms.store(ms, Ordering::SeqCst);
    }

    /// Resolves once the writer has taken `n` batches off the queue.
    #[cfg(test)]
    pub async fn wait_batches_taken(&self, n: u64) {
        let mut rx = self.shared.batches_taken.subscribe();
        rx.wait_for(|t| *t >= n).await.expect("the writer runs");
    }

    /// The queue's free slots.
    #[cfg(test)]
    pub fn queue_free(&self) -> usize {
        self.tx.capacity()
    }

    /// Queue `msg`, counted in the depth before the writer can take it out.
    async fn send(&self, msg: Msg, events: usize) -> Result<(), Unavailable> {
        self.shared.queue_depth.fetch_add(events, Ordering::SeqCst);
        // A cancelled wait (the caller's timeout) must not leave the count up.
        let guard = DepthGuard(&self.shared, events);
        let sent = self.tx.send(msg).await.map_err(|_| Unavailable);
        if sent.is_ok() {
            std::mem::forget(guard);
        }
        sent
    }

    /// The counters D13 names.
    pub fn status(&self) -> Status {
        let last = self.shared.last_commit_us.load(Ordering::SeqCst);
        Status {
            healthy: self.healthy(),
            unavailable_total: self.shared.unavailable_total.load(Ordering::SeqCst),
            queue_depth: self.shared.queue_depth.load(Ordering::SeqCst),
            last_commit_age_ms: (last > 0).then(|| ((super::now_us() - last).max(0) / 1000) as u64),
            last_head_age_s: {
                let at = self.shared.last_head_us.load(Ordering::SeqCst);
                (at > 0).then(|| ((super::now_us() - at).max(0) / 1_000_000) as u64)
            },
            tips: self
                .shared
                .tips
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            heads_failed: self.shared.heads_failed.load(Ordering::SeqCst),
            head_lines_lost: self.head_lines_lost(),
            json_lines_failed: self.json_lines_failed(),
            json_lines_dropped: self.json_lines_dropped(),
        }
    }

    /// Wake the writer to sign a head if one is due (D7's maintenance tick).
    /// Never waits: a full queue means batches are flowing, and each is
    /// checked for a due head anyway.
    pub fn tick(&self) {
        let _ = self.tx.try_send(Msg::Tick);
    }

    /// Make the next batch or tick find a head due, whatever the interval.
    #[cfg(test)]
    pub fn set_head_due_for_test(&self) {
        self.shared.force_head.store(true, Ordering::SeqCst);
    }

    /// Pause the writer this long after each batch is answered.
    #[cfg(test)]
    pub fn pause_after_answer_for_test(&self, ms: u64) {
        self.shared
            .pause_after_answer_ms
            .store(ms, Ordering::SeqCst);
    }

    /// Stall the writer this long each time it takes the write lock.
    #[cfg(test)]
    pub fn pause_before_append_for_test(&self, ms: u64) {
        self.shared
            .pause_before_append_ms
            .store(ms, Ordering::SeqCst);
    }

    /// Whether [`Self::set_head_due_for_test`]'s flag is still untaken.
    #[cfg(test)]
    pub fn head_due_pending(&self) -> bool {
        self.shared.force_head.load(Ordering::SeqCst)
    }

    /// Head lines lost to a failing or stalled stdout (D13).
    pub fn head_lines_lost(&self) -> u64 {
        self.shared.head_lines_lost.load(Ordering::SeqCst)
    }

    /// Committed events the JSON-lines sink failed to write. Each is still
    /// in the record and in its export.
    pub fn json_lines_failed(&self) -> u64 {
        self.shared.json_lines_failed.load(Ordering::SeqCst)
    }

    /// Committed events dropped from the JSON-lines stream because its
    /// queue was full. Each is still in the record and its export.
    pub fn json_lines_dropped(&self) -> u64 {
        self.shared.json_lines_dropped.load(Ordering::SeqCst)
    }

    pub fn stats(&self) -> Stats {
        let g = |a: &AtomicU64| a.load(Ordering::SeqCst);
        Stats {
            batches: g(&self.shared.batches),
            events: g(&self.shared.events),
            bytes: g(&self.shared.bytes),
            max_batch: g(&self.shared.max_batch),
        }
    }

    /// Stop taking requests, wait for those in flight to commit their events
    /// (within [`STOP_DRAIN_TIMEOUT`], logged if it passes), flush every
    /// coalesced window, commit `daemon_stop` (D10), and stop the writer.
    /// Called once, at clean shutdown.
    pub async fn shutdown(&self, stop: Event) {
        self.shared.closing.store(true, Ordering::SeqCst);
        if tokio::time::timeout(STOP_DRAIN_TIMEOUT, self.until_idle())
            .await
            .is_err()
        {
            tracing::error!(
                in_flight = self.requests_in_flight(),
                "{LOG_STOP_DRAIN_TIMEOUT}"
            );
        }
        for entry in self.coalescer.drain_all(super::now_us()) {
            let _ = self.submit(entry).await;
        }
        // Queued, not awaited with the request timeout: an abandoned wait
        // would store the daemon's own stop as a refusal. The writer takes
        // messages in order, so its acknowledgement of `Stop` covers it.
        let queued = self.submit(Entry::of(stop)).await.is_ok();
        let (tx, rx) = oneshot::channel();
        let stopped = self.tx.send(Msg::Stop(tx)).await.is_ok()
            && matches!(
                tokio::time::timeout(Duration::from_secs(5), rx).await,
                Ok(Ok(()))
            );
        if !(queued && stopped && self.healthy()) {
            tracing::error!("daemon_stop may not have been recorded");
        }
        let handle = self.writer.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let _ = tokio::task::spawn_blocking(move || h.join()).await;
        }
    }
}

impl ActivityRecord {
    /// Resolves once no recorded request is in flight.
    async fn until_idle(&self) {
        loop {
            let notified = self.shared.idle.notified();
            tokio::pin!(notified);
            // Registered before the count is read, so a request finishing in
            // between still wakes this wait.
            notified.as_mut().enable();
            if self.requests_in_flight() == 0 {
                return;
            }
            notified.await;
        }
    }
}

/// A recorded request in flight ([`ActivityRecord::begin`]): dropped when its
/// commit is done, however the request ends.
pub struct InFlight(Arc<Shared>);

impl Drop for InFlight {
    fn drop(&mut self) {
        if self.0.requests_in_flight.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.notify_waiters();
        }
    }
}

impl std::fmt::Debug for InFlight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InFlight").finish_non_exhaustive()
    }
}

/// Takes a queued count back out unless the message was sent.
struct DepthGuard<'a>(&'a Shared, usize);

impl Drop for DepthGuard<'_> {
    fn drop(&mut self) {
        self.0.queue_depth.fetch_sub(self.1, Ordering::SeqCst);
    }
}

fn entry_events(entry: &Entry) -> usize {
    entry.events.len()
        + usize::from(entry.sign_in.is_some())
        + usize::from(entry.exchange.is_some())
        + usize::from(entry.session_start.is_some())
}

/// One pending submission inside the writer.
struct Pending {
    entry: Entry,
    events: usize,
    ack: Option<oneshot::Sender<bool>>,
}

/// Where the JSON-lines sink writes (`ActivitySettings::json_lines`).
pub type Sink = Box<dyn std::io::Write + Send>;

/// Committed batches that may wait for the JSON-lines sink.
pub const SINK_QUEUE_BATCHES: usize = 1024;

/// The writer's end of the sink's queue.
type SinkTx = std::sync::mpsc::SyncSender<Vec<(Vec<u8>, Vec<u8>)>>;
/// The writer's end of the head lines' queue (D13).
type LineTx = std::sync::mpsc::SyncSender<Vec<String>>;

/// The JSON-lines sink `settings` name, if any.
pub fn json_sink(settings: &ActivitySettings) -> Option<Sink> {
    match settings.json_lines {
        super::JsonLines::Off => None,
        super::JsonLines::Stdout => Some(Box::new(std::io::stdout())),
        super::JsonLines::Stderr => Some(Box::new(std::io::stderr())),
    }
}

/// The sink runs on its own thread, behind a bounded queue: a reader that
/// stops reading (a full pipe) blocks that thread, never the writer, so it
/// cannot delay a commit or an answer. The record is the authority; the
/// stream is a copy, and what it misses is counted and still in the export.
fn spawn_sink<T: Send + 'static>(
    mut sink: Sink,
    queue: usize,
    shared: Arc<Shared>,
    write: fn(&mut Sink, &[T], &Shared),
) -> std::sync::mpsc::SyncSender<Vec<T>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<T>>(queue);
    std::thread::Builder::new()
        .name("activity-sink".into())
        .spawn(move || {
            while let Ok(batch) = rx.recv() {
                write(&mut sink, &batch, &shared);
            }
        })
        .expect("spawning the activity sink thread");
    tx
}

/// Write head lines, each one line, in one write. A failure is counted and
/// logged once; the heads are in the record either way.
fn write_head_lines(sink: &mut Sink, lines: &[String], shared: &Shared) {
    let mut buf = String::new();
    for l in lines {
        buf.push_str(l);
        buf.push('\n');
    }
    if let Err(e) = sink.write_all(buf.as_bytes()).and_then(|()| sink.flush()) {
        lost_head_lines(shared, lines.len(), &e.to_string());
    }
}

fn lost_head_lines(shared: &Shared, n: usize, why: &str) {
    if shared.head_lines_lost.fetch_add(n as u64, Ordering::SeqCst) == 0 {
        tracing::error!(reason = %why, "activity record: a head line was not written; \
             the head stays in the record and its export");
    }
}

/// Hand a committed batch to the sink without waiting: a full queue drops
/// it, counted.
fn hand_to_sink(tx: &SinkTx, sealed: Vec<(Vec<u8>, Vec<u8>)>, shared: &Shared) {
    if sealed.is_empty() {
        return;
    }
    let n = sealed.len() as u64;
    let counter = match tx.try_send(sealed) {
        Ok(()) => return,
        Err(std::sync::mpsc::TrySendError::Full(_)) => &shared.json_lines_dropped,
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => &shared.json_lines_failed,
    };
    if counter.fetch_add(n, Ordering::SeqCst) == 0 {
        tracing::error!(
            "activity record: the JSON-lines stream is not keeping up; \
             events stay in the record and its export"
        );
    }
}

fn run_writer(
    mut rx: mpsc::Receiver<Msg>,
    mut db: Option<ActivityDb>,
    path: PathBuf,
    shared: Arc<Shared>,
    (sink, mut heads): (Option<SinkTx>, Option<HeadState>),
) {
    let mut stop: Option<oneshot::Sender<()>> = None;
    while stop.is_none() {
        let Some(first) = rx.blocking_recv() else {
            break;
        };
        let mut batch = Vec::new();
        let mut events = 0;
        let mut next = Some(first);
        while let Some(msg) = next.take() {
            match msg {
                Msg::Append {
                    entry,
                    events: n,
                    ack,
                } => {
                    events += n;
                    batch.push(Pending {
                        entry: *entry,
                        events: n,
                        ack,
                    });
                }
                Msg::Stop(s) => stop = Some(s),
                Msg::Tick => {}
            }
            if stop.is_none() && events < MAX_BATCH_EVENTS {
                next = rx.try_recv().ok();
            }
        }
        #[cfg(test)]
        if !batch.is_empty() {
            shared.batches_taken.send_modify(|n| *n += 1);
        }
        commit_batch(
            &mut db,
            &path,
            &shared,
            batch,
            stop.is_some(),
            (sink.as_ref(), &mut heads),
        );
    }
    if let Some(s) = stop {
        let _ = s.send(());
    }
}

/// Commit `batch`, retrying until it commits, with a growing pause. At stop,
/// a batch that still fails after a few tries is given up and its waiters
/// are told so. When a head is due (D7), it is signed in the same
/// transaction, and a head that fails never fails the batch: the events
/// commit without it and the next batch tries again. A tick with nothing to
/// commit and no head due touches nothing, and a tick that fails is not
/// retried (the next one tries again).
fn commit_batch(
    db: &mut Option<ActivityDb>,
    path: &Path,
    shared: &Shared,
    mut batch: Vec<Pending>,
    stopping: bool,
    (sink, heads): (Option<&SinkTx>, &mut Option<HeadState>),
) {
    let now = super::now_us();
    let forced = shared.force_head.swap(false, Ordering::SeqCst);
    let signer = heads
        .as_ref()
        .filter(|h| forced || head_due(now, h.last_check_us, h.interval_secs, stopping))
        .map(|h| Arc::clone(&h.identity));
    let tick_only = batch.is_empty() && !stopping;
    if batch.is_empty() && signer.is_none() {
        return;
    }
    let mut pause = Duration::from_millis(50);
    let mut tries = 0;
    loop {
        tries += 1;
        let sign = signer.as_deref().map(|s| (s, super::now_us()));
        let result = match db {
            // Abandonment is checked once the lock is held: a waiter that gave
            // up while the writer waited for it is stored as refused.
            Some(db) => db
                .append_signed(|| entries_to_append(&mut batch, shared), sign)
                .map_err(|e| e.to_string()),
            None => match ActivityDb::open(path) {
                Ok(opened) => {
                    *db = Some(opened);
                    continue;
                }
                Err(e) => Err(e.to_string()),
            },
        };
        match result {
            Ok((done, head)) => {
                if !tick_only {
                    committed(db.as_ref(), shared, &done);
                }
                if let Some(tx) = sink {
                    hand_to_sink(tx, done.sealed, shared);
                }
                // The head's outcome is settled before the request is
                // answered, so a caller that reads the status once its commit
                // returns sees this batch's head, signed or failed. Handing a
                // head line to its sink never blocks (a bounded `try_send`).
                if let Some(h) = heads.as_mut().filter(|_| signer.is_some()) {
                    match head {
                        Ok(head) => {
                            h.last_check_us = Some(now);
                            head_signed(shared);
                            if let Some(signed) = head {
                                printed_head(h, &signed, stopping, shared);
                            }
                        }
                        // Due again at once: the next batch or tick tries.
                        Err(e) => {
                            h.last_check_us = None;
                            head_failed(shared, &e.to_string());
                        }
                    }
                }
                answer(shared, batch, true);
                #[cfg(test)]
                stall(&shared.pause_after_answer_ms);
                return;
            }
            Err(e) if tick_only => {
                tracing::warn!(error = %e, "activity record: a head was not signed on this tick");
                return;
            }
            Err(e) => {
                shared.fail(&e);
                if stopping && tries >= 3 {
                    answer(shared, batch, false);
                    return;
                }
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(1));
            }
        }
    }
}

/// The batch's entries, read once the writer holds the write lock.
fn entries_to_append(
    batch: &mut [Pending],
    #[cfg_attr(not(test), allow(unused_variables))] shared: &Shared,
) -> Vec<Entry> {
    #[cfg(test)]
    stall(&shared.pause_before_append_ms);
    mark_abandoned(batch);
    batch.iter().map(|p| p.entry.clone()).collect()
}

#[cfg(test)]
fn stall(ms: &AtomicU64) {
    let ms = ms.load(Ordering::SeqCst);
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// A head that was due could not be signed or stored; its batch committed
/// without it. Counted, and logged once per streak of failures.
fn head_failed(shared: &Shared, why: &str) {
    shared.heads_failed.fetch_add(1, Ordering::SeqCst);
    if !shared.head_failing.swap(true, Ordering::SeqCst) {
        tracing::error!(
            reason = %why,
            "{LOG_HEAD_FAILED}: events are committed without a head until one can be signed"
        );
    }
}

/// A due head was checked and stored (or nothing needed one): a failing
/// streak ends, logged once.
fn head_signed(shared: &Shared) {
    if shared.head_failing.swap(false, Ordering::SeqCst) {
        tracing::info!("activity record: heads are signed again");
    }
}

/// A batch committed: its counters, the tips, and health (D13).
fn committed(db: Option<&ActivityDb>, shared: &Shared, done: &super::store::Appended) {
    shared
        .last_commit_us
        .store(super::now_us(), Ordering::SeqCst);
    shared.batches.fetch_add(1, Ordering::SeqCst);
    shared.events.fetch_add(done.events, Ordering::SeqCst);
    shared.bytes.fetch_add(done.bytes, Ordering::SeqCst);
    shared.max_batch.fetch_max(done.events, Ordering::SeqCst);
    if let Some(db) = db {
        *shared.tips.lock().unwrap_or_else(|e| e.into_inner()) = db.tips().ok();
    }
    shared.recover();
}

/// D13: a signed head's lines, for both chains on the first head and at
/// shutdown, otherwise only for a chain that advanced since the last line.
fn printed_head(h: &mut HeadState, signed: &SignedHead, stopping: bool, shared: &Shared) {
    shared.last_head_us.store(super::now_us(), Ordering::SeqCst);
    let all = stopping || h.printed.is_none();
    let chains: Vec<Chain> = Chain::ALL
        .into_iter()
        .filter(|c| {
            all || h.printed.as_ref().is_some_and(|(long, short)| {
                let was = match c {
                    Chain::Long => long,
                    Chain::Short => short,
                };
                was != signed.head.tip(*c)
            })
        })
        .collect();
    h.printed = Some((signed.head.long.clone(), signed.head.short.clone()));
    let lines = signed.lines(&chains, &h.identity);
    if lines.is_empty() {
        return;
    }
    let n = lines.len();
    match h.lines.try_send(lines) {
        Ok(()) => {}
        Err(_) => lost_head_lines(shared, n, "the head lines' queue is full or closed"),
    }
}

/// One committed event as a JSON line: the export's `event` line (the link
/// and body bytes, base64, which the chain hashes) with the body added as JSON
/// under `event`, for a log store to read without decoding.
pub fn sink_line(link: &[u8], body: &[u8]) -> String {
    let mut v = super::export::event_line(link, body);
    v["event"] = serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    v.to_string()
}

/// Write a committed batch to the sink, one line per event, in one write, on
/// the sink's own thread. A failure is counted and logged once; the record
/// holds the events either way.
fn write_lines(sink: &mut Sink, sealed: &[(Vec<u8>, Vec<u8>)], shared: &Shared) {
    if sealed.is_empty() {
        return;
    }
    let mut buf = String::new();
    for (link, body) in sealed {
        buf.push_str(&sink_line(link, body));
        buf.push('\n');
    }
    if let Err(e) = sink.write_all(buf.as_bytes()).and_then(|()| sink.flush()) {
        let before = shared
            .json_lines_failed
            .fetch_add(sealed.len() as u64, Ordering::SeqCst);
        if before == 0 {
            tracing::error!(error = %e, "activity record: the JSON-lines sink failed; \
                 events stay in the record and its export");
        }
    }
}

/// Take `batch` out of the queue's depth and tell each waiter how it went.
fn answer(shared: &Shared, batch: Vec<Pending>, committed: bool) {
    let n: usize = batch.iter().map(|p| p.events).sum();
    shared.queue_depth.fetch_sub(n, Ordering::SeqCst);
    for ack in batch.into_iter().filter_map(|p| p.ack) {
        let _ = ack.send(committed);
    }
    shared.drained.notify_waiters();
}

/// A waiter that gave up has already answered its caller with the record's
/// refusal: its event is committed as that refusal, never as the success it
/// was built as, so the record states what the caller received. Checked once
/// the write lock is held; a waiter that gives up during the insert and the
/// fsync themselves is the one window left, and its event says `ok`.
fn mark_abandoned(batch: &mut [Pending]) {
    for p in batch.iter_mut() {
        let gave_up = p.ack.as_ref().is_some_and(|a| a.is_closed());
        if gave_up {
            for ev in &mut p.entry.events {
                ev.result = OutcomeResult::Refused;
                ev.outcome_kind = Some(UNAVAILABLE_KIND.to_string());
            }
        }
    }
}

/// `daemon_start` (D10): the version, the configuration digest, the
/// retention, and the tips as they stood.
pub fn daemon_start_event(
    settings: &ActivitySettings,
    version: &str,
    tips: Option<&(Tip, Tip)>,
) -> Event {
    let mut ev = Event::daemon(EventKind::DaemonStart, super::now_us());
    let tip =
        |t: Option<&Tip>| t.map(|t| serde_json::json!({"seq": t.seq, "entry_hash": t.entry_hash}));
    ev.detail = serde_json::json!({
        "version": version,
        "config_digest": settings.digest(),
        "retention": settings.retention(),
        "tips": {
            "long": tip(tips.map(|t| &t.0)),
            "short": tip(tips.map(|t| &t.1)),
        },
    });
    ev
}
