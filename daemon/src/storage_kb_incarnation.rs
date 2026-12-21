//! SQL for a KB's incarnation: a value the daemon replaces whenever the KB's
//! stored history goes back to an earlier state (a checkpoint restore, a
//! backup install). It is folded into every member's client id
//! (`mae_sync::kb::derive_kb_client_id_at`), so after a restore every author
//! writes under a client id it has never used.
//!
//! One row per KB whose incarnation was ever set; a KB with no row is at 0,
//! "never restored", whose client ids are the ones derived before this table
//! existed. Every change is also appended to a log with who made it, why and
//! when, which the fence reads to name a write from an earlier incarnation.
//! Local to this daemon and never synced, like `kb_withdrawn`: it describes
//! this daemon's copy of the KB, not a property a peer may set.
//!
//! The value is stored as decimal text: it is a full u64, which SQLite's
//! signed INTEGER does not hold.

use super::StorageError;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_incarnation (
     kb_id TEXT PRIMARY KEY,
     incarnation TEXT NOT NULL,
     set_by TEXT NOT NULL,
     reason TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );
 CREATE TABLE IF NOT EXISTS kb_incarnation_log (
     seq INTEGER PRIMARY KEY AUTOINCREMENT,
     kb_id TEXT NOT NULL,
     incarnation TEXT NOT NULL,
     set_by TEXT NOT NULL,
     reason TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );
 CREATE TRIGGER IF NOT EXISTS kb_incarnation_log_no_update
     BEFORE UPDATE ON kb_incarnation_log
     BEGIN SELECT RAISE(ABORT, 'kb_incarnation_log is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_incarnation_log_no_delete
     BEFORE DELETE ON kb_incarnation_log
     BEGIN SELECT RAISE(ABORT, 'kb_incarnation_log is append-only'); END;";

/// One change of a KB's incarnation, as the log holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncarnationChange {
    pub incarnation: u64,
    pub set_by: String,
    pub reason: String,
    /// SQLite `datetime('now')`, UTC.
    pub set_at: String,
}

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

fn parse(kb_id: &str, text: &str) -> Result<u64, StorageError> {
    text.parse()
        .map_err(|_| StorageError::Sqlite(format!("KB '{kb_id}': unreadable incarnation {text:?}")))
}

/// Every KB with an incarnation set, and its value. An unreadable value is
/// an error, never 0, so the fence refuses rather than derive an id from it.
pub(super) fn load(conn: &sqlite::Connection) -> Result<Vec<(String, u64)>, StorageError> {
    let mut stmt = conn.prepare("SELECT kb_id, incarnation FROM kb_incarnation")?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        let kb = stmt.read::<String, _>("kb_id")?;
        let value = parse(&kb, &stmt.read::<String, _>("incarnation")?)?;
        out.push((kb, value));
    }
    Ok(out)
}

/// Every change of `kb_id`'s incarnation, oldest first.
pub(super) fn log(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Vec<IncarnationChange>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT incarnation, set_by, reason, set_at FROM kb_incarnation_log
         WHERE kb_id = ?1 ORDER BY seq",
    )?;
    stmt.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(IncarnationChange {
            incarnation: parse(kb_id, &stmt.read::<String, _>("incarnation")?)?,
            set_by: stmt.read::<String, _>("set_by")?,
            reason: stmt.read::<String, _>("reason")?,
            set_at: stmt.read::<String, _>("set_at")?,
        });
    }
    Ok(out)
}

/// Set `kb_id`'s incarnation to `value` and log the change, in one
/// transaction. The caller draws `value`; 0 is refused, since it means
/// "never restored".
pub(super) fn set(
    conn: &sqlite::Connection,
    kb_id: &str,
    value: u64,
    set_by: &str,
    reason: &str,
) -> Result<(), StorageError> {
    if value == 0 {
        return Err(StorageError::Sqlite(
            "an incarnation is never set back to 0".into(),
        ));
    }
    conn.execute("BEGIN IMMEDIATE")?;
    let done = set_in_txn(conn, kb_id, value, set_by, reason);
    super::finish_txn(conn, done)
}

fn set_in_txn(
    conn: &sqlite::Connection,
    kb_id: &str,
    value: u64,
    set_by: &str,
    reason: &str,
) -> Result<(), StorageError> {
    let text = value.to_string();
    for sql in [
        "INSERT INTO kb_incarnation (kb_id, incarnation, set_by, reason) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(kb_id) DO UPDATE SET incarnation = excluded.incarnation,
             set_by = excluded.set_by, reason = excluded.reason, set_at = datetime('now')",
        "INSERT INTO kb_incarnation_log (kb_id, incarnation, set_by, reason)
         VALUES (?1, ?2, ?3, ?4)",
    ] {
        let mut stmt = conn.prepare(sql)?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, text.as_str()))?;
        stmt.bind((3, set_by))?;
        stmt.bind((4, reason))?;
        stmt.next()?;
    }
    Ok(())
}

/// Every KB the store holds a collection document for.
pub(super) fn kbs_in_store(conn: &sqlite::Connection) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT doc_name FROM wal UNION SELECT doc_name FROM snapshots ORDER BY doc_name",
    )?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        let name = stmt.read::<String, _>("doc_name")?;
        if let Some(mae_sync::DocAddress::KbCollection { kb_id }) =
            mae_sync::DocAddress::parse(&name)
        {
            out.push(kb_id);
        }
    }
    Ok(out)
}

/// Give every KB in the store a fresh incarnation, each different from the
/// one it had, in one transaction: all of them change, or none does.
pub(super) fn rotate_all(
    conn: &sqlite::Connection,
    set_by: &str,
    reason: &str,
) -> Result<Vec<(String, u64)>, StorageError> {
    conn.execute("BEGIN IMMEDIATE")?;
    let done = (|| {
        let current: std::collections::HashMap<String, u64> = load(conn)?.into_iter().collect();
        let kbs = kbs_in_store(conn)?;
        let mut out = Vec::with_capacity(kbs.len());
        for kb in kbs {
            let value = fresh_unlike(current.get(&kb).copied().unwrap_or(0));
            set_in_txn(conn, &kb, value, set_by, reason)?;
            out.push((kb, value));
        }
        Ok(out)
    })();
    super::finish_txn(conn, done)
}

/// A fresh non-zero incarnation other than `current`.
pub(super) fn fresh_unlike(current: u64) -> u64 {
    loop {
        let v = mae_sync::kb::fresh_incarnation();
        if v != current {
            return v;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_log_is_append_only_and_zero_is_refused() {
        let conn = sqlite::open(":memory:").unwrap();
        super::ensure_schema(&conn).unwrap();
        super::set(&conn, "k", 7, "op", "why").unwrap();
        assert!(super::set(&conn, "k", 0, "op", "why").is_err());
        assert!(conn.execute("DELETE FROM kb_incarnation_log").is_err());
        assert!(conn
            .execute("UPDATE kb_incarnation_log SET incarnation = '1'")
            .is_err());
        assert_eq!(super::load(&conn).unwrap(), vec![("k".to_string(), 7)]);
        assert_eq!(super::log(&conn, "k").unwrap().len(), 1);
    }

    /// A full u64 round-trips: SQLite's INTEGER would not hold it.
    #[test]
    fn a_value_past_i64_reads_back_exactly() {
        let conn = sqlite::open(":memory:").unwrap();
        super::ensure_schema(&conn).unwrap();
        super::set(&conn, "k", u64::MAX, "op", "why").unwrap();
        assert_eq!(super::load(&conn).unwrap()[0].1, u64::MAX);
    }
}
