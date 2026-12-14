//! The identity-provider binding table (ADR-098 D3, Amendment 1 C1–C3).
//!
//! Maps an external identity provider's `(iss, sub)` to a member fingerprint,
//! one to one in both directions, with the `kind` (`person` | `agent`) that
//! decides who counts as a person (C3) and how the binding was made (`proof`
//! by a signed challenge, or `admin` by the local CLI).
//!
//! Daemon state, outside the CRDT: an IdP migration rewrites this table, never
//! a signed log (D3). It lives in its own SQLite file next to `state.db`
//! ([`BINDINGS_FILE`]) rather than inside it, because the local administrator
//! changes it while the daemon serves: `state.db` is held under the store lock
//! for the daemon's life, while this table is never cached in memory, so a
//! change made by `mae-daemon binding …` in another process takes effect on
//! the listener's next request. SQLite's own locking (WAL, `busy_timeout`,
//! `BEGIN IMMEDIATE`) serialises the two writers.
//!
//! @ai-caution: [security] Only two writers may exist: the local CLI
//! (`binding_cli`, principle #16) and the identity routes (`oauth_binding`),
//! which act only on the presenting token's own subject: ADD its binding after
//! a verified signature, or REMOVE it and revoke its key (ADR-098 Amendment 5)
//! for a person with a fresh second factor. No network method may rebind
//! another subject, unrevoke a key or change a `kind`.

use std::path::Path;
use std::sync::Mutex;

use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};

#[path = "identity_binding_log.rs"]
pub mod log;
#[path = "identity_binding_revoke.rs"]
mod revoke;
pub use log::{Actor, ChainBreak, LogEntry, TableMismatch};
pub use revoke::RevokedKey;

/// The bindings file, in the collab data directory beside `state.db`.
pub const BINDINGS_FILE: &str = "identity-bindings.db";

/// How a binding was made: by a verified signature over a challenge, or by the
/// local administrator without one (C2: shown as such in `binding list`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundBy {
    Proof,
    Admin,
}

impl BoundBy {
    pub fn as_str(self) -> &'static str {
        match self {
            BoundBy::Proof => "proof",
            BoundBy::Admin => "admin",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "proof" => Some(BoundBy::Proof),
            "admin" => Some(BoundBy::Admin),
            _ => None,
        }
    }
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub issuer: String,
    pub subject: String,
    pub fingerprint: String,
    pub kind: PrincipalKind,
    pub bound_by: BoundBy,
    /// Unix seconds.
    pub bound_at: i64,
}

/// Why a write was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingError {
    /// This `(iss, sub)` is already bound; unbind it first (C2).
    SubjectBound,
    /// This fingerprint is already bound to a subject; unbind it first (C2,
    /// D3's "never bind a fingerprint another principal holds").
    FingerprintBound,
    /// No binding matches.
    NotFound,
    /// The fingerprint is not the shape of a member key's ([`is_fingerprint`]),
    /// or the subject is empty.
    Malformed,
    /// The key was revoked when its binding was removed (ADR-098 Amendment
    /// 5): nothing binds it again until the local CLI unrevokes it.
    KeyRevoked,
    Storage(String),
}

impl std::fmt::Display for BindingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SubjectBound => write!(f, "this subject is already bound; unbind it first"),
            Self::FingerprintBound => {
                write!(f, "this fingerprint is already bound; unbind it first")
            }
            Self::NotFound => write!(f, "no such binding"),
            Self::Malformed => write!(
                f,
                "the fingerprint must be a member key's (SHA256:…) and the subject non-empty"
            ),
            Self::KeyRevoked => write!(f, "this key was revoked; only the local CLI unrevokes it"),
            Self::Storage(e) => write!(f, "binding store: {e}"),
        }
    }
}

impl From<sqlite::Error> for BindingError {
    fn from(e: sqlite::Error) -> Self {
        BindingError::Storage(e.to_string())
    }
}

