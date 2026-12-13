//! `directory-grants.db`: the reader grants, the pass record and the grant
//! log.
//!
//! - `directory_readers`: one row per `(kb, iss, sub, group)` the latest
//!   applied pass granted. Compared with SQLite's default BINARY collation,
//!   so `iss` and `sub` match byte for byte.
//! - `directory_passes`: every pass, good or not, with the file's sha256 and
//!   mtime and the age bound it ran under. The latest decides [`Health`].
//! - `directory_grant_log`: every grant and revocation, with its pass's run id
//!   and the file's sha256. Each entry hashes its fields and the previous
//!   entry's hash, and triggers refuse UPDATE and DELETE on it and on the
//!   pass record, as the binding log does (ADR-117 D7): an edit is visible,
//!   not impossible. Whoever can write the file can rewrite the chain
//!   consistently; until its head is signed into the daemon's own chain (not
//!   built, the same limit as the binding log) it is tamper-evident against a
//!   partial edit only. [`GrantStore::check`] replays the log against the
//!   table, so a row changed with no entry shows too.
//!
//! @ai-caution: [security] Only the sync ([`super::sync`]) writes here, through
//! [`GrantStore::apply`] and [`GrantStore::record_failure`]. A row written any
//! other way is a grant of read access.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, RwLock};

use sha2::{Digest, Sha256};

use super::source;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS directory_readers (
         kb_id TEXT NOT NULL,
         issuer TEXT NOT NULL,
         subject TEXT NOT NULL,
         group_id TEXT NOT NULL,
         run_id TEXT NOT NULL,
         granted_at INTEGER NOT NULL,
         PRIMARY KEY (kb_id, issuer, subject, group_id)
     );
     CREATE INDEX IF NOT EXISTS directory_readers_subject
         ON directory_readers (issuer, subject);
     CREATE TABLE IF NOT EXISTS directory_passes (
         seq INTEGER PRIMARY KEY,
         run_id TEXT NOT NULL UNIQUE,
         at INTEGER NOT NULL,
         ok INTEGER NOT NULL CHECK (ok IN (0, 1)),
         source_sha256 TEXT,
         source_mtime INTEGER,
         max_source_age_secs INTEGER NOT NULL,
         granted INTEGER NOT NULL,
         revoked INTEGER NOT NULL,
         absent_groups TEXT NOT NULL,
         error_kind TEXT,
         error TEXT
     );
     CREATE TABLE IF NOT EXISTS directory_grant_log (
         seq INTEGER PRIMARY KEY,
         at INTEGER NOT NULL,
         run_id TEXT NOT NULL,
         source_sha256 TEXT NOT NULL,
         action TEXT NOT NULL CHECK (action IN ('grant', 'revoke')),
         kb_id TEXT NOT NULL,
         issuer TEXT NOT NULL,
         subject TEXT NOT NULL,
         group_id TEXT NOT NULL,
         prev_hash TEXT NOT NULL,
         entry_hash TEXT NOT NULL
     );
     CREATE TRIGGER IF NOT EXISTS directory_grant_log_no_update
         BEFORE UPDATE ON directory_grant_log
         BEGIN SELECT RAISE(ABORT, 'the grant log is append-only'); END;
     CREATE TRIGGER IF NOT EXISTS directory_grant_log_no_delete
         BEFORE DELETE ON directory_grant_log
         BEGIN SELECT RAISE(ABORT, 'the grant log is append-only'); END;
     CREATE TRIGGER IF NOT EXISTS directory_passes_no_update
         BEFORE UPDATE ON directory_passes
         BEGIN SELECT RAISE(ABORT, 'the pass record is append-only'); END;
     CREATE TRIGGER IF NOT EXISTS directory_passes_no_delete
         BEFORE DELETE ON directory_passes
         BEGIN SELECT RAISE(ABORT, 'the pass record is append-only'); END;";

/// Version tag of a log entry's hashed bytes.
const LOG_V1: &str = "maedirgrant/v1";
/// The previous hash of the first entry.
pub const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<sqlite::Error> for StoreError {
    fn from(e: sqlite::Error) -> Self {
        StoreError(e.to_string())
    }
}

/// One grant: a subject reading a KB because of a group.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Grant {
    pub kb_id: String,
    pub issuer: String,
    pub subject: String,
    pub group_id: String,
}

/// One entry of the grant log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: i64,
    pub at: i64,
    pub run_id: String,
    pub source_sha256: String,
    pub action: String,
    pub grant: Grant,
    pub prev_hash: String,
    pub entry_hash: String,
}

