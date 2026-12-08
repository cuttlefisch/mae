//! SQL for a purge (ADR-125 D5) and its record.
//!
//! One function runs inside the caller's transaction on the store's one
//! writer: it deletes the node's document (snapshot and WAL), the rows kept
//! about that document (its editor record and its open history session),
//! drops the content of every ADR-116 history version of the node, deletes its
//! bin row and appends the purge record. All of it commits or none does.
//!
//! What it keeps, and why:
//! - each history version's row with its `content_hash`, `summary` and
//!   `name`: the chain hashes them, so clearing them would break every later
//!   entry's verification; the version reads as pruned;
//! - revisions: a node holding one never reaches the bin (ADR-113 E7);
//! - the node's anchors (`kb_node_anchors`): ids and a body hash, no text;
//! - its seed rows, so a later seed release that has the page again writes it
//!   as a new node with the same id (`seed::update`).
//!
//! Attachments need nothing here: ADR-115's sweep derives what a KB references
//! from its node documents and the history content still held, so both going
//! releases them, and the sweep collects them after its grace period.
//!
//! @ai-caution: [data-loss] `kb_bin_purges` is append-only, enforced by
//! triggers: the record of what was destroyed must outlive everything else.

use crate::node_bin::{BinRow, HashOf, PurgeCursor, PurgeOutcome, PurgeRecord};

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_bin_purges (
     seq INTEGER PRIMARY KEY AUTOINCREMENT,
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     title TEXT NOT NULL,
     version TEXT,
     deleted_by TEXT NOT NULL,
     deleted_at INTEGER NOT NULL,
     purged_by TEXT NOT NULL,
     purged_at INTEGER NOT NULL,
     content_sha256 TEXT NOT NULL,
     content_hash_of TEXT NOT NULL
 );
 CREATE INDEX IF NOT EXISTS kb_bin_purges_newest ON kb_bin_purges (kb_id, seq DESC);
 CREATE INDEX IF NOT EXISTS kb_bin_purges_node ON kb_bin_purges (kb_id, node_id);
 CREATE TRIGGER IF NOT EXISTS kb_bin_purges_no_update
     BEFORE UPDATE ON kb_bin_purges
     BEGIN SELECT RAISE(ABORT, 'the purge record is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_bin_purges_no_delete
     BEFORE DELETE ON kb_bin_purges
     BEGIN SELECT RAISE(ABORT, 'the purge record is append-only'); END;";

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

/// Purge `expect`'s node inside the caller's transaction, if `expect` is still
/// its bin row; `doc_name` is the node's document. Writes nothing otherwise.
pub(super) fn purge(
    conn: &sqlite::Connection,
    expect: &BinRow,
    doc_name: &str,
    record: &PurgeRecord,
) -> Result<PurgeOutcome, sqlite::Error> {
    let found = super::bin::rows_for(conn, &expect.kb_id, std::slice::from_ref(&expect.node_id))?;
    match found.first() {
        None => return Ok(PurgeOutcome::NotInBin),
        Some(row) if row != expect => return Ok(PurgeOutcome::Changed),
        Some(_) => {}
    }
    for sql in [
        "DELETE FROM snapshots WHERE doc_name = ?1",
        "DELETE FROM wal WHERE doc_name = ?1",
    ] {
        let mut stmt = conn.prepare(sql)?;
        stmt.bind((1, doc_name))?;
        stmt.next()?;
    }
    super::editor_record::forget(conn, doc_name)?;
    let (kb, node) = (expect.kb_id.as_str(), expect.node_id.as_str());
    for sql in [
        "UPDATE kb_node_history SET content = NULL
         WHERE kb_id = ?1 AND node_id = ?2 AND content IS NOT NULL",
        "DELETE FROM kb_node_history_session WHERE kb_id = ?1 AND node_id = ?2",
        "DELETE FROM kb_bin WHERE kb_id = ?1 AND node_id = ?2",
    ] {
        let mut stmt = conn.prepare(sql)?;
        stmt.bind((1, kb))?;
        stmt.bind((2, node))?;
        stmt.next()?;
    }
    append(conn, record)?;
    Ok(PurgeOutcome::Purged)
}

/// The ids among `node_ids` of KB `kb_id` with a purge record, each with its
/// latest purge time (a seed update may list a purged id again, and that copy
/// may be purged in turn).
pub(super) fn purged(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_ids: &[String],
) -> Result<Vec<(String, u64)>, sqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT MAX(purged_at) FROM kb_bin_purges WHERE kb_id = ?1 AND node_id = ?2")?;
    let mut out = Vec::new();
    for id in node_ids {
        stmt.reset()?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, id.as_str()))?;
        if let sqlite::State::Row = stmt.next()? {
            if let Some(at) = stmt.read::<Option<i64>, _>(0)? {
                out.push((id.clone(), at.max(0) as u64));
            }
        }
    }
    Ok(out)
}

