//! SQL for withdrawn KBs (G3.3): a KB the operator has taken off this daemon.
//! While withdrawn, every request that reaches it is refused `kb_withdrawn`.
//!
//! One row per withdrawn KB, plus an append-only log of every change, with who
//! made it and why. Like `kb_read_only`, it is local to this daemon and never
//! synced: it is the operator's control over this daemon's copy, not a
//! property of the KB that a peer may set.

use super::StorageError;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_withdrawn (
     kb_id TEXT PRIMARY KEY,
     set_by TEXT NOT NULL,
     reason TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );
 CREATE TABLE IF NOT EXISTS kb_withdrawn_log (
     seq INTEGER PRIMARY KEY AUTOINCREMENT,
     kb_id TEXT NOT NULL,
     withdrawn INTEGER NOT NULL CHECK (withdrawn IN (0, 1)),
     set_by TEXT NOT NULL,
     reason TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );
 CREATE TRIGGER IF NOT EXISTS kb_withdrawn_log_no_update
     BEFORE UPDATE ON kb_withdrawn_log
     BEGIN SELECT RAISE(ABORT, 'kb_withdrawn_log is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_withdrawn_log_no_delete
     BEFORE DELETE ON kb_withdrawn_log
     BEGIN SELECT RAISE(ABORT, 'kb_withdrawn_log is append-only'); END;";

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

/// Every withdrawn KB.
pub(super) fn load(conn: &sqlite::Connection) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare("SELECT kb_id FROM kb_withdrawn")?;
    let mut ids = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        ids.push(stmt.read::<String, _>("kb_id")?);
    }
    Ok(ids)
}

/// Withdraw `kb_id` or restore it, and log the change, in one transaction.
/// Returns whether anything changed: withdrawing a withdrawn KB, or restoring
/// one that is not withdrawn, changes and logs nothing.
pub(super) fn set(
    conn: &sqlite::Connection,
    kb_id: &str,
    withdrawn: bool,
    set_by: &str,
    reason: &str,
) -> Result<bool, StorageError> {
    conn.execute("BEGIN IMMEDIATE")?;
    let done = (|| -> Result<bool, StorageError> {
        let mut stmt = match withdrawn {
            true => conn.prepare(
                "INSERT INTO kb_withdrawn (kb_id, set_by, reason) VALUES (?1, ?2, ?3)
                 ON CONFLICT(kb_id) DO NOTHING",
            )?,
            false => conn.prepare(
                "DELETE FROM kb_withdrawn WHERE kb_id = ?1 AND ?2 IS NOT NULL AND ?3 IS NOT NULL",
            )?,
        };
        stmt.bind((1, kb_id))?;
        stmt.bind((2, set_by))?;
        stmt.bind((3, reason))?;
        stmt.next()?;
        drop(stmt);
        if conn.change_count() == 0 {
            return Ok(false);
        }
        let mut log = conn.prepare(
            "INSERT INTO kb_withdrawn_log (kb_id, withdrawn, set_by, reason)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        log.bind((1, kb_id))?;
        log.bind((2, i64::from(withdrawn)))?;
        log.bind((3, set_by))?;
        log.bind((4, reason))?;
        log.next()?;
        Ok(true)
    })();
    match done {
        Ok(changed) => conn.execute("COMMIT").map(|()| changed).map_err(Into::into),
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}
