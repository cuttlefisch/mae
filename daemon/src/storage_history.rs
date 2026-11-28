//! SQL for node version history (ADR-116 D1): one row per version, in the
//! same database as the WAL and the editor record. Only the record format and
//! its rules live in `mae_sync::kb::history`; this module stores and loads
//! what that module seals.
//!
//! A node's history is written only on its document's shard connection, the
//! one its WAL appends use, so a version cut for an update commits in that
//! update's transaction (see `cut_in_txn`).
//!
//! Like the editor record, history is not touched by `delete_document`: a
//! share or reseal recreates a node's content, and its history must survive.

use mae_sync::kb::history::{
    seal, Draft, Editor, EditorKind, Hash, HistoryEntry, HistoryKey, RestoreRequest, SignedHead,
    Tip, VersionKind,
};
use mae_sync::kb::MaterializedNode;

use super::editor_record;
use super::StorageError;
use crate::doc_editors::EditorsSince;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_node_history (
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     seq INTEGER NOT NULL,
     kind TEXT NOT NULL,
     created_at INTEGER NOT NULL,
     editors TEXT NOT NULL,
     wal_from INTEGER NOT NULL,
     wal_to INTEGER NOT NULL,
     summary TEXT,
     name TEXT,
     restored_from INTEGER,
     request TEXT,
     content BLOB,
     content_hash BLOB NOT NULL,
     prev_hash BLOB NOT NULL,
     entry_hash BLOB NOT NULL,
     PRIMARY KEY (kb_id, node_id, seq)
 );
 CREATE TABLE IF NOT EXISTS kb_history_heads (
     id INTEGER PRIMARY KEY AUTOINCREMENT,
     kb_id TEXT NOT NULL,
     at INTEGER NOT NULL,
     digest BLOB NOT NULL,
     tips TEXT NOT NULL,
     signer BLOB NOT NULL,
     signature BLOB NOT NULL
 );
 CREATE INDEX IF NOT EXISTS idx_history_heads_kb ON kb_history_heads(kb_id, id);
 CREATE TABLE IF NOT EXISTS kb_history_keys (
     kb_id TEXT PRIMARY KEY,
     key BLOB,
     released_at INTEGER
 );
 CREATE TABLE IF NOT EXISTS kb_node_history_session (
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     since_wal INTEGER NOT NULL,
     PRIMARY KEY (kb_id, node_id)
 );";

const COLUMNS: &str = "kb_id, node_id, seq, kind, created_at, editors, wal_from, wal_to, \
     summary, name, restored_from, request, content, content_hash, prev_hash, entry_hash";

/// A version to cut: which node, why, and the content it records (the node
/// as it stands at the cut). The editors and WAL range come from the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub kb_id: String,
    pub node_id: String,
    pub kind: VersionKind,
    pub content: MaterializedNode,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub restored_from: Option<u64>,
    /// Set exactly on a rollback: the member-signed request it carries out
    /// (ADR-116 Amendment 2).
    pub request: Option<RestoreRequest>,
    /// Skip the cut when the content equals the previous version's, even for
    /// a kind that is always written: `kb/history.checkpoint {if_changed}`,
    /// for a client that names a version on every page leave.
    pub if_changed: bool,
}

