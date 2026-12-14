//! Revoked keys (ADR-098 Amendment 5): removing a binding revokes its key.
//!
//! A person's key is also the key of the agent in their editor, so unbinding
//! it alone would leave the agent's mTLS sessions and self-issued tokens
//! working. Revocation closes those: a revoked key is refused on the collab
//! listener (at the handshake and on every frame), on every HTTPS route and on
//! the sync socket, and no binding takes it again. Only the local CLI
//! unrevokes (`mae-daemon binding unrevoke`).
//!
//! The table changes only beside a log entry in the same transaction (`revoke`
//! with every unbind, `unrevoke`), so [`super::log::check_revoked`] can replay
//! it. Reads are per request and per frame, so the set is cached and re-read
//! whenever another connection (the CLI) has committed to the file, which
//! SQLite's `data_version` says; this connection's own writes clear it.
//!
//! @ai-caution: [security] A read that fails must refuse, never admit:
//! [`BindingStore::is_revoked`] returns the error, and every caller treats it
//! as revoked.

use std::collections::BTreeSet;

use super::{finish_tx, log, Actor, Binding, BindingError, BindingStore, BoundBy};

/// The revoked set as last read, and the file's `data_version` then.
#[derive(Debug, Default)]
pub(super) struct Cache {
    read_at: Option<i64>,
    keys: BTreeSet<String>,
}

/// One revoked key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokedKey {
    pub fingerprint: String,
    /// The subject it was bound to when revoked.
    pub issuer: String,
    pub subject: String,
    /// Unix seconds.
    pub revoked_at: i64,
}

pub(super) fn in_table(conn: &sqlite::Connection, fp: &str) -> Result<bool, BindingError> {
    let mut st = conn.prepare("SELECT 1 FROM revoked_keys WHERE fingerprint = ?1")?;
    st.bind((1, fp))?;
    Ok(st.next()? == sqlite::State::Row)
}

/// Revoke the key of `b`, just unbound, inside the caller's transaction.
pub(super) fn revoke_in_tx(
    conn: &sqlite::Connection,
    b: &Binding,
    actor: &Actor,
    now: i64,
) -> Result<(), BindingError> {
    let mut st = conn.prepare(
        "INSERT OR REPLACE INTO revoked_keys (fingerprint, issuer, subject, bound_by, revoked_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    st.bind((1, b.fingerprint.as_str()))?;
    st.bind((2, b.issuer.as_str()))?;
    st.bind((3, b.subject.as_str()))?;
    st.bind((4, b.bound_by.as_str()))?;
    st.bind((5, now))?;
    while st.next()? != sqlite::State::Done {}
    let change = log::Change {
        action: "revoke",
        binding: b,
        kind_before: None,
        kind_after: None,
        actor,
        at: now,
    };
    log::append(conn, &change).map(|_| ())
}

fn data_version(conn: &sqlite::Connection) -> Result<i64, BindingError> {
    let mut st = conn.prepare("PRAGMA data_version")?;
    st.next()?;
    Ok(st.read::<i64, _>(0)?)
}

fn rows(conn: &sqlite::Connection) -> Result<Vec<RevokedKey>, BindingError> {
    let mut st = conn.prepare(
        "SELECT fingerprint, issuer, subject, revoked_at FROM revoked_keys ORDER BY fingerprint",
    )?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push(RevokedKey {
            fingerprint: st.read("fingerprint")?,
            issuer: st.read("issuer")?,
            subject: st.read("subject")?,
            revoked_at: st.read("revoked_at")?,
        });
    }
    Ok(out)
}

impl BindingStore {
    /// Whether `fingerprint` is revoked. An `Err` is a read that failed: the
    /// caller refuses, as if it were.
    pub fn is_revoked(&self, fingerprint: &str) -> Result<bool, BindingError> {
        let conn = self.lock();
        let version = data_version(&conn)?;
        let mut cache = self.revoked.lock().unwrap_or_else(|e| e.into_inner());
        if cache.read_at != Some(version) {
            cache.keys = rows(&conn)?.into_iter().map(|r| r.fingerprint).collect();
            cache.read_at = Some(version);
        }
        Ok(cache.keys.contains(fingerprint))
    }

    /// Every revoked key, by fingerprint.
    pub fn revoked(&self) -> Result<Vec<RevokedKey>, BindingError> {
        rows(&self.lock())
    }

    /// Lift the revocation of `fingerprint`: the local CLI's alone. `NotFound`
    /// when it is not revoked. Logged as `actor`'s, in the same transaction.
    pub fn unrevoke(
        &self,
        fingerprint: &str,
        actor: &Actor,
        now: i64,
    ) -> Result<RevokedKey, BindingError> {
        let conn = self.lock();
        conn.execute("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<RevokedKey, BindingError> {
            let mut st = conn.prepare(
                "SELECT fingerprint, issuer, subject, bound_by, revoked_at FROM revoked_keys \
                 WHERE fingerprint = ?1",
            )?;
            st.bind((1, fingerprint))?;
            if st.next()? != sqlite::State::Row {
                return Err(BindingError::NotFound);
            }
            let key = RevokedKey {
                fingerprint: st.read("fingerprint")?,
                issuer: st.read("issuer")?,
                subject: st.read("subject")?,
                revoked_at: st.read("revoked_at")?,
            };
            let bound_by = match st.read::<String, _>("bound_by")?.as_str() {
                "admin" => BoundBy::Admin,
                _ => BoundBy::Proof,
            };
            drop(st);
            let mut del = conn.prepare("DELETE FROM revoked_keys WHERE fingerprint = ?1")?;
            del.bind((1, fingerprint))?;
            while del.next()? != sqlite::State::Done {}
            let b = Binding {
                issuer: key.issuer.clone(),
                subject: key.subject.clone(),
                fingerprint: key.fingerprint.clone(),
                kind: crate::oauth_self_issue::PrincipalKind::Agent,
                bound_by,
                bound_at: key.revoked_at,
            };
            let change = log::Change {
                action: "unrevoke",
                binding: &b,
                kind_before: None,
                kind_after: None,
                actor,
                at: now,
            };
            log::append(&conn, &change)?;
            Ok(key)
        })();
        self.forget_revoked();
        finish_tx(&conn, result)
    }

    /// Clear the cache: this connection's own commits do not move
    /// `data_version`.
    pub(super) fn forget_revoked(&self) {
        let mut cache = self.revoked.lock().unwrap_or_else(|e| e.into_inner());
        cache.read_at = None;
    }
}

#[cfg(test)]
#[path = "identity_binding_revoke_tests.rs"]
mod tests;
