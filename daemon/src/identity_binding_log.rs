//! The binding log (ADR-117 D7, first slice): an append-only, hash-chained
//! record of every change to the identity-binding table, written in the same
//! SQLite transaction as the change it records.
//!
//! A binding's `kind` decides who is a person, and only a person approves
//! (ADR-117 D8), so `set-kind` is an authorisation step: without this log
//! nobody could later say who made someone a person, or who removed a
//! binding, and when.
//!
//! Each entry hashes its own fields and the previous entry's hash, and
//! triggers refuse UPDATE and DELETE on the table. That makes an edit
//! *visible*, not impossible: whoever can write the file can drop the
//! triggers and rewrite the whole chain consistently. Until the chain's head
//! is signed into the daemon's own chain (D7's last step, not built), the log
//! is tamper-evident against a partial edit only. [`check_table`] replays the
//! log against the table, so a binding changed in the table with no entry
//! shows too. It starts when this
//! version first opens the file; what happened before is not recoverable,
//! and a `baseline` entry per binding then present marks that starting point.
//!
//! @ai-caution: [security] Every write to `identity_bindings` goes through
//! `BindingStore` and appends here in the same transaction. A writer that
//! changes the table without an entry breaks the record ADR-117 D7 exists
//! for; never add one.

use sha2::{Digest, Sha256};

use super::{Binding, BindingError};
use crate::oauth_self_issue::PrincipalKind;

/// Version tag of an entry's hashed bytes.
const LOG_V1: &str = "maebindlog/v1";
/// The previous hash of the first entry.
pub const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS identity_binding_log (
         seq INTEGER PRIMARY KEY,
         at INTEGER NOT NULL,
         action TEXT NOT NULL CHECK (action IN ('baseline', 'bind', 'unbind', 'set_kind', \
             'revoke', 'unrevoke')),
         issuer TEXT NOT NULL,
         subject TEXT NOT NULL,
         fingerprint TEXT NOT NULL,
         kind_before TEXT,
         kind_after TEXT,
         bound_by TEXT,
         actor_kind TEXT NOT NULL CHECK (actor_kind IN ('cli', 'proof', 'daemon', 'self')),
         actor TEXT NOT NULL,
         command TEXT NOT NULL,
         prev_hash TEXT NOT NULL,
         entry_hash TEXT NOT NULL
     );
     CREATE TRIGGER IF NOT EXISTS identity_binding_log_no_update
         BEFORE UPDATE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;
     CREATE TRIGGER IF NOT EXISTS identity_binding_log_no_delete
         BEFORE DELETE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;";

/// The table's triggers, recreated by [`migrate`] after its rebuild.
const TRIGGERS: &str = "CREATE TRIGGER IF NOT EXISTS identity_binding_log_no_update
         BEFORE UPDATE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;
     CREATE TRIGGER IF NOT EXISTS identity_binding_log_no_delete
         BEFORE DELETE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;";

/// Whether the log table's CHECK constraints predate `revoke`/`unrevoke` and
/// the `self` actor (2026-12-14): its stored SQL names no `'unrevoke'`.
fn predates_revocation(conn: &sqlite::Connection) -> Result<bool, BindingError> {
    let mut st = conn.prepare(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'identity_binding_log'",
    )?;
    Ok(match st.next()? {
        sqlite::State::Row => !st.read::<String, _>("sql")?.contains("'unrevoke'"),
        sqlite::State::Done => false,
    })
}