pub(super) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)?;
    // ADR-116 Amendment 2: a store made before the column existed gains it,
    // NULL on every existing row (none of which is a rollback).
    if !super::seed_record::has_column(conn, "kb_node_history", "request")? {
        // Another open of the same store may add it between the check and
        // here: a column that now exists is the outcome either way.
        if let Err(e) = conn.execute("ALTER TABLE kb_node_history ADD COLUMN request TEXT") {
            if !super::seed_record::has_column(conn, "kb_node_history", "request")? {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// A restore request as the `request` column stores it: its header fields,
/// with the signature and the author's key in hex.
fn request_json(r: &RestoreRequest) -> String {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    serde_json::json!({
        "kb_id": r.op.kb_id, "node_id": r.op.node_id, "seq": r.op.seq,
        "base_seq": r.op.base_seq, "author": r.op.author, "epoch": r.op.epoch,
        "issued_at": r.op.issued_at, "sig": hex(&r.sig),
        "author_pubkey": hex(&r.author_pubkey),
    })
    .to_string()
}

/// The `request` column read back, or `None` if it is not one this build
/// wrote (verification then reports the chain as it stands).
fn request_from_json(s: &str) -> Option<RestoreRequest> {
    let v: serde_json::Value = serde_json::from_str(s).ok()?;
    let unhex = |k: &str| -> Option<Vec<u8>> {
        let t = v[k].as_str()?;
        (0..t.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(t.get(i..i + 2)?, 16).ok())
            .collect()
    };
    let text = |k: &str| v[k].as_str().map(str::to_string);
    Some(RestoreRequest {
        op: mae_sync::rollback_op::RollbackOp {
            kb_id: text("kb_id")?,
            node_id: text("node_id")?,
            seq: v["seq"].as_u64()?,
            base_seq: v["base_seq"].as_u64()?,
            author: text("author")?,
            epoch: v["epoch"].as_u64()?,
            issued_at: v["issued_at"].as_u64()?,
        },
        sig: unhex("sig")?,
        author_pubkey: unhex("author_pubkey")?.try_into().ok()?,
    })
}

/// The node's latest entry, if it has any.
pub(super) fn tail(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<Option<HistoryEntry>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {COLUMNS} FROM kb_node_history WHERE kb_id = ?1 AND node_id = ?2
         ORDER BY seq DESC LIMIT 1"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(read_row(&stmt)?)),
        sqlite::State::Done => Ok(None),
    }
}

/// Whether any version of any node of `kb_id` still holds content (has not
/// been pruned): what a switch to E2E would leave readable.
pub(super) fn holds_content(conn: &sqlite::Connection, kb_id: &str) -> Result<bool, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT 1 FROM kb_node_history WHERE kb_id = ?1 AND content IS NOT NULL LIMIT 1",
    )?;
    stmt.bind((1, kb_id))?;
    Ok(matches!(stmt.next()?, sqlite::State::Row))
}

/// The nodes of `kb_id` that have history, sorted.
pub(super) fn nodes(conn: &sqlite::Connection, kb_id: &str) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT node_id FROM kb_node_history WHERE kb_id = ?1 ORDER BY node_id",
    )?;
    stmt.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(stmt.read::<String, _>(0)?);
    }
    Ok(out)
}

/// Every node's latest version in `kb_id`, as a head names it. One statement,
/// so one consistent snapshot: a version cut concurrently is either wholly in
/// it or not, and a head names tips that all existed together.
pub(super) fn tips(conn: &sqlite::Connection, kb_id: &str) -> Result<Vec<Tip>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT h.node_id, h.seq, h.entry_hash FROM kb_node_history h
         WHERE h.kb_id = ?1 AND h.seq = (SELECT MAX(seq) FROM kb_node_history m
                                         WHERE m.kb_id = h.kb_id AND m.node_id = h.node_id)
         ORDER BY h.node_id",
    )?;
    stmt.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        let entry_hash = stmt
            .read::<Vec<u8>, _>(2)?
            .try_into()
            .map_err(|_| StorageError::Sqlite("history row: bad entry_hash".into()))?;
        out.push(Tip {
            node_id: stmt.read::<String, _>(0)?,
            seq: stmt.read::<i64, _>(1)? as u64,
            entry_hash,
        });
    }
    Ok(out)
}

/// The KBs that have history, sorted.
pub(super) fn kbs(conn: &sqlite::Connection) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare("SELECT DISTINCT kb_id FROM kb_node_history ORDER BY kb_id")?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(stmt.read::<String, _>(0)?);
    }
    Ok(out)
}

