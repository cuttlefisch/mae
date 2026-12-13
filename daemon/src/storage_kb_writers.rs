//! SQL for who may write a KB's content: today one setting, read-only (G1.2).
//!
//! One row per read-only KB, plus an append-only log of every change, so the
//! question "when was this KB read-only, and who said so" is answered from the
//! store. Local to this daemon and never synced: it is the operator's control
//! over this daemon's copy, not a property of the KB a peer may set.

use super::StorageError;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_read_only (
     kb_id TEXT PRIMARY KEY,
     set_by TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );
 CREATE TABLE IF NOT EXISTS kb_writers_log (
     seq INTEGER PRIMARY KEY AUTOINCREMENT,
     kb_id TEXT NOT NULL,
     read_only INTEGER NOT NULL CHECK (read_only IN (0, 1)),
     set_by TEXT NOT NULL,
     set_at TEXT NOT NULL DEFAULT (datetime('now'))
 );";

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

/// Every read-only KB.
pub(super) fn load(conn: &sqlite::Connection) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare("SELECT kb_id FROM kb_read_only")?;
    let mut ids = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        ids.push(stmt.read::<String, _>("kb_id")?);
    }
    Ok(ids)
}

/// Make `kb_id` read-only or writable, and log it, in one transaction.
pub(super) fn set(
    conn: &sqlite::Connection,
    kb_id: &str,
    read_only: bool,
    set_by: &str,
) -> Result<(), StorageError> {
    conn.execute("BEGIN IMMEDIATE")?;
    let done = (|| -> Result<(), StorageError> {
        let mut stmt = match read_only {
            true => conn.prepare(
                "INSERT INTO kb_read_only (kb_id, set_by) VALUES (?1, ?2)
                 ON CONFLICT(kb_id) DO UPDATE SET set_by = excluded.set_by,
                                                  set_at = datetime('now')",
            )?,
            false => {
                conn.prepare("DELETE FROM kb_read_only WHERE kb_id = ?1 AND ?2 IS NOT NULL")?
            }
        };
        stmt.bind((1, kb_id))?;
        stmt.bind((2, set_by))?;
        stmt.next()?;
        let mut log = conn
            .prepare("INSERT INTO kb_writers_log (kb_id, read_only, set_by) VALUES (?1, ?2, ?3)")?;
        log.bind((1, kb_id))?;
        log.bind((2, i64::from(read_only)))?;
        log.bind((3, set_by))?;
        log.next()?;
        Ok(())
    })();
    match done {
        Ok(()) => conn.execute("COMMIT").map_err(Into::into),
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}