impl LogEntry {
    /// The hash this entry's fields and its predecessor's hash give.
    pub fn computed_hash(&self) -> String {
        let mut h = Sha256::new();
        let g = &self.grant;
        for field in [
            LOG_V1,
            &self.seq.to_string(),
            &self.at.to_string(),
            &self.run_id,
            &self.source_sha256,
            &self.action,
            &g.kb_id,
            &g.issuer,
            &g.subject,
            &g.group_id,
            &self.prev_hash,
        ] {
            h.update((field.len() as u64).to_le_bytes());
            h.update(field.as_bytes());
        }
        hex::encode(h.finalize())
    }
}

/// The source as the latest pass found it, and whether grants count now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// Whether the record shows the grants counting at `now`: its latest
    /// pass was good and that file is still fresh. `directory status` reads
    /// this; the access check reads [`GrantStore::serving`], which is never
    /// looser (empty until this process's first good pass, and cleared before
    /// a failure is recorded).
    pub healthy: bool,
    /// The latest pass: its run id, time, whether it read the file, and why
    /// not.
    pub last_run_id: Option<String>,
    pub last_pass_at: Option<i64>,
    pub last_ok: bool,
    pub last_error: Option<String>,
    /// Seconds since the latest good pass, if there was one.
    pub since_last_ok_secs: Option<i64>,
    /// The age of the file the latest good pass read, now.
    pub source_age_secs: Option<i64>,
    pub source_sha256: Option<String>,
}

/// What a good pass changes, to be applied in one transaction.
pub struct Applied<'a> {
    pub run_id: &'a str,
    pub at: i64,
    pub source: &'a source::Source,
    pub max_source_age_secs: u64,
    pub grant: &'a [Grant],
    pub revoke: &'a [Grant],
    pub absent_groups: &'a [String],
}

pub struct GrantStore {
    conn: Mutex<sqlite::Connection>,
    /// What the access check reads: the grants as THIS process's latest
    /// pass left them, or `None` before its first good pass and from the
    /// moment a pass fails. Never the file and never the table: a request
    /// waits on no transaction, and after a restart the previous
    /// process's grants count only once a pass of this one confirms them.
    /// A row written into the table by hand is not refused: the next pass
    /// loads it (and keeps it while its group is absent from the file).
    /// Writing here needs the daemon's own account, which is outside the
    /// model; `directory status` reports such a row as a log mismatch.
    live: RwLock<Option<Live>>,
}

/// One good pass's grants, and the file they came from.
struct Live {
    grants: BTreeSet<(String, String, String)>,
    source_mtime: i64,
    max_source_age_secs: u64,
}