/// Append a signed head to the KB's head log (D4). The log is append-only:
/// nothing here updates or deletes a row.
pub(super) fn append_head(conn: &sqlite::Connection, h: &SignedHead) -> Result<(), StorageError> {
    let tips: Vec<(&str, u64, String)> = h
        .tips
        .iter()
        .map(|t| (t.node_id.as_str(), t.seq, hex::encode(t.entry_hash)))
        .collect();
    let mut stmt = conn.prepare(
        "INSERT INTO kb_history_heads (kb_id, at, digest, tips, signer, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    stmt.bind((1, h.kb_id.as_str()))?;
    stmt.bind((2, h.at))?;
    stmt.bind((3, &h.digest[..]))?;
    stmt.bind((
        4,
        serde_json::to_string(&tips).expect("plain data").as_str(),
    ))?;
    stmt.bind((5, &h.signer[..]))?;
    stmt.bind((6, &h.signature[..]))?;
    stmt.next()?;
    Ok(())
}

/// The KB's latest signed head, if any. A row that does not decode is an
/// error, never skipped: a damaged log must not read as "no head".
pub(super) fn latest_head(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Option<SignedHead>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT at, digest, tips, signer, signature FROM kb_history_heads
         WHERE kb_id = ?1 ORDER BY id DESC LIMIT 1",
    )?;
    stmt.bind((1, kb_id))?;
    if stmt.next()? != sqlite::State::Row {
        return Ok(None);
    }
    let bad = |what: &str| StorageError::Sqlite(format!("history head: bad {what}"));
    let fixed = |col: &str| stmt.read::<Vec<u8>, _>(col).map_err(StorageError::from);
    let tips: Vec<(String, u64, String)> =
        serde_json::from_str(&stmt.read::<String, _>("tips")?).map_err(|_| bad("tips"))?;
    let tips = tips
        .into_iter()
        .map(|(node_id, seq, h)| {
            let entry_hash = hex::decode(h)
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| bad("tip hash"))?;
            Ok(Tip {
                node_id,
                seq,
                entry_hash,
            })
        })
        .collect::<Result<Vec<_>, StorageError>>()?;
    Ok(Some(SignedHead {
        kb_id: kb_id.to_string(),
        at: stmt.read::<i64, _>("at")?,
        tips,
        digest: fixed("digest")?.try_into().map_err(|_| bad("digest"))?,
        signer: fixed("signer")?.try_into().map_err(|_| bad("signer"))?,
        signature: fixed("signature")?
            .try_into()
            .map_err(|_| bad("signature"))?,
    }))
}

/// Every entry of the node, in `seq` order.
pub(super) fn list(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<Vec<HistoryEntry>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {COLUMNS} FROM kb_node_history WHERE kb_id = ?1 AND node_id = ?2 ORDER BY seq"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(read_row(&stmt)?);
    }
    Ok(out)
}

/// One version as a listing reports it: its record without the content.
/// `entry.content` is always `None` here; `pruned` says whether the stored row
/// holds content, so a listing never reads a version's content to say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub entry: HistoryEntry,
    pub pruned: bool,
}

/// Up to `limit` of the node's entries with `seq < before` (every entry,
/// without `before`), newest first, without their content. It reads only the
/// rows it returns, through the primary key. A `before` past `i64::MAX`
/// reads as no bound.
pub(super) fn page(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
    before: Option<u64>,
    limit: u32,
) -> Result<Vec<Listed>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT h.kb_id, h.node_id, h.seq, h.kind, h.created_at, h.editors, h.wal_from,
                h.wal_to, h.summary, h.name, h.restored_from, h.request, NULL AS content,
                h.content IS NULL AS pruned, h.content_hash, h.prev_hash, h.entry_hash
         FROM kb_node_history h
         WHERE h.kb_id = ?1 AND h.node_id = ?2 AND h.seq < ?3
         ORDER BY h.seq DESC LIMIT ?4",
    )?;
    let before = before.map_or(i64::MAX, |b| i64::try_from(b).unwrap_or(i64::MAX));
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    stmt.bind((3, before))?;
    stmt.bind((4, i64::from(limit)))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(Listed {
            entry: read_row(&stmt)?,
            pruned: stmt.read::<i64, _>("pruned")? != 0,
        });
    }
    Ok(out)
}