/// The PRIMARY KEY and UNIQUE constraints are the one-to-one rule itself, so a
/// writer that skipped [`BindingStore::bind`]'s checks still cannot break it.
const SCHEMA: &str = "PRAGMA journal_mode=WAL;
     PRAGMA busy_timeout=5000;
     CREATE TABLE IF NOT EXISTS identity_bindings (
         issuer TEXT NOT NULL,
         subject TEXT NOT NULL,
         fingerprint TEXT NOT NULL UNIQUE,
         kind TEXT NOT NULL DEFAULT 'agent' CHECK (kind IN ('person', 'agent')),
         bound_by TEXT NOT NULL CHECK (bound_by IN ('proof', 'admin')),
         bound_at INTEGER NOT NULL,
         PRIMARY KEY (issuer, subject)
     );
     CREATE TABLE IF NOT EXISTS revoked_keys (
         fingerprint TEXT PRIMARY KEY,
         issuer TEXT NOT NULL,
         subject TEXT NOT NULL,
         bound_by TEXT NOT NULL,
         revoked_at INTEGER NOT NULL
     );";

/// `SHA256:` and 43 characters of unpadded standard base64: the only shape
/// `PublicKey::fingerprint` produces. Both writers refuse anything else, so a
/// binding can never name a principal that is not a key.
pub fn is_fingerprint(s: &str) -> bool {
    s.strip_prefix("SHA256:").is_some_and(|b64| {
        b64.len() == 43
            && b64
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
    })
}

/// Which binding a CLI action names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Subject { issuer: String, subject: String },
    Fingerprint(String),
}

/// The table, behind one connection.
pub struct BindingStore {
    conn: Mutex<sqlite::Connection>,
    /// When the daemon last recorded a token's kind for `(issuer, subject)`
    /// (ADR-098 Amendment 4), unix seconds: bounds those writes per binding.
    observed: Mutex<std::collections::HashMap<(String, String), i64>>,
    /// The revoked keys, as last read ([`revoke::Cache`]).
    revoked: Mutex<revoke::Cache>,
}

/// The least time between two kinds the daemon records for one binding: a
/// subject presenting tokens with different groups in turn writes the
/// chained log at most this often, not on every request. Each request's own
/// kind is still its token's; only the recorded flag can lag, by at most this.
pub const OBSERVE_EVERY_SECS: i64 = 600;