/// Widen an older log table's CHECK constraints, once. SQLite cannot alter a
/// CHECK, so the table is rebuilt: every row copied as it is, in one
/// `BEGIN IMMEDIATE` transaction that also checks the copy holds as many rows
/// as the original before the original goes. No field changes, so every entry
/// hash and the chain stay what they were. Dropping the table fires no
/// trigger (SQLite's DROP deletes without them), and the append-only
/// triggers are recreated on the new one.
///
/// @ai-caution: [security] This is the only place the log's rows are ever
/// rewritten, and it copies them verbatim. Never transform a row here: the
/// chain is the record.
pub(super) fn migrate(conn: &sqlite::Connection) -> Result<(), BindingError> {
    if !predates_revocation(conn)? {
        return Ok(());
    }
    conn.execute("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<(), BindingError> {
        // Another process may have migrated it while this one waited.
        if !predates_revocation(conn)? {
            return Ok(());
        }
        let count = |table: &str| -> Result<i64, BindingError> {
            let mut st = conn.prepare(format!("SELECT COUNT(*) AS n FROM {table}"))?;
            st.next()?;
            Ok(st.read::<i64, _>("n")?)
        };
        let before = count("identity_binding_log")?;
        conn.execute("ALTER TABLE identity_binding_log RENAME TO identity_binding_log_old")?;
        // The renamed table keeps its triggers; dropped with it below.
        conn.execute(SCHEMA)?;
        conn.execute(
            "INSERT INTO identity_binding_log SELECT seq, at, action, issuer, subject, \
             fingerprint, kind_before, kind_after, bound_by, actor_kind, actor, command, \
             prev_hash, entry_hash FROM identity_binding_log_old ORDER BY seq",
        )?;
        if count("identity_binding_log")? != before {
            return Err(BindingError::Storage(
                "the binding log's rebuild copied a different number of entries".into(),
            ));
        }
        conn.execute("DROP TABLE identity_binding_log_old")?;
        conn.execute(TRIGGERS)?;
        Ok(())
    })();
    super::finish_tx(conn, result)
}

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// The local CLI: the OS user running it (the effective uid's name; a
    /// label, not proof against the daemon's own account) and its command.
    Cli { os_user: String, command: String },
    /// The proof-of-possession route: the principal that proved the key.
    Proof { principal: String },
    /// The daemon itself (the `baseline` entries).
    Daemon,
    /// The daemon, recording the kind a token's groups showed (`[oauth]
    /// person_groups`, ADR-098 C3 as amended 2026-12-14).
    Groups,
    /// A person acting on their own binding over the network
    /// (`POST /identity/unbind`, ADR-098 Amendment 5): the bound key, and the
    /// route with the sign-in's methods and authentication time.
    Holder { principal: String, command: String },
}

impl Actor {
    fn parts(&self) -> (&'static str, &str, &str) {
        match self {
            Actor::Cli { os_user, command } => ("cli", os_user, command),
            Actor::Proof { principal } => ("proof", principal, "POST /identity/bind"),
            Actor::Daemon => ("daemon", "mae-daemon", "binding log start"),
            Actor::Groups => ("daemon", "mae-daemon", "kind from [oauth] person_groups"),
            Actor::Holder { principal, command } => ("self", principal, command),
        }
    }
}

/// One entry, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: i64,
    /// Unix seconds.
    pub at: i64,
    pub action: String,
    pub issuer: String,
    pub subject: String,
    pub fingerprint: String,
    pub kind_before: Option<String>,
    pub kind_after: Option<String>,
    pub bound_by: Option<String>,
    pub actor_kind: String,
    pub actor: String,
    pub command: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

impl LogEntry {
    /// The hash this entry's fields give, over its `prev_hash`: every field
    /// length-prefixed, so no value can shift into its neighbour.
    pub fn computed_hash(&self) -> String {
        let mut h = Sha256::new();
        let mut put = |b: &[u8]| {
            h.update((b.len() as u64).to_be_bytes());
            h.update(b);
        };
        let opt = |o: &Option<String>| {
            o.as_deref()
                .map_or(vec![0u8], |s| [b"\x01", s.as_bytes()].concat())
        };
        put(LOG_V1.as_bytes());
        put(&self.seq.to_be_bytes());
        put(&self.at.to_be_bytes());
        for f in [&self.action, &self.issuer, &self.subject, &self.fingerprint] {
            put(f.as_bytes());
        }
        for o in [&self.kind_before, &self.kind_after, &self.bound_by] {
            put(&opt(o));
        }
        for f in [
            &self.actor_kind,
            &self.actor,
            &self.command,
            &self.prev_hash,
        ] {
            put(f.as_bytes());
        }
        hex::encode(h.finalize())
    }
}

/// What a change appends.
pub(super) struct Change<'a> {
    pub action: &'static str,
    pub binding: &'a Binding,
    pub kind_before: Option<PrincipalKind>,
    pub kind_after: Option<PrincipalKind>,
    pub actor: &'a Actor,
    pub at: i64,
}