/// The editors of the node's current session: those recorded since its last
/// cut (D2), the WAL point every cut moves the session marker to, whether it
/// wrote a version or found the content unchanged. Without the marker, a cut
/// skipped as unchanged would leave the old session open, and the next
/// handoff back to one of its editors would go unseen.
pub(super) fn session(
    conn: &sqlite::Connection,
    doc_name: &str,
    kb_id: &str,
    node_id: &str,
) -> Result<Vec<(EditorKind, String)>, StorageError> {
    let after = session_since(conn, kb_id, node_id)?;
    Ok(editors_after(conn, doc_name, after)?
        .into_iter()
        .map(|e| (e.kind, e.principal))
        .collect())
}

/// Where the node's current session began: its marker, or 0 for a node never
/// cut.
fn session_since(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<u64, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT since_wal FROM kb_node_history_session WHERE kb_id = ?1 AND node_id = ?2",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(stmt.read::<i64, _>(0)? as u64),
        sqlite::State::Done => Ok(0),
    }
}

fn mark_session(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
    since_wal: u64,
) -> Result<(), sqlite::Error> {
    let mut stmt = conn.prepare(
        "INSERT OR REPLACE INTO kb_node_history_session (kb_id, node_id, since_wal)
         VALUES (?1, ?2, ?3)",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    stmt.bind((3, since_wal as i64))?;
    stmt.next()?;
    Ok(())
}

/// The KB's history key for a cut, made in the cut's own transaction if the KB
/// has none: `INSERT OR IGNORE` under the transaction's write lock, then read
/// back, so concurrent first cuts on different nodes (different shards) all
/// get the one key the first of them made. `None` once the key is released
/// (the KB switched to E2E): the row stays as a marker, so no later cut
/// makes a new key, and the caller skips the cut rather than fail the write.
fn key_for_cut(conn: &sqlite::Connection, kb_id: &str) -> Result<Option<HistoryKey>, StorageError> {
    let mut make =
        conn.prepare("INSERT OR IGNORE INTO kb_history_keys (kb_id, key) VALUES (?1, ?2)")?;
    make.bind((1, kb_id))?;
    make.bind((2, &HistoryKey::generate().as_bytes()[..]))?;
    make.next()?;
    key(conn, kb_id)
}

/// The KB's history key, if it has one that is not released.
pub(super) fn key(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Option<HistoryKey>, StorageError> {
    let mut stmt = conn.prepare("SELECT key FROM kb_history_keys WHERE kb_id = ?1")?;
    stmt.bind((1, kb_id))?;
    if stmt.next()? != sqlite::State::Row {
        return Ok(None);
    }
    match stmt.read::<Option<Vec<u8>>, _>(0)? {
        None => Ok(None),
        Some(bytes) => {
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| StorageError::Sqlite("history key: bad length".into()))?;
            Ok(Some(HistoryKey::from_bytes(bytes)))
        }
    }
}

/// The editors recorded after WAL id `after`. Where the record begins later
/// (`Incomplete`), the editors it does know: an unattributed stretch adds no
/// one, rather than failing the write that cuts the version.
fn editors_after(
    conn: &sqlite::Connection,
    doc_name: &str,
    after: u64,
) -> Result<Vec<Editor>, StorageError> {
    let rows = match editor_record::editors_since_wal(conn, doc_name, after)? {
        EditorsSince::Known(rows) => rows,
        EditorsSince::Incomplete {
            recorded_after_wal_id,
        } => match editor_record::editors_since_wal(conn, doc_name, recorded_after_wal_id)? {
            EditorsSince::Known(rows) => rows,
            _ => Vec::new(),
        },
        EditorsSince::CutoffAhead { .. } => Vec::new(),
    };
    Ok(rows
        .into_iter()
        .map(|r| Editor {
            kind: r.kind,
            principal: r.editor,
        })
        .collect())
}

/// Cut `cp` as the node's next version, inside the caller's transaction, at
/// time `now` (unix seconds). It covers the WAL after the previous version up
/// to the document's current high-water mark (`wal_from` exclusive, `wal_to`
/// inclusive), and the editors recorded there. Either way it starts a new
/// session.
/// Returns `None` without writing when the content equals the previous
/// version's and the cut is not one that is always written (a no-op save adds
/// nothing, D2; a named version or a review freeze is always written, unless
/// it asks `if_changed`), and when the KB's history key is released: an E2E KB is not versioned.
pub(super) fn cut_in_txn(
    conn: &sqlite::Connection,
    doc_name: &str,
    cp: Checkpoint,
    now: i64,
) -> Result<Option<HistoryEntry>, StorageError> {
    let Some(key) = key_for_cut(conn, &cp.kb_id)? else {
        return Ok(None);
    };
    let prev = tail(conn, &cp.kb_id, &cp.node_id)?;
    let wal_from = prev.as_ref().map_or(0, |p| p.wal_to);
    let wal_to = editor_record::high_water(conn, doc_name)?.max(wal_from);
    mark_session(conn, &cp.kb_id, &cp.node_id, wal_to)?;
    if (!cp.kind.always_cut() || cp.if_changed)
        && prev
            .as_ref()
            .is_some_and(|p| p.content_hash == key.content_hash(&cp.content))
    {
        return Ok(None);
    }
    let draft = Draft {
        kind: cp.kind,
        created_at: now,
        editors: editors_after(conn, doc_name, wal_from)?,
        wal_from,
        wal_to,
        summary: cp.summary,
        name: cp.name,
        restored_from: cp.restored_from,
        request: cp.request,
        content: Some(cp.content),
    };
    let entry = seal(&cp.kb_id, &cp.node_id, prev.as_ref(), draft, &key)
        .map_err(|e| StorageError::Sqlite(format!("history: {e}")))?;
    insert(conn, &entry)?;
    Ok(Some(entry))
}

/// A version cut AFTER a write, in the write's transaction, of the node the
/// write leaves: a rollback, carrying its request (ADR-116 Amendment 2). It
/// is cut only while `base_seq` is still the node's latest version, checked
/// before any cut the write makes, and its failure takes the write back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterCut {
    pub checkpoint: Checkpoint,
    pub base_seq: u64,
}