impl GrantStore {
    /// Open (creating if absent) the grants file at `path`.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError(e.to_string()))?;
        }
        Self::from_conn(sqlite::Connection::open(path)?)
    }

    /// An in-memory store, for tests.
    pub fn open_memory() -> Result<Self, StoreError> {
        Self::from_conn(sqlite::Connection::open(":memory:")?)
    }

    fn from_conn(conn: sqlite::Connection) -> Result<Self, StoreError> {
        conn.execute("PRAGMA busy_timeout = 5000")?;
        conn.execute(SCHEMA)?;
        Ok(GrantStore {
            conn: Mutex::new(conn),
            live: RwLock::new(None),
        })
    }

    fn live(&self) -> std::sync::RwLockReadGuard<'_, Option<Live>> {
        self.live.read().unwrap_or_else(|p| p.into_inner())
    }

    /// Panic holding the connection inside an open transaction, as a pass
    /// that panics mid-apply would.
    #[cfg(test)]
    pub(super) fn poison_inside_a_transaction(&self) {
        let conn = self.conn();
        conn.execute("BEGIN IMMEDIATE").unwrap();
        panic!("a pass panicked mid-transaction");
    }

    /// Stop every directory grant counting, until a good pass.
    pub(super) fn forget(&self) {
        *self.live.write().unwrap_or_else(|p| p.into_inner()) = None;
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, sqlite::Connection> {
        self.conn.lock().unwrap_or_else(|p| {
            // A pass panicked holding the connection, perhaps inside a
            // transaction: end it, or every later BEGIN fails and the
            // grants never count again until a restart.
            let conn = p.into_inner();
            let _ = conn.execute("ROLLBACK");
            self.conn.clear_poison();
            conn
        })
    }

    /// Whether `(issuer, subject)` reads `kb_id` at `now`: a grant row, and a
    /// healthy source. Any storage failure reads as no.
    pub fn reads(&self, kb_id: &str, issuer: &str, subject: &str, now: i64) -> bool {
        let key = (kb_id.to_string(), issuer.to_string(), subject.to_string());
        match &*self.live() {
            Some(l) => counts(l, now) && l.grants.contains(&key),
            None => false,
        }
    }

    /// Every KB `(issuer, subject)` reads at `now`, sorted; none while the
    /// grants do not count.
    pub fn kbs_for(&self, issuer: &str, subject: &str, now: i64) -> Vec<String> {
        let Some(l) = &*self.live() else {
            return Vec::new();
        };
        if !counts(l, now) {
            return Vec::new();
        }
        let kbs: BTreeSet<&String> = l
            .grants
            .iter()
            .filter(|(_, i, s)| i == issuer && s == subject)
            .map(|(kb, _, _)| kb)
            .collect();
        kbs.into_iter().cloned().collect()
    }

    /// Whether this process's grants count at `now`: [`Health`] is the
    /// record's view, for `directory status`; this is the access check's.
    pub fn serving(&self, now: i64) -> bool {
        self.live().as_ref().is_some_and(|l| counts(l, now))
    }

    /// The source's health at `now`.
    pub fn health(&self, now: i64) -> Result<Health, StoreError> {
        health_of(&self.conn(), now)
    }

    /// Every grant row, sorted.
    pub fn grants(&self) -> Result<Vec<Grant>, StoreError> {
        select_grants(&self.conn(), None)
    }

    /// Apply a good pass: its grants and revocations, each with a log entry,
    /// and its record, in one transaction.
    pub fn apply(&self, a: &Applied<'_>) -> Result<(), StoreError> {
        let conn = self.conn();
        conn.execute("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<(), StoreError> {
            for g in a.grant {
                let mut st = conn.prepare(
                    "INSERT INTO directory_readers \
                     (kb_id, issuer, subject, group_id, run_id, granted_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                st.bind((1, g.kb_id.as_str()))?;
                st.bind((2, g.issuer.as_str()))?;
                st.bind((3, g.subject.as_str()))?;
                st.bind((4, g.group_id.as_str()))?;
                st.bind((5, a.run_id))?;
                st.bind((6, a.at))?;
                st.next()?;
                append(&conn, a, "grant", g)?;
            }
            for g in a.revoke {
                let mut st = conn.prepare(
                    "DELETE FROM directory_readers \
                     WHERE kb_id = ?1 AND issuer = ?2 AND subject = ?3 AND group_id = ?4",
                )?;
                st.bind((1, g.kb_id.as_str()))?;
                st.bind((2, g.issuer.as_str()))?;
                st.bind((3, g.subject.as_str()))?;
                st.bind((4, g.group_id.as_str()))?;
                st.next()?;
                append(&conn, a, "revoke", g)?;
            }
            let pass = Pass {
                run_id: a.run_id,
                at: a.at,
                ok: true,
                source: Some((&a.source.sha256, a.source.mtime)),
                max_source_age_secs: a.max_source_age_secs,
                counts: (a.grant.len(), a.revoke.len()),
                absent_groups: a.absent_groups,
                error: None,
            };
            insert_pass(&conn, &pass)
        })();
        let applied = finish(&conn, result).and_then(|()| live_from_table(&conn, a));
        drop(conn);
        match applied {
            Ok(live) => {
                *self.live.write().unwrap_or_else(|p| p.into_inner()) = Some(live);
                Ok(())
            }
            Err(e) => {
                self.forget();
                Err(e)
            }
        }
    }

    /// Record a pass that could not read or trust the file: from now on no
    /// directory grant counts, until a good pass.
    pub fn record_failure(
        &self,
        run_id: &str,
        at: i64,
        max_source_age_secs: u64,
        error: &source::SourceError,
    ) -> Result<(), StoreError> {
        // First, and whatever the write below does: a failure that cannot be
        // recorded still ends the grants.
        self.forget();
        let conn = self.conn();
        conn.execute("BEGIN IMMEDIATE")?;
        let pass = Pass {
            run_id,
            at,
            ok: false,
            source: None,
            max_source_age_secs,
            counts: (0, 0),
            absent_groups: &[],
            error: Some((error.kind(), error.to_string())),
        };
        let result = insert_pass(&conn, &pass);
        finish(&conn, result)
    }

    /// The whole grant log, in order.
    pub fn log(&self) -> Result<Vec<LogEntry>, StoreError> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT seq, at, run_id, source_sha256, action, kb_id, issuer, subject, group_id, \
             prev_hash, entry_hash FROM directory_grant_log ORDER BY seq",
        )?;
        let mut out = Vec::new();
        while st.next()? == sqlite::State::Row {
            out.push(LogEntry {
                seq: st.read("seq")?,
                at: st.read("at")?,
                run_id: st.read("run_id")?,
                source_sha256: st.read("source_sha256")?,
                action: st.read("action")?,
                grant: Grant {
                    kb_id: st.read("kb_id")?,
                    issuer: st.read("issuer")?,
                    subject: st.read("subject")?,
                    group_id: st.read("group_id")?,
                },
                prev_hash: st.read("prev_hash")?,
                entry_hash: st.read("entry_hash")?,
            });
        }
        Ok(out)
    }

    /// Verify the log's chain and replay it against the table: `Err` names
    /// the first entry whose hash or link is wrong, or a row the log does not
    /// account for.
    pub fn check(&self) -> Result<usize, String> {
        let log = self.log().map_err(|e| e.to_string())?;
        let mut prev = ZERO_HASH.to_string();
        let mut replayed = BTreeSet::new();
        for e in &log {
            if e.prev_hash != prev {
                return Err(format!(
                    "entry {}: its link is not the previous hash",
                    e.seq
                ));
            }
            if e.computed_hash() != e.entry_hash {
                return Err(format!(
                    "entry {}: its hash does not match its fields",
                    e.seq
                ));
            }
            prev = e.entry_hash.clone();
            match e.action.as_str() {
                "grant" => replayed.insert(e.grant.clone()),
                _ => replayed.remove(&e.grant),
            };
        }
        let table: BTreeSet<Grant> = self
            .grants()
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        if table != replayed {
            return Err("the grant table differs from what the log records".into());
        }
        Ok(log.len())
    }
}