/// Append one entry. Call inside the transaction that makes the change.
pub(super) fn append(conn: &sqlite::Connection, c: &Change<'_>) -> Result<LogEntry, BindingError> {
    let (seq, prev_hash) = {
        let mut st = conn.prepare(
            "SELECT seq, entry_hash FROM identity_binding_log ORDER BY seq DESC LIMIT 1",
        )?;
        match st.next()? {
            sqlite::State::Row => (
                st.read::<i64, _>("seq")? + 1,
                st.read::<String, _>("entry_hash")?,
            ),
            sqlite::State::Done => (1, ZERO_HASH.to_string()),
        }
    };
    let (actor_kind, actor, command) = c.actor.parts();
    let mut e = LogEntry {
        seq,
        at: c.at,
        action: c.action.to_string(),
        issuer: c.binding.issuer.clone(),
        subject: c.binding.subject.clone(),
        fingerprint: c.binding.fingerprint.clone(),
        kind_before: c.kind_before.map(|k| k.as_str().to_string()),
        kind_after: c.kind_after.map(|k| k.as_str().to_string()),
        bound_by: Some(c.binding.bound_by.as_str().to_string()),
        actor_kind: actor_kind.to_string(),
        actor: actor.to_string(),
        command: command.to_string(),
        prev_hash,
        entry_hash: String::new(),
    };
    e.entry_hash = e.computed_hash();
    let mut st = conn.prepare(
        "INSERT INTO identity_binding_log (seq, at, action, issuer, subject, fingerprint, \
         kind_before, kind_after, bound_by, actor_kind, actor, command, prev_hash, entry_hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;
    let text = |o: &Option<String>| o.as_deref().map_or(sqlite::Value::Null, |s| s.into());
    let values: [sqlite::Value; 14] = [
        sqlite::Value::Integer(e.seq),
        sqlite::Value::Integer(e.at),
        e.action.as_str().into(),
        e.issuer.as_str().into(),
        e.subject.as_str().into(),
        e.fingerprint.as_str().into(),
        text(&e.kind_before),
        text(&e.kind_after),
        text(&e.bound_by),
        e.actor_kind.as_str().into(),
        e.actor.as_str().into(),
        e.command.as_str().into(),
        e.prev_hash.as_str().into(),
        e.entry_hash.as_str().into(),
    ];
    for (i, v) in values.into_iter().enumerate() {
        st.bind((i + 1, v))?;
    }
    while st.next()? != sqlite::State::Done {}
    Ok(e)
}

/// On first open by a version with the log: one `baseline` entry per binding
/// already in the table, so the log states where it starts. Runs only while
/// the log is empty, inside the caller's transaction (two processes opening
/// the file at once write it once).
/// Whether the log has no entry yet (a read: it takes no write lock).
pub(super) fn is_empty(conn: &sqlite::Connection) -> Result<bool, BindingError> {
    let mut st = conn.prepare("SELECT 1 FROM identity_binding_log LIMIT 1")?;
    Ok(st.next()? == sqlite::State::Done)
}

pub(super) fn baseline(
    conn: &sqlite::Connection,
    existing: &[Binding],
    at: i64,
) -> Result<(), BindingError> {
    let mut st = conn.prepare("SELECT 1 FROM identity_binding_log LIMIT 1")?;
    if st.next()? == sqlite::State::Row {
        return Ok(());
    }
    for b in existing {
        append(
            conn,
            &Change {
                action: "baseline",
                binding: b,
                kind_before: None,
                kind_after: Some(b.kind),
                actor: &Actor::Daemon,
                at,
            },
        )?;
    }
    Ok(())
}

/// Every entry, in order.
pub(super) fn entries(conn: &sqlite::Connection) -> Result<Vec<LogEntry>, BindingError> {
    let mut st = conn.prepare(
        "SELECT seq, at, action, issuer, subject, fingerprint, kind_before, kind_after, \
         bound_by, actor_kind, actor, command, prev_hash, entry_hash \
         FROM identity_binding_log ORDER BY seq",
    )?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push(LogEntry {
            seq: st.read("seq")?,
            at: st.read("at")?,
            action: st.read("action")?,
            issuer: st.read("issuer")?,
            subject: st.read("subject")?,
            fingerprint: st.read("fingerprint")?,
            kind_before: st.read("kind_before")?,
            kind_after: st.read("kind_after")?,
            bound_by: st.read("bound_by")?,
            actor_kind: st.read("actor_kind")?,
            actor: st.read("actor")?,
            command: st.read("command")?,
            prev_hash: st.read("prev_hash")?,
            entry_hash: st.read("entry_hash")?,
        });
    }
    Ok(out)
}