/// Cut the version `by` carries, if any, inside the caller's transaction:
/// the version an update cuts commits with that update (ADR-116 D2). A write
/// that also carries an [`AfterCut`] is refused here first unless its
/// `base_seq` is still the latest version.
pub(super) fn cut_for(
    conn: &sqlite::Connection,
    doc_name: &str,
    by: &crate::doc_editors::EditStamp,
) -> Result<(), StorageError> {
    if let Some(a) = &by.after {
        let latest = tail(conn, &a.checkpoint.kb_id, &a.checkpoint.node_id)?.map_or(0, |e| e.seq);
        if latest != a.base_seq {
            return Err(StorageError::HistoryMoved {
                base_seq: a.base_seq,
                latest,
            });
        }
    }
    let Some(cp) = &by.checkpoint else {
        return Ok(());
    };
    if mae_sync::kb_node_doc_name(&cp.kb_id, &cp.node_id) != doc_name {
        return Err(StorageError::Sqlite(
            "history: a checkpoint names another document".into(),
        ));
    }
    cut_in_txn(conn, doc_name, cp.clone(), (by.at_ms / 1000) as i64)?;
    Ok(())
}

/// Cut the [`AfterCut`] `by` carries, after the write is in the WAL, so the
/// version covers it. A cut that writes nothing (an E2E KB) fails the write.
pub(super) fn cut_after(
    conn: &sqlite::Connection,
    doc_name: &str,
    by: &crate::doc_editors::EditStamp,
) -> Result<(), StorageError> {
    let Some(a) = &by.after else {
        return Ok(());
    };
    let cp = &a.checkpoint;
    if mae_sync::kb_node_doc_name(&cp.kb_id, &cp.node_id) != doc_name {
        return Err(StorageError::Sqlite(
            "history: a checkpoint names another document".into(),
        ));
    }
    match cut_in_txn(conn, doc_name, cp.clone(), (by.at_ms / 1000) as i64)? {
        Some(_) => Ok(()),
        None => Err(StorageError::Sqlite(
            "history: the version a write carries was not cut".into(),
        )),
    }
}

