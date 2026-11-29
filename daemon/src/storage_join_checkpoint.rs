//! SQL for the last verified join checkpoint per KB (ADR-036 Amendment 3 H5).
//!
//! One value per KB: the `issued_at` of the newest owner-signed checkpoint this
//! daemon verified when joining it. A checkpoint older than that is refused as
//! a replay. Local to this daemon and never synced. It only ever grows.

use super::StorageError;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_join_checkpoints (
     kb_id TEXT PRIMARY KEY,
     issued_at INTEGER NOT NULL
 );";

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

pub(super) fn get(conn: &sqlite::Connection, kb_id: &str) -> Result<Option<u64>, StorageError> {
    let mut stmt = conn.prepare("SELECT issued_at FROM kb_join_checkpoints WHERE kb_id = ?1")?;
    stmt.bind((1, kb_id))?;
    match stmt.next()? {
        sqlite::State::Row => {
            let v = stmt.read::<i64, _>("issued_at")?;
            u64::try_from(v).map(Some).map_err(|_| {
                StorageError::Sqlite(format!("KB '{kb_id}': a negative checkpoint time"))
            })
        }
        sqlite::State::Done => Ok(None),
    }
}

/// Record `issued_at` for `kb_id`, keeping the larger of it and what is held:
/// a slower writer can never move the floor back.
pub(super) fn put(
    conn: &sqlite::Connection,
    kb_id: &str,
    issued_at: u64,
) -> Result<(), StorageError> {
    let v = i64::try_from(issued_at)
        .map_err(|_| StorageError::Sqlite(format!("KB '{kb_id}': a checkpoint time past i64")))?;
    let mut stmt = conn.prepare(
        "INSERT INTO kb_join_checkpoints (kb_id, issued_at) VALUES (?1, ?2)
         ON CONFLICT(kb_id) DO UPDATE SET issued_at = MAX(issued_at, excluded.issued_at)",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, v))?;
    stmt.next()?;
    Ok(())
}
