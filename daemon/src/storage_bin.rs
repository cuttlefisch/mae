//! SQL for the node bin (ADR-125 D1; see `node_bin`).
//!
//! One table, `kb_bin`, on the storage shard of the KB's collection document
//! (`kbc:<kb_id>`): the shard its WAL rows are on, so a row is added or deleted
//! in the same transaction as the WAL append that unlists or re-lists the node.
//! `delete_document` never touches it: a deleted node's document must outlive
//! its listing, which is the point of a bin.

use crate::node_bin::{BinChange, BinCursor, BinRow};

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_bin (
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     title TEXT NOT NULL,
     version TEXT,
     deleted_by TEXT NOT NULL,
     deleted_at INTEGER NOT NULL,
     incoming_links INTEGER,
     PRIMARY KEY (kb_id, node_id)
 );
 CREATE INDEX IF NOT EXISTS kb_bin_newest ON kb_bin (kb_id, deleted_at DESC, node_id DESC);";

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

/// Apply `change` inside the caller's transaction. A node binned again (it was
/// restored and deleted once more) replaces its earlier row: the latest delete
/// is the one that counts for its undo window and its retention.
pub(super) fn write(conn: &sqlite::Connection, change: &BinChange) -> Result<(), sqlite::Error> {
    for id in &change.restored {
        let mut stmt = conn.prepare("DELETE FROM kb_bin WHERE kb_id = ?1 AND node_id = ?2")?;
        stmt.bind((1, change.kb_id.as_str()))?;
        stmt.bind((2, id.as_str()))?;
        stmt.next()?;
        // ADR-125 Amendment 2: a purge that committed after this restore was
        // judged took the row; the restore fails with the whole write rather
        // than list a node whose document is gone.
        if conn.change_count() == 0
            && !super::bin_purge::purged(conn, &change.kb_id, std::slice::from_ref(id))?.is_empty()
        {
            return Err(sqlite::Error {
                code: None,
                message: Some(format!("node {id} was purged while it was being restored")),
            });
        }
    }
    for r in &change.binned {
        let mut stmt = conn.prepare(
            "INSERT OR REPLACE INTO kb_bin
             (kb_id, node_id, title, version, deleted_by, deleted_at, incoming_links)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        stmt.bind((1, r.kb_id.as_str()))?;
        stmt.bind((2, r.node_id.as_str()))?;
        stmt.bind((3, r.title.as_str()))?;
        stmt.bind((4, r.version.as_deref()))?;
        stmt.bind((5, r.deleted_by.as_str()))?;
        stmt.bind((6, r.deleted_at as i64))?;
        stmt.bind((7, r.incoming_links.map(|n| n as i64)))?;
        stmt.next()?;
    }
    Ok(())
}

const COLUMNS: &str = "kb_id, node_id, title, version, deleted_by, deleted_at, incoming_links";

fn read_row(stmt: &sqlite::Statement<'_>) -> Result<BinRow, sqlite::Error> {
    Ok(BinRow {
        kb_id: stmt.read::<String, _>(0)?,
        node_id: stmt.read::<String, _>(1)?,
        title: stmt.read::<String, _>(2)?,
        version: stmt.read::<Option<String>, _>(3)?,
        deleted_by: stmt.read::<String, _>(4)?,
        deleted_at: stmt.read::<i64, _>(5)?.max(0) as u64,
        incoming_links: stmt.read::<Option<i64>, _>(6)?.map(|n| n.max(0) as u64),
    })
}

/// The rows of `kb_id` among `node_ids`, in node-id order.
pub(super) fn rows_for(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_ids: &[String],
) -> Result<Vec<BinRow>, sqlite::Error> {
    let mut out = Vec::new();
    let mut stmt = conn.prepare(format!(
        "SELECT {COLUMNS} FROM kb_bin WHERE kb_id = ?1 AND node_id = ?2"
    ))?;
    let mut ids: Vec<&String> = node_ids.iter().collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        stmt.reset()?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, id.as_str()))?;
        if let sqlite::State::Row = stmt.next()? {
            out.push(read_row(&stmt)?);
        }
    }
    Ok(out)
}

/// A page of `kb_id`'s rows, newest first (ties by node id, descending),
/// after `after`, at most `limit`; only those `deleted_by` names, when it is
/// given.
pub(super) fn page(
    conn: &sqlite::Connection,
    kb_id: &str,
    after: Option<&BinCursor>,
    limit: u32,
    deleted_by: Option<&str>,
) -> Result<Vec<BinRow>, sqlite::Error> {
    let mut stmt = conn.prepare(format!(
        "SELECT {COLUMNS} FROM kb_bin
         WHERE kb_id = ?1 AND (?4 IS NULL OR deleted_by = ?4)
           AND (?2 IS NULL OR deleted_at < ?2 OR (deleted_at = ?2 AND node_id < ?3))
         ORDER BY deleted_at DESC, node_id DESC LIMIT ?5"
    ))?;
    let at = after.map(|c| i64::try_from(c.deleted_at).unwrap_or(i64::MAX));
    stmt.bind((1, kb_id))?;
    stmt.bind((2, at))?;
    stmt.bind((3, after.map(|c| c.node_id.as_str())))?;
    stmt.bind((4, deleted_by))?;
    stmt.bind((5, i64::from(limit)))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(read_row(&stmt)?);
    }
    Ok(out)
}

/// ADR-125 Amendment 3: what plaintext titles KB `kb_id`'s bin holds. The
/// purge record first: it is never deleted, so it decides for good.
pub(super) fn plaintext(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Option<super::PlaintextHeld>, super::StorageError> {
    for (table, held) in [
        ("kb_bin_purges", super::PlaintextHeld::Purges),
        ("kb_bin", super::PlaintextHeld::Bin),
    ] {
        let mut stmt = conn.prepare(format!(
            "SELECT 1 FROM {table} WHERE kb_id = ?1 AND title <> '' LIMIT 1"
        ))?;
        stmt.bind((1, kb_id))?;
        if matches!(stmt.next()?, sqlite::State::Row) {
            return Ok(Some(held));
        }
    }
    Ok(None)
}
