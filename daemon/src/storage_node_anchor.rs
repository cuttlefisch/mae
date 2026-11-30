//! SQL for a hosted KB's node anchors: the ids a node's text holds inside it
//! (a seeded file's headline `:ID:`s), each claimed by the node that holds it.
//!
//! Not `kb_anchors`, which is the per-KB content trust anchor (a key).
//!
//! Derived from the node documents, never synced, and never trusted alone: a
//! claim records the sha256 of the body it was read from, and a reader keeps
//! it only while the node's current body has that sha. `kb_node_anchors_derived`
//! records, per node, the WAL high-water its claims were derived at and the
//! rule version, so a refresh re-derives exactly the nodes written since —
//! by this daemon or by an older one that never touched these tables.

use super::StorageError;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_node_anchors (
     kb_id TEXT NOT NULL,
     anchor_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     body_sha TEXT NOT NULL,
     PRIMARY KEY (kb_id, anchor_id, node_id)
 );
 CREATE INDEX IF NOT EXISTS kb_node_anchors_by_node ON kb_node_anchors (kb_id, node_id);
 CREATE TABLE IF NOT EXISTS kb_node_anchors_derived (
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     wal INTEGER NOT NULL,
     rule INTEGER NOT NULL,
     PRIMARY KEY (kb_id, node_id)
 );";

/// Created on every connection of the pool with the other side tables; read
/// and written only through the primary one (they are one database).
pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)
}

/// The WAL high-water of every document named `prefix…`, in one read: what
/// `wal_high_water` answers per document (the larger of its last WAL id and
/// its snapshot's), for a whole KB at once.
pub(super) fn high_waters(
    conn: &sqlite::Connection,
    prefix: &str,
) -> Result<Vec<(String, u64)>, StorageError> {
    // Every name starting with `prefix` sorts in [prefix, prefix + U+10FFFF).
    let upper = format!("{prefix}\u{10FFFF}");
    let mut st = conn.prepare(
        "SELECT doc_name, MAX(w) AS hw FROM ( \
           SELECT doc_name, MAX(id) AS w FROM wal \
             WHERE doc_name >= ?1 AND doc_name < ?2 GROUP BY doc_name \
           UNION ALL SELECT doc_name, wal_id AS w FROM snapshots \
             WHERE doc_name >= ?1 AND doc_name < ?2 \
         ) GROUP BY doc_name",
    )?;
    st.bind((1, prefix))?;
    st.bind((2, upper.as_str()))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = st.next()? {
        out.push((
            st.read::<String, _>("doc_name")?,
            st.read::<i64, _>("hw")? as u64,
        ));
    }
    Ok(out)
}

/// Each node's derivation mark: `node_id -> (wal, rule)`.
pub(super) fn derived(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Vec<(String, u64, i64)>, StorageError> {
    let mut st =
        conn.prepare("SELECT node_id, wal, rule FROM kb_node_anchors_derived WHERE kb_id = ?1")?;
    st.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = st.next()? {
        out.push((
            st.read::<String, _>("node_id")?,
            st.read::<i64, _>("wal")? as u64,
            st.read::<i64, _>("rule")?,
        ));
    }
    Ok(out)
}

/// The claims on `anchor_id` in `kb_id`, as `(node_id, body_sha)`. `None` for
/// the anchor lists every claim of the KB.
pub(super) fn claims(
    conn: &sqlite::Connection,
    kb_id: &str,
    anchor_id: Option<&str>,
) -> Result<Vec<(String, String, String)>, StorageError> {
    let mut st = match anchor_id {
        Some(a) => {
            let mut st = conn.prepare(
                "SELECT anchor_id, node_id, body_sha FROM kb_node_anchors \
                 WHERE kb_id = ?1 AND anchor_id = ?2",
            )?;
            st.bind((2, a))?;
            st
        }
        None => conn
            .prepare("SELECT anchor_id, node_id, body_sha FROM kb_node_anchors WHERE kb_id = ?1")?,
    };
    st.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = st.next()? {
        out.push((
            st.read::<String, _>("anchor_id")?,
            st.read::<String, _>("node_id")?,
            st.read::<String, _>("body_sha")?,
        ));
    }
    Ok(out)
}

/// Replace one node's claims and mark, in one transaction.
pub(super) fn replace(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
    anchors: &[String],
    body_sha: &str,
    wal: u64,
    rule: i64,
) -> Result<(), StorageError> {
    conn.execute("BEGIN IMMEDIATE")?;
    let result = replace_rows(conn, kb_id, node_id, anchors, body_sha, wal, rule);
    super::editor_record::commit_or_rollback(conn, result)
        .map_err(|e| StorageError::Sqlite(format!("kb_node_anchors replace: {e}")))
}

fn replace_rows(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
    anchors: &[String],
    body_sha: &str,
    wal: u64,
    rule: i64,
) -> Result<(), sqlite::Error> {
    // Two refreshes of one node can race; the one that read the older
    // document must not overwrite the newer one's claims and mark.
    let mut st =
        conn.prepare("SELECT wal FROM kb_node_anchors_derived WHERE kb_id = ?1 AND node_id = ?2")?;
    st.bind((1, kb_id))?;
    st.bind((2, node_id))?;
    if let sqlite::State::Row = st.next()? {
        if st.read::<i64, _>("wal")? as u64 > wal {
            return Ok(());
        }
    }
    drop(st);
    delete_node_rows(conn, kb_id, node_id)?;
    let mut st = conn.prepare(
        "INSERT INTO kb_node_anchors (kb_id, anchor_id, node_id, body_sha) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for a in anchors {
        st.reset()?;
        st.bind((1, kb_id))?;
        st.bind((2, a.as_str()))?;
        st.bind((3, node_id))?;
        st.bind((4, body_sha))?;
        st.next()?;
    }
    let mut st = conn.prepare(
        "INSERT INTO kb_node_anchors_derived (kb_id, node_id, wal, rule) VALUES (?1, ?2, ?3, ?4)",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, node_id))?;
    st.bind((3, wal as i64))?;
    st.bind((4, rule))?;
    st.next()?;
    Ok(())
}

fn delete_node_rows(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<(), sqlite::Error> {
    for sql in [
        "DELETE FROM kb_node_anchors WHERE kb_id = ?1 AND node_id = ?2",
        "DELETE FROM kb_node_anchors_derived WHERE kb_id = ?1 AND node_id = ?2",
    ] {
        let mut st = conn.prepare(sql)?;
        st.bind((1, kb_id))?;
        st.bind((2, node_id))?;
        st.next()?;
    }
    Ok(())
}

/// Drop the claims and marks of `nodes` (nodes the KB no longer holds).
pub(super) fn forget(
    conn: &sqlite::Connection,
    kb_id: &str,
    nodes: &[String],
) -> Result<(), StorageError> {
    conn.execute("BEGIN IMMEDIATE")?;
    let result = nodes
        .iter()
        .try_for_each(|n| delete_node_rows(conn, kb_id, n));
    super::editor_record::commit_or_rollback(conn, result)
        .map_err(|e| StorageError::Sqlite(format!("kb_node_anchors forget: {e}")))
}