/// Where a chain breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainBreak {
    pub seq: i64,
    pub reason: &'static str,
}

/// Check the chain: sequence numbers 1, 2, 3…, each entry's hash over its
/// own fields, and each `prev_hash` the hash before it. The number of
/// entries when it holds.
pub fn verify(entries: &[LogEntry]) -> Result<usize, ChainBreak> {
    let mut prev = ZERO_HASH.to_string();
    for (i, e) in entries.iter().enumerate() {
        let brk = |reason| ChainBreak { seq: e.seq, reason };
        if e.seq != i as i64 + 1 {
            return Err(brk("an entry is missing before this one"));
        }
        if e.prev_hash != prev {
            return Err(brk("its previous hash is not the entry before it"));
        }
        if e.computed_hash() != e.entry_hash {
            return Err(brk("its fields do not match its hash"));
        }
        prev = e.entry_hash.clone();
    }
    Ok(entries.len())
}

/// A binding the table and the replayed log disagree about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableMismatch {
    pub issuer: String,
    pub subject: String,
    pub reason: &'static str,
}

/// What the log says is bound: `(issuer, subject)` to
/// `(fingerprint, kind, bound_by)`.
type Replayed = std::collections::BTreeMap<(String, String), (String, String, String)>;

fn replay(entries: &[LogEntry]) -> Replayed {
    let mut out = Replayed::new();
    for e in entries {
        let key = (e.issuer.clone(), e.subject.clone());
        let kind = e.kind_after.clone().unwrap_or_default();
        match e.action.as_str() {
            "unbind" => {
                out.remove(&key);
            }
            "set_kind" => {
                if let Some(b) = out.get_mut(&key) {
                    b.1 = kind;
                }
            }
            // A key's revocation changes no binding; [`check_revoked`] replays it.
            "revoke" | "unrevoke" => {}
            _ => {
                let by = e.bound_by.clone().unwrap_or_default();
                out.insert(key, (e.fingerprint.clone(), kind, by));
            }
        }
    }
    out
}

/// Check that replaying the log gives exactly the table's bindings, so a
/// change written to the table with no entry (a direct edit of the file, or
/// a writer that predates the log) shows. Run it after [`verify`]: it trusts
/// the entries it replays. `bound_at` is not compared; it decides nothing.
pub fn check_table(entries: &[LogEntry], table: &[Binding]) -> Result<(), TableMismatch> {
    let mut logged = replay(entries);
    let miss = |issuer: &str, subject: &str, reason| TableMismatch {
        issuer: issuer.to_string(),
        subject: subject.to_string(),
        reason,
    };
    for b in table {
        let key = (b.issuer.clone(), b.subject.clone());
        let Some((fp, kind, by)) = logged.remove(&key) else {
            return Err(miss(
                &b.issuer,
                &b.subject,
                "the table holds a binding the log never recorded",
            ));
        };
        if fp != b.fingerprint || kind != b.kind.as_str() || by != b.bound_by.as_str() {
            return Err(miss(
                &b.issuer,
                &b.subject,
                "the table's binding differs from the log's",
            ));
        }
    }
    match logged.into_keys().next() {
        Some((issuer, subject)) => Err(miss(
            &issuer,
            &subject,
            "the log holds a binding the table does not",
        )),
        None => Ok(()),
    }
}

/// Check that replaying the log's `revoke` and `unrevoke` entries gives
/// exactly the revoked keys the table holds. `Err` names a key they disagree
/// about. Run it after [`verify`].
pub fn check_revoked(entries: &[LogEntry], revoked: &[String]) -> Result<(), String> {
    let mut logged = std::collections::BTreeSet::new();
    for e in entries {
        match e.action.as_str() {
            "revoke" => {
                logged.insert(e.fingerprint.clone());
            }
            "unrevoke" => {
                logged.remove(&e.fingerprint);
            }
            _ => {}
        }
    }
    for fp in revoked {
        if !logged.remove(fp) {
            return Err(fp.clone());
        }
    }
    match logged.into_iter().next() {
        Some(fp) => Err(fp),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "identity_binding_log_tests.rs"]
mod tests;