fn append(conn: &sqlite::Connection, r: &PurgeRecord) -> Result<(), sqlite::Error> {
    let mut stmt = conn.prepare(
        "INSERT INTO kb_bin_purges
         (kb_id, node_id, title, version, deleted_by, deleted_at, purged_by, purged_at,
          content_sha256, content_hash_of)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    stmt.bind((1, r.kb_id.as_str()))?;
    stmt.bind((2, r.node_id.as_str()))?;
    stmt.bind((3, r.title.as_str()))?;
    stmt.bind((4, r.version.as_deref()))?;
    stmt.bind((5, r.deleted_by.as_str()))?;
    stmt.bind((6, i64::try_from(r.deleted_at).unwrap_or(i64::MAX)))?;
    stmt.bind((7, r.purged_by.as_str()))?;
    stmt.bind((8, i64::try_from(r.purged_at).unwrap_or(i64::MAX)))?;
    stmt.bind((9, r.content_sha256.as_str()))?;
    stmt.bind((10, r.content_hash_of.as_str()))?;
    stmt.next()?;
    Ok(())
}

/// A page of `kb_id`'s purge records, newest first, after `after`, at most
/// `limit`, each with its cursor.
pub(super) fn page(
    conn: &sqlite::Connection,
    kb_id: &str,
    after: Option<PurgeCursor>,
    limit: u32,
) -> Result<Vec<(PurgeCursor, PurgeRecord)>, sqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT seq, kb_id, node_id, title, version, deleted_by, deleted_at, purged_by,
                purged_at, content_sha256, content_hash_of
         FROM kb_bin_purges
         WHERE kb_id = ?1 AND (?2 IS NULL OR seq < ?2)
         ORDER BY seq DESC LIMIT ?3",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, after.map(|c| i64::try_from(c.0).unwrap_or(i64::MAX))))?;
    stmt.bind((3, i64::from(limit)))?;
    let secs = |v: i64| v.max(0) as u64;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        let of = stmt.read::<String, _>(10)?;
        out.push((
            PurgeCursor(secs(stmt.read::<i64, _>(0)?)),
            PurgeRecord {
                kb_id: stmt.read::<String, _>(1)?,
                node_id: stmt.read::<String, _>(2)?,
                title: stmt.read::<String, _>(3)?,
                version: stmt.read::<Option<String>, _>(4)?,
                deleted_by: stmt.read::<String, _>(5)?,
                deleted_at: secs(stmt.read::<i64, _>(6)?),
                purged_by: stmt.read::<String, _>(7)?,
                purged_at: secs(stmt.read::<i64, _>(8)?),
                content_sha256: stmt.read::<String, _>(9)?,
                // a value no build writes is a fault, never a guess: the
                // record says what its hash is of
                content_hash_of: HashOf::parse(&of).ok_or_else(|| sqlite::Error {
                    code: None,
                    message: Some(format!("purge record: unknown content_hash_of '{of}'")),
                })?,
            },
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::node_bin::{BinChange, HashOf, PurgeRecord};

    fn record(node: &str) -> PurgeRecord {
        PurgeRecord {
            kb_id: "kb".into(),
            node_id: node.into(),
            title: String::new(),
            version: None,
            deleted_by: "SHA256:bob".into(),
            deleted_at: 1,
            purged_by: "SHA256:alice".into(),
            purged_at: 2,
            content_sha256: "00".repeat(32),
            content_hash_of: HashOf::Canonical,
        }
    }

    fn restore(node: &str) -> BinChange {
        BinChange {
            kb_id: "kb".into(),
            binned: vec![],
            restored: vec![node.into()],
        }
    }

    /// An owner's restore judged before a purge of the same node commits
    /// after it: its write finds no row and the purge record, and fails
    /// whole. A restore whose row is merely gone (restored twice) still
    /// passes. Kills: the restore's missing-row check dropped.
    #[test]
    fn a_restore_overtaken_by_a_purge_fails() {
        let b = super::super::SqliteBackend::open_memory().unwrap();
        let conn = b.pool.lock_primary();
        super::append(&conn, &record("b")).unwrap();
        let e = super::super::bin::write(&conn, &restore("b")).unwrap_err();
        assert!(e.to_string().contains("purged"), "{e}");
        assert!(super::super::bin::write(&conn, &restore("c")).is_ok());
    }
}