fn insert(conn: &sqlite::Connection, e: &HistoryEntry) -> Result<(), sqlite::Error> {
    let mut stmt = conn.prepare(format!(
        "INSERT INTO kb_node_history ({COLUMNS})
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"
    ))?;
    let editors: Vec<[&str; 2]> = e
        .editors
        .iter()
        .map(|ed| [ed.kind.as_str(), ed.principal.as_str()])
        .collect();
    let opt_text = |v: Option<&str>| v.map_or(sqlite::Value::Null, |s| s.into());
    stmt.bind((1, e.kb_id.as_str()))?;
    stmt.bind((2, e.node_id.as_str()))?;
    stmt.bind((3, e.seq as i64))?;
    stmt.bind((4, e.kind.as_str()))?;
    stmt.bind((5, e.created_at))?;
    stmt.bind((
        6,
        serde_json::to_string(&editors).expect("strings").as_str(),
    ))?;
    stmt.bind((7, e.wal_from as i64))?;
    stmt.bind((8, e.wal_to as i64))?;
    stmt.bind((9, opt_text(e.summary.as_deref())))?;
    stmt.bind((10, opt_text(e.name.as_deref())))?;
    stmt.bind((
        11,
        e.restored_from
            .map_or(sqlite::Value::Null, |s| (s as i64).into()),
    ))?;
    stmt.bind((
        12,
        e.request
            .as_ref()
            .map_or(sqlite::Value::Null, |r| request_json(r).into()),
    ))?;
    stmt.bind((
        13,
        e.content
            .as_ref()
            .map_or(sqlite::Value::Null, |c| c.clone().into()),
    ))?;
    stmt.bind((14, &e.content_hash[..]))?;
    stmt.bind((15, &e.prev_hash[..]))?;
    stmt.bind((16, &e.entry_hash[..]))?;
    stmt.next()?;
    Ok(())
}

/// One row as stored. A value this build cannot read (an unknown kind, a
/// malformed hash) is an error, never a guess; verification then reports the
/// chain as it stands.
fn read_row(stmt: &sqlite::Statement<'_>) -> Result<HistoryEntry, StorageError> {
    let bad = |what: &str| StorageError::Sqlite(format!("history row: bad {what}"));
    let hash = |col: &str| -> Result<Hash, StorageError> {
        stmt.read::<Vec<u8>, _>(col)?
            .try_into()
            .map_err(|_| bad(col))
    };
    let kind_s = stmt.read::<String, _>("kind")?;
    let editors_s = stmt.read::<String, _>("editors")?;
    let pairs: Vec<[String; 2]> = serde_json::from_str(&editors_s).map_err(|_| bad("editors"))?;
    let editors = pairs
        .into_iter()
        .map(|[k, p]| {
            EditorKind::parse(&k)
                .map(|kind| Editor { kind, principal: p })
                .ok_or_else(|| bad("editor kind"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(HistoryEntry {
        kb_id: stmt.read::<String, _>("kb_id")?,
        node_id: stmt.read::<String, _>("node_id")?,
        seq: stmt.read::<i64, _>("seq")? as u64,
        kind: VersionKind::parse(&kind_s).ok_or_else(|| bad("kind"))?,
        created_at: stmt.read::<i64, _>("created_at")?,
        editors,
        wal_from: stmt.read::<i64, _>("wal_from")? as u64,
        wal_to: stmt.read::<i64, _>("wal_to")? as u64,
        summary: stmt.read::<Option<String>, _>("summary")?,
        name: stmt.read::<Option<String>, _>("name")?,
        restored_from: stmt
            .read::<Option<i64>, _>("restored_from")?
            .map(|s| s as u64),
        request: stmt
            .read::<Option<String>, _>("request")?
            .map(|s| request_from_json(&s).ok_or_else(|| bad("request")))
            .transpose()?,
        content: stmt.read::<Option<Vec<u8>>, _>("content")?,
        content_hash: hash("content_hash")?,
        prev_hash: hash("prev_hash")?,
        entry_hash: hash("entry_hash")?,
    })
}