struct Pass<'a> {
    run_id: &'a str,
    at: i64,
    ok: bool,
    source: Option<(&'a str, i64)>,
    max_source_age_secs: u64,
    counts: (usize, usize),
    absent_groups: &'a [String],
    error: Option<(&'static str, String)>,
}

fn insert_pass(conn: &sqlite::Connection, p: &Pass<'_>) -> Result<(), StoreError> {
    let mut st = conn.prepare(
        "INSERT INTO directory_passes (run_id, at, ok, source_sha256, source_mtime, \
         max_source_age_secs, granted, revoked, absent_groups, error_kind, error) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let absent = serde_json::to_string(p.absent_groups).unwrap_or_else(|_| "[]".into());
    let values: [sqlite::Value; 11] = [
        p.run_id.into(),
        sqlite::Value::Integer(p.at),
        sqlite::Value::Integer(i64::from(p.ok)),
        p.source.map_or(sqlite::Value::Null, |s| s.0.into()),
        p.source
            .map_or(sqlite::Value::Null, |s| sqlite::Value::Integer(s.1)),
        sqlite::Value::Integer(i64::try_from(p.max_source_age_secs).unwrap_or(i64::MAX)),
        sqlite::Value::Integer(p.counts.0 as i64),
        sqlite::Value::Integer(p.counts.1 as i64),
        absent.as_str().into(),
        p.error.as_ref().map_or(sqlite::Value::Null, |e| e.0.into()),
        p.error
            .as_ref()
            .map_or(sqlite::Value::Null, |e| e.1.as_str().into()),
    ];
    for (i, v) in values.into_iter().enumerate() {
        st.bind((i + 1, v))?;
    }
    st.next()?;
    Ok(())
}

fn append(
    conn: &sqlite::Connection,
    a: &Applied<'_>,
    action: &str,
    g: &Grant,
) -> Result<(), StoreError> {
    let (seq, prev_hash) = {
        let mut st = conn
            .prepare("SELECT seq, entry_hash FROM directory_grant_log ORDER BY seq DESC LIMIT 1")?;
        match st.next()? {
            sqlite::State::Row => (
                st.read::<i64, _>("seq")? + 1,
                st.read::<String, _>("entry_hash")?,
            ),
            sqlite::State::Done => (1, ZERO_HASH.to_string()),
        }
    };
    let mut e = LogEntry {
        seq,
        at: a.at,
        run_id: a.run_id.to_string(),
        source_sha256: a.source.sha256.clone(),
        action: action.to_string(),
        grant: g.clone(),
        prev_hash,
        entry_hash: String::new(),
    };
    e.entry_hash = e.computed_hash();
    let mut st = conn.prepare(
        "INSERT INTO directory_grant_log (seq, at, run_id, source_sha256, action, kb_id, issuer, \
         subject, group_id, prev_hash, entry_hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let values: [sqlite::Value; 11] = [
        sqlite::Value::Integer(e.seq),
        sqlite::Value::Integer(e.at),
        e.run_id.as_str().into(),
        e.source_sha256.as_str().into(),
        e.action.as_str().into(),
        g.kb_id.as_str().into(),
        g.issuer.as_str().into(),
        g.subject.as_str().into(),
        g.group_id.as_str().into(),
        e.prev_hash.as_str().into(),
        e.entry_hash.as_str().into(),
    ];
    for (i, v) in values.into_iter().enumerate() {
        st.bind((i + 1, v))?;
    }
    st.next()?;
    Ok(())
}

/// The grant rows, all or one KB's.
pub(super) fn select_grants(
    conn: &sqlite::Connection,
    kb_id: Option<&str>,
) -> Result<Vec<Grant>, StoreError> {
    const COLS: &str = "SELECT kb_id, issuer, subject, group_id FROM directory_readers";
    let mut st = match kb_id {
        None => conn.prepare(format!("{COLS} ORDER BY kb_id, issuer, subject, group_id"))?,
        Some(kb) => {
            let mut st = conn.prepare(format!(
                "{COLS} WHERE kb_id = ?1 ORDER BY issuer, subject, group_id"
            ))?;
            st.bind((1, kb))?;
            st
        }
    };
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push(Grant {
            kb_id: st.read("kb_id")?,
            issuer: st.read("issuer")?,
            subject: st.read("subject")?,
            group_id: st.read("group_id")?,
        });
    }
    Ok(out)
}

/// Whether a good pass's grants still count at `now`: its file is no older
/// than the bound and not dated too far ahead.
fn counts(l: &Live, now: i64) -> bool {
    source::fresh(l.source_mtime, now, l.max_source_age_secs).is_ok()
}

/// The grants as the table holds them after a good pass.
fn live_from_table(conn: &sqlite::Connection, a: &Applied<'_>) -> Result<Live, StoreError> {
    let grants = select_grants(conn, None)?
        .into_iter()
        .map(|g| (g.kb_id, g.issuer, g.subject))
        .collect();
    Ok(Live {
        grants,
        source_mtime: a.source.mtime,
        max_source_age_secs: a.max_source_age_secs,
    })
}

/// The latest pass, and the latest good one, as [`Health`] at `now`.
fn health_of(conn: &sqlite::Connection, now: i64) -> Result<Health, StoreError> {
    let mut h = Health {
        healthy: false,
        last_run_id: None,
        last_pass_at: None,
        last_ok: false,
        last_error: None,
        since_last_ok_secs: None,
        source_age_secs: None,
        source_sha256: None,
    };
    let mut st = conn.prepare(
        "SELECT run_id, at, ok, source_mtime, max_source_age_secs, error \
         FROM directory_passes ORDER BY seq DESC LIMIT 1",
    )?;
    let latest = if st.next()? == sqlite::State::Row {
        h.last_run_id = Some(st.read("run_id")?);
        h.last_pass_at = Some(st.read("at")?);
        h.last_ok = st.read::<i64, _>("ok")? == 1;
        h.last_error = st.read("error")?;
        Some((
            st.read::<Option<i64>, _>("source_mtime")?,
            st.read::<i64, _>("max_source_age_secs")?,
        ))
    } else {
        None
    };
    let mut st = conn.prepare(
        "SELECT at, source_mtime, source_sha256 FROM directory_passes \
         WHERE ok = 1 ORDER BY seq DESC LIMIT 1",
    )?;
    if st.next()? == sqlite::State::Row {
        let at: i64 = st.read("at")?;
        let mtime: Option<i64> = st.read("source_mtime")?;
        h.since_last_ok_secs = Some(now.saturating_sub(at));
        h.source_age_secs = mtime.map(|m| now.saturating_sub(m));
        h.source_sha256 = st.read("source_sha256")?;
    }
    // Counts only when the LATEST pass was good, and its file is still fresh
    // now: a pass that failed since, or a file that has aged past its bound
    // because the export stopped, ends every grant.
    if let (true, Some((Some(mtime), max_age))) = (h.last_ok, latest) {
        h.healthy = source::fresh(mtime, now, u64::try_from(max_age).unwrap_or(0)).is_ok();
    }
    Ok(h)
}

fn finish(conn: &sqlite::Connection, result: Result<(), StoreError>) -> Result<(), StoreError> {
    match result {
        Ok(()) => {
            if let Err(e) = conn.execute("COMMIT") {
                let _ = conn.execute("ROLLBACK");
                return Err(e.into());
            }
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}