impl BindingStore {
    /// Open (creating if absent) the bindings file at `path`.
    pub fn open(path: &Path) -> Result<Self, BindingError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| BindingError::Storage(e.to_string()))?;
        }
        Self::from_conn(sqlite::Connection::open(path)?)
    }

    /// An in-memory table, for tests.
    pub fn open_memory() -> Result<Self, BindingError> {
        Self::from_conn(sqlite::Connection::open(":memory:")?)
    }

    fn from_conn(conn: sqlite::Connection) -> Result<Self, BindingError> {
        conn.execute(SCHEMA)?;
        conn.execute(log::SCHEMA)?;
        log::migrate(&conn)?;
        // Only a log with no entry yet needs its baseline, under the write
        // lock (baseline checks again inside it). Every later open only
        // reads, so it never waits on, or blocks, another writer.
        if log::is_empty(&conn)? {
            conn.execute("BEGIN IMMEDIATE")?;
            let result = select(&conn, None).and_then(|all| log::baseline(&conn, &all, unix_now()));
            finish_tx(&conn, result)?;
        }
        Ok(BindingStore {
            conn: Mutex::new(conn),
            observed: Mutex::default(),
            revoked: Mutex::default(),
        })
    }

    /// The binding log, in order (ADR-117 D7); check it with [`log::verify`].
    pub fn log(&self) -> Result<Vec<LogEntry>, BindingError> {
        log::entries(&self.lock())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, sqlite::Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The binding of `(issuer, subject)`, read from the file on every call.
    pub fn lookup(&self, issuer: &str, subject: &str) -> Result<Option<Binding>, BindingError> {
        let sel = Selector::Subject {
            issuer: issuer.to_string(),
            subject: subject.to_string(),
        };
        Ok(select(&self.lock(), Some(&sel))?.into_iter().next())
    }

    /// Every binding, ordered by issuer then subject.
    pub fn list(&self) -> Result<Vec<Binding>, BindingError> {
        select(&self.lock(), None)
    }

    /// Bind `(issuer, subject)` to `fingerprint` as an `agent` (C3: a binding
    /// is an agent until an administrator sets it). Refused if either side is
    /// already bound: replacing a binding takes an explicit unbind first.
    /// Logged as `actor`'s, in the same transaction.
    pub fn bind(
        &self,
        issuer: &str,
        subject: &str,
        fingerprint: &str,
        bound_by: BoundBy,
        actor: &Actor,
        now: i64,
    ) -> Result<(), BindingError> {
        if !is_fingerprint(fingerprint) || subject.is_empty() {
            return Err(BindingError::Malformed);
        }
        let conn = self.lock();
        conn.execute("BEGIN IMMEDIATE")?;
        let result = bind_in_tx(&conn, issuer, subject, fingerprint, bound_by, now).and_then(|b| {
            let change = log::Change {
                action: "bind",
                binding: &b,
                kind_before: None,
                kind_after: Some(b.kind),
                actor,
                at: now,
            };
            log::append(&conn, &change).map(|_| ())
        });
        finish_tx(&conn, result)
    }

    /// Remove the binding `sel` names and revoke its key (ADR-098 Amendment
    /// 5): until the local CLI unrevokes it, the key is refused on every
    /// session and nothing binds it again. `NotFound` when no binding matches.
    /// Logged as `actor`'s (`unbind`, then `revoke`), in the same transaction.
    pub fn unbind(&self, sel: &Selector, actor: &Actor, now: i64) -> Result<Binding, BindingError> {
        self.unbind_if(sel, None, actor, now)
    }

    /// [`unbind`](Self::unbind) for a subject unbinding its own key over the
    /// network: only while `(issuer, subject)` is still bound to
    /// `fingerprint`, checked in the same transaction, so a binding the
    /// operator changed since the request was authenticated is never the one
    /// removed. `NotFound` otherwise.
    pub fn unbind_own(
        &self,
        issuer: &str,
        subject: &str,
        fingerprint: &str,
        actor: &Actor,
        now: i64,
    ) -> Result<Binding, BindingError> {
        let sel = Selector::Subject {
            issuer: issuer.to_string(),
            subject: subject.to_string(),
        };
        self.unbind_if(&sel, Some(fingerprint), actor, now)
    }

    fn unbind_if(
        &self,
        sel: &Selector,
        expect: Option<&str>,
        actor: &Actor,
        now: i64,
    ) -> Result<Binding, BindingError> {
        let conn = self.lock();
        conn.execute("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<Binding, BindingError> {
            let found = select(&conn, Some(sel))?
                .into_iter()
                .next()
                .filter(|b| expect.is_none_or(|fp| b.fingerprint == fp))
                .ok_or(BindingError::NotFound)?;
            let mut st =
                conn.prepare("DELETE FROM identity_bindings WHERE issuer = ?1 AND subject = ?2")?;
            st.bind((1, found.issuer.as_str()))?;
            st.bind((2, found.subject.as_str()))?;
            while st.next()? != sqlite::State::Done {}
            let change = log::Change {
                action: "unbind",
                binding: &found,
                kind_before: Some(found.kind),
                kind_after: None,
                actor,
                at: now,
            };
            log::append(&conn, &change)?;
            revoke::revoke_in_tx(&conn, &found, actor, now)?;
            Ok(found)
        })();
        self.forget_revoked();
        finish_tx(&conn, result)
    }

    /// Set the `kind` of the binding `sel` names. Logged as `actor`'s, with
    /// the kind before and after, in the same transaction.
    pub fn set_kind(
        &self,
        sel: &Selector,
        kind: PrincipalKind,
        actor: &Actor,
        now: i64,
    ) -> Result<Binding, BindingError> {
        let conn = self.lock();
        conn.execute("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<Binding, BindingError> {
            let mut found = select(&conn, Some(sel))?
                .into_iter()
                .next()
                .ok_or(BindingError::NotFound)?;
            let mut st = conn.prepare(
                "UPDATE identity_bindings SET kind = ?1 WHERE issuer = ?2 AND subject = ?3",
            )?;
            st.bind((1, kind.as_str()))?;
            st.bind((2, found.issuer.as_str()))?;
            st.bind((3, found.subject.as_str()))?;
            while st.next()? != sqlite::State::Done {}
            let before = found.kind;
            found.kind = kind;
            let change = log::Change {
                action: "set_kind",
                binding: &found,
                kind_before: Some(before),
                kind_after: Some(kind),
                actor,
                at: now,
            };
            log::append(&conn, &change)?;
            Ok(found)
        })();
        finish_tx(&conn, result)
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn finish_tx<T>(
    conn: &sqlite::Connection,
    result: Result<T, BindingError>,
) -> Result<T, BindingError> {
    match result {
        Ok(v) => {
            if let Err(e) = conn.execute("COMMIT") {
                // A failed COMMIT can leave the transaction open (SQLite keeps
                // it on SQLITE_BUSY and on a deferred constraint). Left so,
                // every later `BEGIN IMMEDIATE` on this connection fails.
                let _ = conn.execute("ROLLBACK");
                return Err(e.into());
            }
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}

fn bind_in_tx(
    conn: &sqlite::Connection,
    issuer: &str,
    subject: &str,
    fingerprint: &str,
    bound_by: BoundBy,
    now: i64,
) -> Result<Binding, BindingError> {
    let by_subject = Selector::Subject {
        issuer: issuer.to_string(),
        subject: subject.to_string(),
    };
    if !select(conn, Some(&by_subject))?.is_empty() {
        return Err(BindingError::SubjectBound);
    }
    let by_fp = Selector::Fingerprint(fingerprint.to_string());
    if !select(conn, Some(&by_fp))?.is_empty() {
        return Err(BindingError::FingerprintBound);
    }
    if revoke::in_table(conn, fingerprint)? {
        return Err(BindingError::KeyRevoked);
    }
    let mut st = conn.prepare(
        "INSERT INTO identity_bindings (issuer, subject, fingerprint, kind, bound_by, bound_at) \
         VALUES (?1, ?2, ?3, 'agent', ?4, ?5)",
    )?;
    st.bind((1, issuer))?;
    st.bind((2, subject))?;
    st.bind((3, fingerprint))?;
    st.bind((4, bound_by.as_str()))?;
    st.bind((5, now))?;
    while st.next()? != sqlite::State::Done {}
    Ok(Binding {
        issuer: issuer.to_string(),
        subject: subject.to_string(),
        fingerprint: fingerprint.to_string(),
        kind: PrincipalKind::Agent,
        bound_by,
        bound_at: now,
    })
}

fn select(conn: &sqlite::Connection, sel: Option<&Selector>) -> Result<Vec<Binding>, BindingError> {
    const COLS: &str = "SELECT issuer, subject, fingerprint, kind, bound_by, bound_at \
                        FROM identity_bindings";
    let mut st = match sel {
        None => conn.prepare(format!("{COLS} ORDER BY issuer, subject"))?,
        Some(Selector::Subject { issuer, subject }) => {
            let mut st = conn.prepare(format!("{COLS} WHERE issuer = ?1 AND subject = ?2"))?;
            st.bind((1, issuer.as_str()))?;
            st.bind((2, subject.as_str()))?;
            st
        }
        Some(Selector::Fingerprint(fp)) => {
            let mut st = conn.prepare(format!("{COLS} WHERE fingerprint = ?1"))?;
            st.bind((1, fp.as_str()))?;
            st
        }
    };
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        let bad = |col: &str, v: &str| BindingError::Storage(format!("bad {col} '{v}'"));
        let kind: String = st.read("kind")?;
        let bound_by: String = st.read("bound_by")?;
        out.push(Binding {
            issuer: st.read("issuer")?,
            subject: st.read("subject")?,
            fingerprint: st.read("fingerprint")?,
            kind: PrincipalKind::parse(&kind).ok_or_else(|| bad("kind", &kind))?,
            bound_by: BoundBy::parse(&bound_by).ok_or_else(|| bad("bound_by", &bound_by))?,
            bound_at: st.read("bound_at")?,
        });
    }
    Ok(out)
}

/// Resolve an external token's principal through the table (C1, C3).
///
/// Only an `IdpUnbound` principal is looked up: a self-issued token's
/// principal already is a fingerprint, and it is an agent whatever the
/// fingerprint's binding says (C3 needs an IdP sign-in). A bound subject
/// becomes the bound fingerprint. With no store, or no binding, the principal
/// stays an unbound subject — a member of nothing.
///
/// Whether a bound subject is a person: with `people` empty, the binding's
/// flag (C3 as first written). With `people` configured (`[oauth]
/// person_groups`, C3 as amended 2026-12-14), the token alone decides: a
/// person when its groups hold one of `people`, else an agent, whatever the
/// flag says. The flag is then rewritten to what this token showed (logged,
/// as the daemon's) for the reads that list persons without a token in hand.
///
/// @ai-caution: [security] With `people` configured, kind comes from the
/// token on every request, never from the stored flag: a person removed from
/// the group is an agent on their next token. Never read `b.kind` here in
/// that mode.
pub fn resolve(
    vp: ValidatedPrincipal,
    store: Option<&BindingStore>,
    people: &[String],
) -> Result<ValidatedPrincipal, BindingError> {
    resolve_at(vp, store, people, unix_now())
}

/// [`resolve`] at `now` (unix seconds), the time a recorded kind is stamped
/// with and throttled by.
pub(crate) fn resolve_at(
    vp: ValidatedPrincipal,
    store: Option<&BindingStore>,
    people: &[String],
    now: i64,
) -> Result<ValidatedPrincipal, BindingError> {
    if vp.credential != Credential::IdpUnbound {
        return Ok(vp);
    }
    let Some(store) = store else {
        return Ok(vp);
    };
    let Some(b) = store.lookup(&vp.issuer, &vp.subject)? else {
        return Ok(vp);
    };
    let kind = match people.is_empty() {
        true => b.kind,
        false => {
            let observed = person_by_groups(&vp, people);
            if observed != b.kind {
                record_observed(store, &b, observed, now);
            }
            observed
        }
    };
    Ok(ValidatedPrincipal {
        principal: b.fingerprint,
        credential: Credential::IdpBound,
        kind,
        ..vp
    })
}

/// A person when the token's groups hold one of `people`, matched exactly.
fn person_by_groups(vp: &ValidatedPrincipal, people: &[String]) -> PrincipalKind {
    let held = vp.sign_in.as_ref().map(|s| s.groups.as_slice());
    match held.is_some_and(|g| people.iter().any(|p| g.contains(p))) {
        true => PrincipalKind::Person,
        false => PrincipalKind::Agent,
    }
}

/// The kind a token showed, into the stored flag, for the reads that list
/// persons without a token in hand; at most once per binding per
/// [`OBSERVE_EVERY_SECS`]. Best effort: the request's own kind is the
/// token's whatever happens here.
fn record_observed(store: &BindingStore, b: &Binding, kind: PrincipalKind, now: i64) {
    let key = (b.issuer.clone(), b.subject.clone());
    {
        let mut seen = store.observed.lock().unwrap_or_else(|e| e.into_inner());
        if seen
            .get(&key)
            .is_some_and(|last| now.saturating_sub(*last) < OBSERVE_EVERY_SECS)
        {
            return;
        }
        seen.insert(key, now);
    }
    let sel = Selector::Subject {
        issuer: b.issuer.clone(),
        subject: b.subject.clone(),
    };
    if let Err(e) = store.set_kind(&sel, kind, &Actor::Groups, now) {
        tracing::warn!(error = %e, "binding: the kind the token showed was not recorded");
    }
}

/// [`resolve`] for the async listener: the lookup is blocking SQLite behind a
/// mutex, and a CLI writer may hold the file for up to `busy_timeout`, so it
/// runs on the blocking pool rather than stalling a runtime worker. A lookup
/// task that dies is a storage error — the caller fails closed on it.
pub async fn resolve_off_runtime(
    vp: ValidatedPrincipal,
    store: Option<std::sync::Arc<BindingStore>>,
    people: std::sync::Arc<[String]>,
) -> Result<ValidatedPrincipal, BindingError> {
    match store {
        // Only an unbound IdP principal is looked up; the rest need no hop.
        Some(store) if vp.credential == Credential::IdpUnbound => {
            tokio::task::spawn_blocking(move || resolve(vp, Some(&store), &people))
                .await
                .map_err(|e| BindingError::Storage(format!("binding lookup task: {e}")))?
        }
        store => resolve(vp, store.as_deref(), &people),
    }
}

#[cfg(test)]
#[path = "identity_binding_tests.rs"]
mod identity_binding_tests;
