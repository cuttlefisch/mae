//! SQL for publication review (ADR-113 D1): the per-KB policy, requests,
//! revisions, their frozen sources, document codes and the event chain, in the
//! daemon's `state.db` beside history and the editor record, so the existing
//! backup covers them. Hub-local, never replicated.
//!
//! Every function takes a connection the caller holds inside a transaction
//! (`DocStore::review_write` / `review_read`), so a method's reads and writes
//! are one atomic step. Nothing here decides who may act: that is `methods`.
//!
//! @ai-caution: [append-only] The event log and the frozen sources are never
//! updated or deleted: triggers refuse it, so a bug cannot rewrite the record.
//! They do not stop someone holding the database file (they can drop a
//! trigger); the chain's hashes and the daemon's signature are what show that.

use crate::collab_handler::published_view::Caller;
use mae_sync::encoding::{base64_to_update as b64_decode, update_to_base64 as b64_encode};
use serde_json::Value;

use super::chain::{self, EventBody, Sealed, ZERO_HASH};
use crate::storage::StorageError;
use mae_mcp::identity::Identity;

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS kb_review_policy (
     kb_id TEXT PRIMARY KEY,
     review_enabled INTEGER NOT NULL,
     in_force_on_approval INTEGER NOT NULL,
     required_acts TEXT NOT NULL,
     approval_record TEXT NOT NULL,
     code_prefixes TEXT NOT NULL,
     reviewers TEXT NOT NULL DEFAULT '[]',
     approvers TEXT NOT NULL DEFAULT '[]',
     draft_readers TEXT NOT NULL DEFAULT '[]',
     group_labels TEXT NOT NULL DEFAULT '{}',
     classification_key TEXT,
     classification_required INTEGER NOT NULL DEFAULT 0,
     classification_lowering_acts TEXT NOT NULL DEFAULT '[]',
     vocabulary_node TEXT
 );
 CREATE TABLE IF NOT EXISTS kb_review_requests (
     ord INTEGER PRIMARY KEY AUTOINCREMENT,
     request_id TEXT NOT NULL UNIQUE,
     kb_id TEXT NOT NULL,
     set_name TEXT,
     in_force_on_approval INTEGER NOT NULL,
     reason TEXT NOT NULL,
     requester TEXT NOT NULL,
     requester_kind TEXT NOT NULL,
     created_at INTEGER NOT NULL,
     ended_at INTEGER,
     end_reason TEXT
 );
 CREATE INDEX IF NOT EXISTS idx_review_requests_kb ON kb_review_requests(kb_id, ord);
 CREATE TABLE IF NOT EXISTS kb_review_revisions (
     ord INTEGER PRIMARY KEY AUTOINCREMENT,
     revision_id TEXT NOT NULL UNIQUE,
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     request_id TEXT NOT NULL,
     doc_code TEXT,
     rev_no INTEGER,
     source_sha256 TEXT NOT NULL,
     version TEXT NOT NULL,
     cutoff_wal INTEGER NOT NULL,
     history_seq INTEGER NOT NULL,
     state TEXT NOT NULL,
     doc_type TEXT,
     template_id TEXT,
     template_sha256 TEXT,
     approval_record TEXT NOT NULL,
     replaces TEXT,
     created_by TEXT NOT NULL,
     created_by_kind TEXT NOT NULL,
     created_at INTEGER NOT NULL,
     approved_at INTEGER,
     in_force_since INTEGER,
     ended_at INTEGER,
     marking TEXT
 );
 CREATE INDEX IF NOT EXISTS idx_review_revisions_node ON kb_review_revisions(kb_id, node_id, ord);
 CREATE INDEX IF NOT EXISTS idx_review_revisions_request ON kb_review_revisions(request_id);
 CREATE INDEX IF NOT EXISTS idx_review_revisions_in_force
     ON kb_review_revisions(kb_id, node_id) WHERE state = 'in_force';
 CREATE TABLE IF NOT EXISTS kb_review_sources (
     kb_id TEXT NOT NULL,
     source_sha256 TEXT NOT NULL,
     content BLOB NOT NULL,
     PRIMARY KEY (kb_id, source_sha256)
 );
 CREATE TABLE IF NOT EXISTS kb_review_codes (
     kb_id TEXT NOT NULL,
     prefix TEXT NOT NULL,
     number INTEGER NOT NULL,
     node_id TEXT NOT NULL,
     assigned_seq INTEGER NOT NULL,
     PRIMARY KEY (kb_id, prefix, number)
 );
 CREATE INDEX IF NOT EXISTS idx_review_codes_node ON kb_review_codes(kb_id, node_id, assigned_seq);
 CREATE TABLE IF NOT EXISTS kb_review_events (
     kb_id TEXT NOT NULL,
     seq INTEGER NOT NULL,
     kind TEXT NOT NULL,
     at TEXT NOT NULL,
     actor TEXT NOT NULL,
     payload TEXT NOT NULL,
     prev_hash TEXT NOT NULL,
     entry_hash TEXT NOT NULL,
     sig TEXT NOT NULL,
     member_sig TEXT,
     PRIMARY KEY (kb_id, seq)
 );
 CREATE TABLE IF NOT EXISTS kb_review_acts (
     kb_id TEXT NOT NULL,
     revision_id TEXT NOT NULL,
     act TEXT NOT NULL,
     principal TEXT NOT NULL,
     at INTEGER NOT NULL,
     event_seq INTEGER NOT NULL,
     override_note TEXT
 );
 CREATE INDEX IF NOT EXISTS idx_review_acts_revision ON kb_review_acts(revision_id);
 CREATE TABLE IF NOT EXISTS kb_review_seed_writes (
     kb_id TEXT NOT NULL,
     node_id TEXT NOT NULL,
     wal_id INTEGER NOT NULL,
     author TEXT,
     operator TEXT NOT NULL,
     rev TEXT NOT NULL,
     at INTEGER NOT NULL
 );
 CREATE INDEX IF NOT EXISTS idx_review_seed_writes ON kb_review_seed_writes(kb_id, node_id, wal_id);
 CREATE TRIGGER IF NOT EXISTS kb_review_seed_writes_no_update BEFORE UPDATE ON kb_review_seed_writes
 BEGIN SELECT RAISE(ABORT, 'the seed write log is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_review_seed_writes_no_delete BEFORE DELETE ON kb_review_seed_writes
 BEGIN SELECT RAISE(ABORT, 'the seed write log is append-only'); END;
 CREATE INDEX IF NOT EXISTS idx_review_events_kind ON kb_review_events(kb_id, kind, seq);
 CREATE TRIGGER IF NOT EXISTS kb_review_events_no_update BEFORE UPDATE ON kb_review_events
 BEGIN SELECT RAISE(ABORT, 'the review event log is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_review_events_no_delete BEFORE DELETE ON kb_review_events
 BEGIN SELECT RAISE(ABORT, 'the review event log is append-only'); END;
 CREATE TRIGGER IF NOT EXISTS kb_review_sources_no_update BEFORE UPDATE ON kb_review_sources
 BEGIN SELECT RAISE(ABORT, 'a frozen source is immutable'); END;
 CREATE TRIGGER IF NOT EXISTS kb_review_sources_no_delete BEFORE DELETE ON kb_review_sources
 BEGIN SELECT RAISE(ABORT, 'a frozen source is immutable'); END;";

pub(crate) fn ensure_schema(conn: &sqlite::Connection) -> Result<(), sqlite::Error> {
    conn.execute(SCHEMA)?;
    conn.execute(super::attach_store::SCHEMA)?;
    conn.execute(super::import::SCHEMA)?;
    // PR-6: B7's switch, off on a KB PR-5 left; and the rendered PDF an
    // approval bound (B7), which annulment then refuses.
    if !has_column(conn, "kb_review_policy", "approval_requires_rendered_pdf")? {
        conn.execute(
            "ALTER TABLE kb_review_policy ADD COLUMN approval_requires_rendered_pdf \
             INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // PR-8: E8's switch, off, and the operator's window, on a KB an earlier
    // PR left.
    if !has_column(conn, "kb_review_policy", "approval_requires_mfa")? {
        conn.execute(
            "ALTER TABLE kb_review_policy ADD COLUMN approval_requires_mfa \
             INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // ADR-124 D5: off, on a KB an earlier release left.
    if !has_column(conn, "kb_review_policy", "forbid_self_approval")? {
        conn.execute(
            "ALTER TABLE kb_review_policy ADD COLUMN forbid_self_approval \
             INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !has_column(conn, "kb_review_policy", "reauth_max_age_secs")? {
        conn.execute("ALTER TABLE kb_review_policy ADD COLUMN reauth_max_age_secs INTEGER")?;
    }
    if !has_column(conn, "kb_review_acts", "rendered_pdf_sha256")? {
        conn.execute("ALTER TABLE kb_review_acts ADD COLUMN rendered_pdf_sha256 TEXT")?;
    }
    // PR-5 adds the performer lists to a table PR-4 shipped: an existing
    // database gains the columns, empty (no performer: fail-closed, D3).
    // Amendment 6 adds the draft readers the same way: empty, nobody.
    for col in ["reviewers", "approvers", "draft_readers"] {
        if !has_column(conn, "kb_review_policy", col)? {
            conn.execute(format!(
                "ALTER TABLE kb_review_policy ADD COLUMN {col} TEXT NOT NULL DEFAULT '[]'"
            ))?;
        }
    }
    // A group's display name, shown to members in its id's place.
    if !has_column(conn, "kb_review_policy", "group_labels")? {
        conn.execute(
            "ALTER TABLE kb_review_policy ADD COLUMN group_labels TEXT NOT NULL DEFAULT '{}'",
        )?;
    }
    // Amendment 7: the classification settings, off, on a KB an earlier
    // release left; and each revision's recorded value, none.
    for (column, ddl) in [
        ("classification_key", "TEXT"),
        ("classification_required", "INTEGER NOT NULL DEFAULT 0"),
        ("classification_lowering_acts", "TEXT NOT NULL DEFAULT '[]'"),
        ("vocabulary_node", "TEXT"),
    ] {
        if !has_column(conn, "kb_review_policy", column)? {
            conn.execute(format!(
                "ALTER TABLE kb_review_policy ADD COLUMN {column} {ddl}"
            ))?;
        }
    }
    if !has_column(conn, "kb_review_revisions", "marking")? {
        conn.execute("ALTER TABLE kb_review_revisions ADD COLUMN marking TEXT")?;
    }
    // And a revision ended by a rejection records why, or which member's
    // rejection ended it (E2).
    for col in ["end_note", "ended_with"] {
        if !has_column(conn, "kb_review_revisions", col)? {
            conn.execute(format!(
                "ALTER TABLE kb_review_revisions ADD COLUMN {col} TEXT"
            ))?;
        }
    }
    Ok(())
}

fn has_column(conn: &sqlite::Connection, table: &str, col: &str) -> Result<bool, sqlite::Error> {
    let mut st = conn.prepare(format!("PRAGMA table_info({table})"))?;
    while st.next()? == sqlite::State::Row {
        if st.read::<String, _>("name")? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

fn bad(what: &str) -> StorageError {
    StorageError::Sqlite(format!("review row: bad {what}"))
}

fn opt_text(v: Option<&str>) -> sqlite::Value {
    v.map_or(sqlite::Value::Null, |s| s.into())
}

fn opt_int(v: Option<i64>) -> sqlite::Value {
    v.map_or(sqlite::Value::Null, sqlite::Value::Integer)
}

// ---------------------------------------------------------------- policy

/// Who may perform an act (D3, Amendment 3): an IdP group, matched against
/// the caller's sign-in groups, or a named member by fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Performer {
    Group(String),
    Member(String),
}

impl Performer {
    /// `{"group": name}` or `{"member": fingerprint}`, as the wire carries it.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Performer::Group(g) => serde_json::json!({ "group": g }),
            Performer::Member(m) => serde_json::json!({ "member": m }),
        }
    }

    /// The inverse of [`Performer::to_json`]: an object with exactly one of
    /// the two keys, a non-empty string. `None` for anything else.
    pub fn from_json(v: &serde_json::Value) -> Option<Performer> {
        let o = v.as_object().filter(|o| o.len() == 1)?;
        let (k, v) = o.iter().next()?;
        let s = v.as_str().filter(|s| !s.trim().is_empty())?.to_string();
        match k.as_str() {
            "group" => Some(Performer::Group(s)),
            "member" => Some(Performer::Member(s)),
            _ => None,
        }
    }
}

fn performers_json(list: &[Performer]) -> String {
    serde_json::to_string(&list.iter().map(Performer::to_json).collect::<Vec<_>>())
        .expect("json values")
}

fn performers_from(text: &str) -> Option<Vec<Performer>> {
    let v: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    v.iter().map(Performer::from_json).collect()
}

/// A KB's review policy (D3, E3, E9). The fields later PRs add (second
/// factor, retention) are not stored until they are built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub review_enabled: bool,
    pub in_force_on_approval: bool,
    pub required_acts: Vec<String>,
    pub approval_record: String,
    pub code_prefixes: Vec<String>,
    /// Who may perform `reviewed` (D3). Empty: nobody (fail-closed).
    pub reviewers: Vec<Performer>,
    /// Who may approve, put into force, derogate and withdraw an approval
    /// (D3, C2). Empty: nobody (fail-closed).
    pub approvers: Vec<Performer>,
    /// Amendment 6: who reads this KB's drafts below the editor role; since
    /// Amendment 9, the working copy of its unserved nodes only.
    /// A directory group (G2), or on a personal KB a member bound as a
    /// person. Empty: nobody.
    pub draft_readers: Vec<Performer>,
    /// A display name per group id: what a member who is not the owner sees
    /// in the id's place (`kb/review.policy`). Display only: no gate reads it.
    pub group_labels: std::collections::BTreeMap<String, String>,
    /// B7: `approve` must carry the revision's current rendered PDF's hash.
    pub approval_requires_rendered_pdf: bool,
    /// B7, C4, E8 (PR-8): every controlled and administrative act needs a
    /// recent second factor.
    pub approval_requires_mfa: bool,
    /// ADR-124 D5: a hard rule over the soft block. An author, or a revision
    /// whose authors are unknown, is refused `author_cannot_approve` whatever
    /// the call acknowledges. Read live at the act, like the other switches.
    pub forbid_self_approval: bool,
    /// E8: this KB's window, seconds; `None` is the operator's. Never longer
    /// than the operator's, never under 60.
    pub reauth_max_age_secs: Option<u64>,
    /// Amendment 7, K1: the node property holding the classification value,
    /// lower case. `None`: classification is off.
    pub classification_key: Option<String>,
    /// K2: a node with no value is refused `classification_missing`.
    pub classification_required: bool,
    /// K4: the acts a lowering adds to `required_acts`. Empty by default.
    pub classification_lowering_acts: Vec<String>,
    /// C11 and K3: the vocabulary node, whose approved revision declares the
    /// permitted values (`<KEY>_ALL`). `None`: no list, so no value passes.
    pub vocabulary_node: Option<String>,
}

impl Policy {
    /// Amendment 6 G1, as Amendment 9 D2 narrows it: `caller` is on this KB's
    /// draft-read list, by name or by a group its sign-in holds, so it reads
    /// the working copy of the KB's unserved nodes. No principal, no grant: a
    /// group alone names nobody.
    pub(crate) fn reads_drafts(&self, caller: Caller<'_>) -> bool {
        let Some(p) = caller.principal else {
            return false;
        };
        self.draft_readers.iter().any(|x| match x {
            Performer::Member(m) => m == p,
            Performer::Group(g) => caller.groups.iter().any(|h| h == g),
        })
    }
}

impl Default for Policy {
    /// Review off (D3: what a personal KB wants), one `approved` act, the
    /// in-system act as the record of approval (B7), no code prefixes.
    fn default() -> Self {
        Policy {
            review_enabled: false,
            in_force_on_approval: false,
            required_acts: vec!["approved".into()],
            approval_record: "act".into(),
            code_prefixes: Vec::new(),
            reviewers: Vec::new(),
            approvers: Vec::new(),
            draft_readers: Vec::new(),
            group_labels: std::collections::BTreeMap::new(),
            approval_requires_rendered_pdf: false,
            approval_requires_mfa: false,
            forbid_self_approval: false,
            reauth_max_age_secs: None,
            classification_key: None,
            classification_required: false,
            classification_lowering_acts: Vec::new(),
            vocabulary_node: None,
        }
    }
}

pub(crate) fn policy(conn: &sqlite::Connection, kb_id: &str) -> Result<Policy, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT review_enabled, in_force_on_approval, required_acts, approval_record,
                code_prefixes, reviewers, approvers, draft_readers,
                approval_requires_rendered_pdf, approval_requires_mfa, reauth_max_age_secs,
                group_labels, forbid_self_approval, classification_key,
                classification_required, classification_lowering_acts, vocabulary_node
         FROM kb_review_policy WHERE kb_id = ?1",
    )?;
    stmt.bind((1, kb_id))?;
    if stmt.next()? != sqlite::State::Row {
        return Ok(Policy::default());
    }
    let list = |col: &str| -> Result<Vec<String>, StorageError> {
        serde_json::from_str(&stmt.read::<String, _>(col)?).map_err(|_| bad(col))
    };
    Ok(Policy {
        review_enabled: stmt.read::<i64, _>("review_enabled")? != 0,
        in_force_on_approval: stmt.read::<i64, _>("in_force_on_approval")? != 0,
        required_acts: list("required_acts")?,
        approval_record: stmt.read::<String, _>("approval_record")?,
        code_prefixes: list("code_prefixes")?,
        reviewers: performers_from(&stmt.read::<String, _>("reviewers")?)
            .ok_or_else(|| bad("reviewers"))?,
        approvers: performers_from(&stmt.read::<String, _>("approvers")?)
            .ok_or_else(|| bad("approvers"))?,
        draft_readers: performers_from(&stmt.read::<String, _>("draft_readers")?)
            .ok_or_else(|| bad("draft_readers"))?,
        group_labels: serde_json::from_str(&stmt.read::<String, _>("group_labels")?)
            .map_err(|_| bad("group_labels"))?,
        approval_requires_rendered_pdf: stmt.read::<i64, _>("approval_requires_rendered_pdf")? != 0,
        approval_requires_mfa: stmt.read::<i64, _>("approval_requires_mfa")? != 0,
        forbid_self_approval: stmt.read::<i64, _>("forbid_self_approval")? != 0,
        reauth_max_age_secs: stmt
            .read::<Option<i64>, _>("reauth_max_age_secs")?
            .map(|w| u64::try_from(w).map_err(|_| bad("reauth_max_age_secs")))
            .transpose()?,
        classification_key: stmt.read::<Option<String>, _>("classification_key")?,
        classification_required: stmt.read::<i64, _>("classification_required")? != 0,
        classification_lowering_acts: list("classification_lowering_acts")?,
        vocabulary_node: stmt.read::<Option<String>, _>("vocabulary_node")?,
    })
}

pub(crate) fn put_policy(
    conn: &sqlite::Connection,
    kb_id: &str,
    p: &Policy,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "INSERT OR REPLACE INTO kb_review_policy
         (kb_id, review_enabled, in_force_on_approval, required_acts, approval_record, code_prefixes,
          reviewers, approvers, approval_requires_rendered_pdf, approval_requires_mfa,
          reauth_max_age_secs, draft_readers, group_labels, forbid_self_approval,
          classification_key, classification_required, classification_lowering_acts,
          vocabulary_node)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18)",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, i64::from(p.review_enabled)))?;
    stmt.bind((3, i64::from(p.in_force_on_approval)))?;
    stmt.bind((
        4,
        serde_json::to_string(&p.required_acts)
            .expect("strings")
            .as_str(),
    ))?;
    stmt.bind((5, p.approval_record.as_str()))?;
    stmt.bind((
        6,
        serde_json::to_string(&p.code_prefixes)
            .expect("strings")
            .as_str(),
    ))?;
    stmt.bind((7, performers_json(&p.reviewers).as_str()))?;
    stmt.bind((8, performers_json(&p.approvers).as_str()))?;
    stmt.bind((9, i64::from(p.approval_requires_rendered_pdf)))?;
    stmt.bind((10, i64::from(p.approval_requires_mfa)))?;
    let window = p
        .reauth_max_age_secs
        .map(|w| i64::try_from(w).unwrap_or(i64::MAX));
    stmt.bind((11, window))?;
    stmt.bind((12, performers_json(&p.draft_readers).as_str()))?;
    stmt.bind((
        13,
        serde_json::to_string(&p.group_labels)
            .expect("strings")
            .as_str(),
    ))?;
    stmt.bind((14, i64::from(p.forbid_self_approval)))?;
    stmt.bind((15, opt_text(p.classification_key.as_deref())))?;
    stmt.bind((16, i64::from(p.classification_required)))?;
    stmt.bind((
        17,
        serde_json::to_string(&p.classification_lowering_acts)
            .expect("strings")
            .as_str(),
    ))?;
    stmt.bind((18, opt_text(p.vocabulary_node.as_deref())))?;
    stmt.next()?;
    Ok(())
}

// ---------------------------------------------------------------- revisions

/// One revision row (D2, PR-4's data list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub revision_id: String,
    pub kb_id: String,
    pub node_id: String,
    pub request_id: String,
    pub doc_code: Option<String>,
    pub rev_no: Option<i64>,
    pub source_sha256: String,
    pub version: String,
    /// A2: the document's WAL high-water mark read with the frozen content.
    pub cutoff_wal: u64,
    /// O8: the ADR-116 `review_freeze` version cut at the freeze.
    pub history_seq: u64,
    pub state: String,
    /// C1 and C7, filled by later PRs; part of the row from the start.
    pub doc_type: Option<String>,
    pub template_id: Option<String>,
    pub template_sha256: Option<String>,
    /// E3: what counts as the record of approval for this revision: the
    /// KB's policy when it was requested, stamped at the freeze, and re-stamped
    /// at approval (PR-5).
    ///
    /// @ai-caution: [review] Never read from the live policy in its place: a
    /// later `set_policy` would then rewrite what an existing revision says
    /// its record of approval is. Hence NOT NULL, stamped in the request's
    /// transaction.
    pub approval_record: String,
    pub replaces: Option<String>,
    pub created_by: String,
    pub created_by_kind: String,
    /// Unix milliseconds, daemon clock.
    pub created_at: i64,
    pub approved_at: Option<i64>,
    pub in_force_since: Option<i64>,
    pub ended_at: Option<i64>,
}

const REV_COLUMNS: &str = "revision_id, kb_id, node_id, request_id, doc_code, rev_no, \
     source_sha256, version, cutoff_wal, history_seq, state, doc_type, template_id, \
     template_sha256, approval_record, replaces, created_by, created_by_kind, created_at, \
     approved_at, in_force_since, ended_at";

fn read_revision(stmt: &sqlite::Statement<'_>) -> Result<Revision, StorageError> {
    let s = |c: &str| stmt.read::<String, _>(c).map_err(StorageError::from);
    let os = |c: &str| {
        stmt.read::<Option<String>, _>(c)
            .map_err(StorageError::from)
    };
    let oi = |c: &str| stmt.read::<Option<i64>, _>(c).map_err(StorageError::from);
    let u = |c: &str| -> Result<u64, StorageError> {
        u64::try_from(stmt.read::<i64, _>(c)?).map_err(|_| bad(c))
    };
    Ok(Revision {
        revision_id: s("revision_id")?,
        kb_id: s("kb_id")?,
        node_id: s("node_id")?,
        request_id: s("request_id")?,
        doc_code: os("doc_code")?,
        rev_no: oi("rev_no")?,
        source_sha256: s("source_sha256")?,
        version: s("version")?,
        cutoff_wal: u("cutoff_wal")?,
        history_seq: u("history_seq")?,
        state: s("state")?,
        doc_type: os("doc_type")?,
        template_id: os("template_id")?,
        template_sha256: os("template_sha256")?,
        approval_record: s("approval_record")?,
        replaces: os("replaces")?,
        created_by: s("created_by")?,
        created_by_kind: s("created_by_kind")?,
        created_at: stmt.read::<i64, _>("created_at")?,
        approved_at: oi("approved_at")?,
        in_force_since: oi("in_force_since")?,
        ended_at: oi("ended_at")?,
    })
}

pub(crate) fn insert_revision(conn: &sqlite::Connection, r: &Revision) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(format!(
        "INSERT INTO kb_review_revisions ({REV_COLUMNS})
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22)"
    ))?;
    let values: [sqlite::Value; 22] = [
        r.revision_id.as_str().into(),
        r.kb_id.as_str().into(),
        r.node_id.as_str().into(),
        r.request_id.as_str().into(),
        opt_text(r.doc_code.as_deref()),
        opt_int(r.rev_no),
        r.source_sha256.as_str().into(),
        r.version.as_str().into(),
        sqlite::Value::Integer(r.cutoff_wal as i64),
        sqlite::Value::Integer(r.history_seq as i64),
        r.state.as_str().into(),
        opt_text(r.doc_type.as_deref()),
        opt_text(r.template_id.as_deref()),
        opt_text(r.template_sha256.as_deref()),
        r.approval_record.as_str().into(),
        opt_text(r.replaces.as_deref()),
        r.created_by.as_str().into(),
        r.created_by_kind.as_str().into(),
        sqlite::Value::Integer(r.created_at),
        opt_int(r.approved_at),
        opt_int(r.in_force_since),
        opt_int(r.ended_at),
    ];
    for (i, v) in values.into_iter().enumerate() {
        stmt.bind((i + 1, v))?;
    }
    stmt.next()?;
    Ok(())
}

/// A node's revisions in the order they were made.
pub(crate) fn node_revisions(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<Vec<Revision>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {REV_COLUMNS} FROM kb_review_revisions WHERE kb_id = ?1 AND node_id = ?2 ORDER BY ord"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    collect(&mut stmt)
}

/// The in-force revisions of `kb_id` whose node id is after `after` in byte
/// order, at most `limit`, by node id (D5's published view, paged).
pub(crate) fn in_force_after(
    conn: &sqlite::Connection,
    kb_id: &str,
    after: &str,
    limit: usize,
) -> Result<Vec<Revision>, StorageError> {
    let states = served_states_sql();
    let mut stmt = conn.prepare(format!(
        "SELECT {REV_COLUMNS} FROM kb_review_revisions
         WHERE kb_id = ?1 AND state IN ({states}) AND node_id > ?2
         ORDER BY node_id LIMIT ?3"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, after))?;
    stmt.bind((3, i64::try_from(limit).unwrap_or(i64::MAX)))?;
    collect(&mut stmt)
}

/// How many of `kb_id`'s nodes have an in-force revision: the published
/// view's size, which counts nothing still in review. Distinct nodes, as the
/// published scan pages by node id.
pub(crate) fn in_force_count(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<usize, StorageError> {
    let states = served_states_sql();
    let mut stmt = conn.prepare(format!(
        "SELECT COUNT(DISTINCT node_id) FROM kb_review_revisions \
         WHERE kb_id = ?1 AND state IN ({states})"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.next()?;
    Ok(usize::try_from(stmt.read::<i64, _>(0)?).unwrap_or(0))
}

/// [`super::SERVED_STATES`] as the list of an SQL `IN`.
fn served_states_sql() -> String {
    super::SERVED_STATES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The nodes of `kb_id` holding a revision in a served state (Amendment 9
/// D1): every node a draft reader reads as published only.
pub(crate) fn served_nodes(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<std::collections::BTreeSet<String>, StorageError> {
    let states = served_states_sql();
    let mut stmt = conn.prepare(format!(
        "SELECT DISTINCT node_id FROM kb_review_revisions WHERE kb_id = ?1 AND state IN ({states})"
    ))?;
    stmt.bind((1, kb_id))?;
    let mut out = std::collections::BTreeSet::new();
    while let sqlite::State::Row = stmt.next()? {
        out.insert(stmt.read::<String, _>(0)?);
    }
    Ok(out)
}

/// Whether `node_id` of `kb_id` holds a revision in a served state.
pub(crate) fn node_served(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<bool, StorageError> {
    Ok(!node_revisions_in(conn, kb_id, node_id, super::SERVED_STATES)?.is_empty())
}

/// A request's member revisions, in request order.
pub(crate) fn request_revisions(
    conn: &sqlite::Connection,
    request_id: &str,
) -> Result<Vec<Revision>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {REV_COLUMNS} FROM kb_review_revisions WHERE request_id = ?1 ORDER BY ord"
    ))?;
    stmt.bind((1, request_id))?;
    collect(&mut stmt)
}

/// One revision of `kb_id`, by id. Another KB's revision is `None`.
pub(crate) fn revision(
    conn: &sqlite::Connection,
    kb_id: &str,
    revision_id: &str,
) -> Result<Option<Revision>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {REV_COLUMNS} FROM kb_review_revisions WHERE kb_id = ?1 AND revision_id = ?2"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, revision_id))?;
    Ok(collect(&mut stmt)?.into_iter().next())
}

fn collect(stmt: &mut sqlite::Statement<'_>) -> Result<Vec<Revision>, StorageError> {
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(read_revision(stmt)?);
    }
    Ok(out)
}

/// Every blob a revision of `kb_id` that was once in force references
/// (ADR-113 Amendment 5): its own attachments (a rendered or signed PDF), and
/// its frozen source's attachment map. What a reader of a review-enabled KB
/// may download. Decodes every published source: callers cache it
/// (`published::reader_may_fetch_blob`).
pub(crate) fn published_blobs(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<std::collections::BTreeSet<String>, StorageError> {
    let published = "('in_force', 'superseded', 'derogated')";
    let mut out = std::collections::BTreeSet::new();
    let mut st = conn.prepare(format!(
        "SELECT a.sha256 FROM kb_review_attachments a JOIN kb_review_revisions r
           ON r.revision_id = a.revision_id
         WHERE a.kb_id = ?1 AND r.state IN {published}"
    ))?;
    st.bind((1, kb_id))?;
    while st.next()? == sqlite::State::Row {
        out.insert(st.read::<String, _>(0)?);
    }
    let mut st = conn.prepare(format!(
        "SELECT DISTINCT source_sha256 FROM kb_review_revisions
         WHERE kb_id = ?1 AND state IN {published}"
    ))?;
    st.bind((1, kb_id))?;
    let mut sources = Vec::new();
    while st.next()? == sqlite::State::Row {
        sources.push(st.read::<String, _>(0)?);
    }
    for src in sources {
        let Some(bytes) = source(conn, kb_id, &src)? else {
            continue;
        };
        if let Ok(node) = mae_sync::kb::history::decode_content(&bytes) {
            out.extend(node.attachments.values().map(|a| a.sha256.clone()));
        }
    }
    Ok(out)
}

/// The nodes outside `served` with a revision that references blob `sha`, in
/// its frozen source or attached to it, whatever the revision's state.
pub(crate) fn revision_blob_holders(
    conn: &sqlite::Connection,
    kb_id: &str,
    sha: &str,
    served: &std::collections::BTreeSet<String>,
) -> Result<std::collections::BTreeSet<String>, StorageError> {
    let mut out = std::collections::BTreeSet::new();
    let mut st = conn.prepare(
        "SELECT r.node_id FROM kb_review_attachments a JOIN kb_review_revisions r
           ON r.revision_id = a.revision_id
         WHERE a.kb_id = ?1 AND r.kb_id = ?1 AND a.sha256 = ?2",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, sha))?;
    while st.next()? == sqlite::State::Row {
        out.insert(st.read::<String, _>(0)?);
    }
    out.retain(|node| !served.contains(node));
    let mut st =
        conn.prepare("SELECT node_id, source_sha256 FROM kb_review_revisions WHERE kb_id = ?1")?;
    st.bind((1, kb_id))?;
    let mut sources = Vec::new();
    while st.next()? == sqlite::State::Row {
        sources.push((st.read::<String, _>(0)?, st.read::<String, _>(1)?));
    }
    for (node, src) in sources {
        if served.contains(&node) || out.contains(&node) {
            continue;
        }
        let Some(bytes) = source(conn, kb_id, &src)? else {
            continue;
        };
        if mae_sync::kb::history::decode_content(&bytes)
            .is_ok_and(|n| n.attachments.values().any(|a| a.sha256 == sha))
        {
            out.insert(node);
        }
    }
    Ok(out)
}

/// Every revision of `kb_id` whose node is `node_id` and whose state is one
/// of `states`, oldest first.
pub(crate) fn node_revisions_in(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
    states: &[&str],
) -> Result<Vec<Revision>, StorageError> {
    Ok(node_revisions(conn, kb_id, node_id)?
        .into_iter()
        .filter(|r| states.contains(&r.state.as_str()))
        .collect())
}

/// Set every revision of a request to `state`, ending it at `at`.
pub(crate) fn end_request_revisions(
    conn: &sqlite::Connection,
    request_id: &str,
    state: &str,
    at: i64,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "UPDATE kb_review_revisions SET state = ?1, ended_at = ?2 WHERE request_id = ?3",
    )?;
    stmt.bind((1, state))?;
    stmt.bind((2, at))?;
    stmt.bind((3, request_id))?;
    stmt.next()?;
    Ok(())
}

// ---------------------------------------------------------------- sources

/// Store a frozen source under its sha256, once per KB (content-addressed).
pub(crate) fn put_source(
    conn: &sqlite::Connection,
    kb_id: &str,
    sha256: &str,
    content: &[u8],
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "INSERT OR IGNORE INTO kb_review_sources (kb_id, source_sha256, content) VALUES (?1, ?2, ?3)",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, sha256))?;
    stmt.bind((3, content))?;
    stmt.next()?;
    Ok(())
}

pub(crate) fn source(
    conn: &sqlite::Connection,
    kb_id: &str,
    sha256: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let mut stmt = conn
        .prepare("SELECT content FROM kb_review_sources WHERE kb_id = ?1 AND source_sha256 = ?2")?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, sha256))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(stmt.read::<Vec<u8>, _>(0)?)),
        sqlite::State::Done => Ok(None),
    }
}

/// Every frozen source `kb_id` holds, as `(sha256, content)`: the sweep's
/// revision holders, whatever their revisions' states.
pub(crate) fn sources(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
    let mut stmt = conn
        .prepare("SELECT source_sha256, content FROM kb_review_sources WHERE kb_id = ?1 ORDER BY source_sha256")?;
    stmt.bind((1, kb_id))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push((stmt.read::<String, _>(0)?, stmt.read::<Vec<u8>, _>(1)?));
    }
    Ok(out)
}

/// Whether `kb_id` holds any revision, in any state.
pub(crate) fn has_revisions(conn: &sqlite::Connection, kb_id: &str) -> Result<bool, StorageError> {
    let mut stmt = conn.prepare("SELECT 1 FROM kb_review_revisions WHERE kb_id = ?1 LIMIT 1")?;
    stmt.bind((1, kb_id))?;
    Ok(stmt.next()? == sqlite::State::Row)
}

/// Whether `kb_id` holds a revision in one of `states`.
pub(crate) fn has_revision_in(
    conn: &sqlite::Connection,
    kb_id: &str,
    states: &[&str],
) -> Result<bool, StorageError> {
    if states.is_empty() {
        return Ok(false);
    }
    let marks: Vec<String> = (0..states.len()).map(|i| format!("?{}", i + 2)).collect();
    let mut stmt = conn.prepare(format!(
        "SELECT 1 FROM kb_review_revisions WHERE kb_id = ?1 AND state IN ({}) LIMIT 1",
        marks.join(", ")
    ))?;
    stmt.bind((1, kb_id))?;
    for (i, st) in states.iter().enumerate() {
        stmt.bind((i + 2, *st))?;
    }
    Ok(stmt.next()? == sqlite::State::Row)
}

/// Which of `node_ids` hold a revision of `kb_id`, in any state (E7).
pub(crate) fn nodes_with_revisions(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_ids: &[String],
) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn
        .prepare("SELECT 1 FROM kb_review_revisions WHERE kb_id = ?1 AND node_id = ?2 LIMIT 1")?;
    let mut out = Vec::new();
    for n in node_ids {
        stmt.reset()?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, n.as_str()))?;
        if stmt.next()? == sqlite::State::Row {
            out.push(n.clone());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- requests

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub ord: i64,
    pub request_id: String,
    pub kb_id: String,
    pub set_name: Option<String>,
    pub in_force_on_approval: bool,
    pub reason: String,
    pub requester: String,
    pub requester_kind: String,
    pub created_at: i64,
    pub ended_at: Option<i64>,
    pub end_reason: Option<String>,
}

const REQ_COLUMNS: &str = "ord, request_id, kb_id, set_name, in_force_on_approval, reason, \
     requester, requester_kind, created_at, ended_at, end_reason";

fn read_request(stmt: &sqlite::Statement<'_>) -> Result<Request, StorageError> {
    Ok(Request {
        ord: stmt.read::<i64, _>("ord")?,
        request_id: stmt.read::<String, _>("request_id")?,
        kb_id: stmt.read::<String, _>("kb_id")?,
        set_name: stmt.read::<Option<String>, _>("set_name")?,
        in_force_on_approval: stmt.read::<i64, _>("in_force_on_approval")? != 0,
        reason: stmt.read::<String, _>("reason")?,
        requester: stmt.read::<String, _>("requester")?,
        requester_kind: stmt.read::<String, _>("requester_kind")?,
        created_at: stmt.read::<i64, _>("created_at")?,
        ended_at: stmt.read::<Option<i64>, _>("ended_at")?,
        end_reason: stmt.read::<Option<String>, _>("end_reason")?,
    })
}

/// Insert a request; `r.ord` is ignored (the table assigns it).
pub(crate) fn insert_request(conn: &sqlite::Connection, r: &Request) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "INSERT INTO kb_review_requests (request_id, kb_id, set_name, in_force_on_approval,
             reason, requester, requester_kind, created_at, ended_at, end_reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL)",
    )?;
    stmt.bind((1, r.request_id.as_str()))?;
    stmt.bind((2, r.kb_id.as_str()))?;
    stmt.bind((3, opt_text(r.set_name.as_deref())))?;
    stmt.bind((4, i64::from(r.in_force_on_approval)))?;
    stmt.bind((5, r.reason.as_str()))?;
    stmt.bind((6, r.requester.as_str()))?;
    stmt.bind((7, r.requester_kind.as_str()))?;
    stmt.bind((8, r.created_at))?;
    stmt.next()?;
    Ok(())
}

/// One request of `kb_id`, by id. Another KB's request is `None`.
pub(crate) fn request(
    conn: &sqlite::Connection,
    kb_id: &str,
    request_id: &str,
) -> Result<Option<Request>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {REQ_COLUMNS} FROM kb_review_requests WHERE kb_id = ?1 AND request_id = ?2"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, request_id))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(read_request(&stmt)?)),
        sqlite::State::Done => Ok(None),
    }
}

/// Whether `ord` is a request of `kb_id` (a cursor this KB issued).
pub(crate) fn request_ord_exists(
    conn: &sqlite::Connection,
    kb_id: &str,
    ord: i64,
) -> Result<bool, StorageError> {
    let mut stmt =
        conn.prepare("SELECT 1 FROM kb_review_requests WHERE kb_id = ?1 AND ord = ?2")?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, ord))?;
    Ok(stmt.next()? == sqlite::State::Row)
}

/// Up to `limit` open requests of `kb_id` after `after` (ord), oldest first.
/// Open: not ended, and some member still in review or approved. The second
/// test covers a request whose set entered force before entering force ended
/// it (#1118 review gap), with no migration of those rows.
pub(crate) fn open_requests(
    conn: &sqlite::Connection,
    kb_id: &str,
    after: i64,
    limit: usize,
) -> Result<Vec<Request>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {REQ_COLUMNS} FROM kb_review_requests
         WHERE kb_id = ?1 AND ended_at IS NULL AND ord > ?2
           AND EXISTS (SELECT 1 FROM kb_review_revisions r
                       WHERE r.request_id = kb_review_requests.request_id
                         AND r.state IN ('in_review', 'approved'))
         ORDER BY ord LIMIT ?3"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, after))?;
    stmt.bind((3, limit as i64))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(read_request(&stmt)?);
    }
    Ok(out)
}

/// Who put each request's set in force, by request id, from the chain's
/// `enter_into_force` events (C2: the chain is the record of who published),
/// the first event per request. One pass over those events by
/// `idx_review_events_kind`; a row that does not parse is skipped, never fatal.
pub(crate) fn force_principals(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<std::collections::HashMap<String, String>, StorageError> {
    let mut st = conn.prepare(
        "SELECT actor, payload FROM kb_review_events
         WHERE kb_id = ?1 AND kind = 'enter_into_force' ORDER BY seq",
    )?;
    st.bind((1, kb_id))?;
    let mut out = std::collections::HashMap::new();
    while st.next()? == sqlite::State::Row {
        let json = |c: &str| -> Result<Value, StorageError> {
            Ok(serde_json::from_str(&st.read::<String, _>(c)?).unwrap_or(Value::Null))
        };
        let (actor, payload) = (json("actor")?, json("payload")?);
        if let (Some(rq), Some(p)) = (payload["request_id"].as_str(), actor["principal"].as_str()) {
            out.entry(rq.to_string()).or_insert_with(|| p.to_string());
        }
    }
    Ok(out)
}

pub(crate) fn end_request(
    conn: &sqlite::Connection,
    request_id: &str,
    at: i64,
    reason: &str,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "UPDATE kb_review_requests SET ended_at = ?1, end_reason = ?2 WHERE request_id = ?3",
    )?;
    stmt.bind((1, at))?;
    stmt.bind((2, reason))?;
    stmt.bind((3, request_id))?;
    stmt.next()?;
    Ok(())
}

// ---------------------------------------------------------------- codes

/// The node holding `(prefix, number)` in `kb_id`, if any.
pub(crate) fn code_holder(
    conn: &sqlite::Connection,
    kb_id: &str,
    prefix: &str,
    number: i64,
) -> Result<Option<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT node_id FROM kb_review_codes WHERE kb_id = ?1 AND prefix = ?2 AND number = ?3",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, prefix))?;
    stmt.bind((3, number))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(stmt.read::<String, _>(0)?)),
        sqlite::State::Done => Ok(None),
    }
}

/// The node's current code: the one assigned to it last.
pub(crate) fn node_code(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<Option<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT prefix, number FROM kb_review_codes WHERE kb_id = ?1 AND node_id = ?2
         ORDER BY assigned_seq DESC LIMIT 1",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, node_id))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(format!(
            "{}-{}",
            stmt.read::<String, _>(0)?,
            stmt.read::<i64, _>(1)?
        ))),
        sqlite::State::Done => Ok(None),
    }
}

/// Assign `(prefix, number)` to `node_id`, at the event `seq` that records it.
/// A code once assigned is never freed: a number names one document for good.
/// Assigning the node the number it already holds again moves it back to
/// being the node's current code.
pub(crate) fn assign_code(
    conn: &sqlite::Connection,
    kb_id: &str,
    prefix: &str,
    number: i64,
    node_id: &str,
    seq: u64,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(
        "INSERT INTO kb_review_codes (kb_id, prefix, number, node_id, assigned_seq)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (kb_id, prefix, number) DO UPDATE SET assigned_seq = excluded.assigned_seq
         WHERE kb_review_codes.node_id = excluded.node_id",
    )?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, prefix))?;
    stmt.bind((3, number))?;
    stmt.bind((4, node_id))?;
    stmt.bind((5, seq as i64))?;
    stmt.next()?;
    Ok(())
}

// ---------------------------------------------------------------- events

/// One stored event row: E10's event, column by column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub kb_id: String,
    pub seq: u64,
    pub kind: String,
    pub at: String,
    pub actor: String,
    pub payload: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub sig: String,
    pub member_sig: Option<String>,
}

impl EventRow {
    /// The event as its columns say it is. The canonical bytes an export
    /// carries are rebuilt from these, never stored beside them, so a changed
    /// column changes what is hashed and the stored `entry_hash` no longer
    /// matches.
    pub fn body(&self) -> Result<EventBody, StorageError> {
        Ok(EventBody {
            kb_id: self.kb_id.clone(),
            seq: self.seq,
            prev_hash: self.prev_hash.clone(),
            kind: self.kind.clone(),
            at: self.at.clone(),
            actor: serde_json::from_str(&self.actor).map_err(|_| bad("actor"))?,
            payload: serde_json::from_str(&self.payload).map_err(|_| bad("payload"))?,
            member_sig: self.member_sig.clone(),
        })
    }

    /// Its export line (E10), from the rebuilt canonical bytes and the stored
    /// hash and signature.
    pub fn export_line(&self) -> Result<Value, StorageError> {
        let canonical = chain::canonical(&self.body()?.to_value())
            .map_err(|e| StorageError::Sqlite(format!("review event {}: {e}", self.seq)))?;
        let entry_hash: [u8; 32] = hex::decode(&self.entry_hash)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| bad("entry_hash"))?;
        let sig = b64_decode(&self.sig).map_err(|_| bad("sig"))?;
        Ok(chain::event_line(
            self.seq,
            &self.prev_hash,
            &Sealed {
                canonical,
                entry_hash,
                sig,
            },
        ))
    }
}

const EVENT_COLUMNS: &str =
    "kb_id, seq, kind, at, actor, payload, prev_hash, entry_hash, sig, member_sig";

fn read_event(stmt: &sqlite::Statement<'_>) -> Result<EventRow, StorageError> {
    Ok(EventRow {
        kb_id: stmt.read::<String, _>("kb_id")?,
        seq: u64::try_from(stmt.read::<i64, _>("seq")?).map_err(|_| bad("seq"))?,
        kind: stmt.read::<String, _>("kind")?,
        at: stmt.read::<String, _>("at")?,
        actor: stmt.read::<String, _>("actor")?,
        payload: stmt.read::<String, _>("payload")?,
        prev_hash: stmt.read::<String, _>("prev_hash")?,
        entry_hash: stmt.read::<String, _>("entry_hash")?,
        sig: stmt.read::<String, _>("sig")?,
        member_sig: stmt.read::<Option<String>, _>("member_sig")?,
    })
}

/// The last event of `kb_id`, if any.
pub(crate) fn last_event(
    conn: &sqlite::Connection,
    kb_id: &str,
) -> Result<Option<EventRow>, StorageError> {
    let mut stmt = conn.prepare(format!(
        "SELECT {EVENT_COLUMNS} FROM kb_review_events WHERE kb_id = ?1 ORDER BY seq DESC LIMIT 1"
    ))?;
    stmt.bind((1, kb_id))?;
    match stmt.next()? {
        sqlite::State::Row => Ok(Some(read_event(&stmt)?)),
        sqlite::State::Done => Ok(None),
    }
}

/// Up to `limit` events of `kb_id` with `seq > after`, in order (`limit` 0:
/// every one).
pub(crate) fn events(
    conn: &sqlite::Connection,
    kb_id: &str,
    after: u64,
    limit: usize,
) -> Result<Vec<EventRow>, StorageError> {
    let limit = if limit == 0 { -1 } else { limit as i64 };
    let mut stmt = conn.prepare(format!(
        "SELECT {EVENT_COLUMNS} FROM kb_review_events WHERE kb_id = ?1 AND seq > ?2
         ORDER BY seq LIMIT ?3"
    ))?;
    stmt.bind((1, kb_id))?;
    stmt.bind((2, after as i64))?;
    stmt.bind((3, limit))?;
    let mut out = Vec::new();
    while let sqlite::State::Row = stmt.next()? {
        out.push(read_event(&stmt)?);
    }
    Ok(out)
}

/// What an appended event was given.
pub(crate) struct NewEvent<'a> {
    pub kb_id: &'a str,
    pub kind: &'a str,
    pub at: String,
    pub actor: Value,
    pub payload: Value,
}

/// Append the KB's next event: `seq` and `prev_hash` follow its last event,
/// and the daemon signs it. Inside the caller's write transaction, so the
/// event commits with the change it records, or neither does. Returns its
/// `seq`.
pub(crate) fn append_event(
    conn: &sqlite::Connection,
    signer: &Identity,
    e: NewEvent<'_>,
) -> Result<u64, StorageError> {
    let (seq, prev_hash) = match last_event(conn, e.kb_id)? {
        Some(last) => (last.seq + 1, last.entry_hash),
        None => (1, ZERO_HASH.to_string()),
    };
    let body = EventBody {
        kb_id: e.kb_id.to_string(),
        seq,
        prev_hash: prev_hash.clone(),
        kind: e.kind.to_string(),
        at: e.at,
        actor: e.actor,
        payload: e.payload,
        member_sig: None,
    };
    let canon = |v: &Value| -> Result<String, StorageError> {
        chain::canonical(v)
            .map(|b| String::from_utf8(b).expect("canonical JSON is UTF-8"))
            .map_err(|err| StorageError::Sqlite(format!("review event: {err}")))
    };
    let actor = canon(&body.actor)?;
    let payload = canon(&body.payload)?;
    let sealed = chain::seal(&body, signer)
        .map_err(|err| StorageError::Sqlite(format!("review event: {err}")))?;
    let mut stmt = conn.prepare(format!(
        "INSERT INTO kb_review_events ({EVENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL)"
    ))?;
    stmt.bind((1, e.kb_id))?;
    stmt.bind((2, seq as i64))?;
    stmt.bind((3, body.kind.as_str()))?;
    stmt.bind((4, body.at.as_str()))?;
    stmt.bind((5, actor.as_str()))?;
    stmt.bind((6, payload.as_str()))?;
    stmt.bind((7, prev_hash.as_str()))?;
    stmt.bind((8, hex::encode(sealed.entry_hash).as_str()))?;
    stmt.bind((9, b64_encode(&sealed.sig).as_str()))?;
    stmt.next()?;
    Ok(seq)
}

/// The opaque id of event `seq` (E9).
pub fn event_id(seq: u64) -> String {
    format!("ev-{seq:010}")
}

// ---------------------------------------------------------------- acts (PR-5)

/// The acts already performed on a revision, in order: `(act, principal)`.
pub(crate) fn acts_of(
    conn: &sqlite::Connection,
    revision_id: &str,
) -> Result<Vec<(String, String)>, StorageError> {
    let mut st = conn.prepare(
        "SELECT act, principal FROM kb_review_acts WHERE revision_id = ?1 ORDER BY rowid",
    )?;
    st.bind((1, revision_id))?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push((
            st.read::<String, _>("act")?,
            st.read::<String, _>("principal")?,
        ));
    }
    Ok(out)
}

/// The acts on a revision with their times, in order: `(act, principal, at)`
/// (`kb/review.my_pending` dates a turn by the last act it waited for).
pub(crate) fn timed_acts(
    conn: &sqlite::Connection,
    revision_id: &str,
) -> Result<Vec<(String, String, i64)>, StorageError> {
    let mut st = conn.prepare(
        "SELECT act, principal, at FROM kb_review_acts WHERE revision_id = ?1 ORDER BY rowid",
    )?;
    st.bind((1, revision_id))?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push((
            st.read::<String, _>("act")?,
            st.read::<String, _>("principal")?,
            st.read::<i64, _>("at")?,
        ));
    }
    Ok(out)
}

/// Record one act on a revision, with the event that recorded it and the
/// acknowledged override, if any (`null` when none).
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_act(
    conn: &sqlite::Connection,
    kb_id: &str,
    revision_id: &str,
    act: &str,
    principal: &str,
    at: i64,
    event_seq: u64,
    ovr: &serde_json::Value,
) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "INSERT INTO kb_review_acts (kb_id, revision_id, act, principal, at, event_seq, override_note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, revision_id))?;
    st.bind((3, act))?;
    st.bind((4, principal))?;
    st.bind((5, at))?;
    st.bind((6, i64::try_from(event_seq).map_err(|_| bad("event_seq"))?))?;
    let note = (!ovr.is_null()).then(|| ovr.to_string());
    st.bind((7, opt_text(note.as_deref())))?;
    st.next()?;
    Ok(())
}

/// B7: record on a revision's approval the rendered PDF it was given.
pub(crate) fn bind_rendered_pdf(
    conn: &sqlite::Connection,
    revision_id: &str,
    sha256: &str,
) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "UPDATE kb_review_acts SET rendered_pdf_sha256 = ?2
         WHERE revision_id = ?1 AND act = 'approved'",
    )?;
    st.bind((1, revision_id))?;
    st.bind((2, sha256))?;
    st.next()?;
    Ok(())
}

/// The rendered PDF a revision's approval bound (B7), if it bound one.
pub(crate) fn bound_rendered_pdf(
    conn: &sqlite::Connection,
    revision_id: &str,
) -> Result<Option<String>, StorageError> {
    let mut st = conn.prepare(
        "SELECT rendered_pdf_sha256 FROM kb_review_acts
         WHERE revision_id = ?1 AND act = 'approved' AND rendered_pdf_sha256 IS NOT NULL",
    )?;
    st.bind((1, revision_id))?;
    if st.next()? != sqlite::State::Row {
        return Ok(None);
    }
    Ok(Some(st.read::<String, _>(0)?))
}

/// Mark a revision approved: its state, time and revision number.
pub(crate) fn approve_revision(
    conn: &sqlite::Connection,
    revision_id: &str,
    rev_no: i64,
    at: i64,
) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "UPDATE kb_review_revisions SET state = 'approved', approved_at = ?1, rev_no = ?2
         WHERE revision_id = ?3",
    )?;
    st.bind((1, at))?;
    st.bind((2, rev_no))?;
    st.bind((3, revision_id))?;
    st.next()?;
    Ok(())
}

/// Amendment 7, K4: record a revision's classification value, at the request
/// and again at its approval. Never read from the live working copy.
pub(crate) fn set_marking(
    conn: &sqlite::Connection,
    revision_id: &str,
    marking: Option<&str>,
) -> Result<(), StorageError> {
    let mut st =
        conn.prepare("UPDATE kb_review_revisions SET marking = ?1 WHERE revision_id = ?2")?;
    st.bind((1, opt_text(marking)))?;
    st.bind((2, revision_id))?;
    st.next()?;
    Ok(())
}

/// The classification value recorded for a revision (`set_marking`).
pub(crate) fn marking(
    conn: &sqlite::Connection,
    revision_id: &str,
) -> Result<Option<String>, StorageError> {
    let mut st = conn.prepare("SELECT marking FROM kb_review_revisions WHERE revision_id = ?1")?;
    st.bind((1, revision_id))?;
    match st.next()? {
        sqlite::State::Row => Ok(st.read::<Option<String>, _>(0)?),
        sqlite::State::Done => Ok(None),
    }
}

/// Put a revision in force from `since`.
pub(crate) fn put_in_force(
    conn: &sqlite::Connection,
    revision_id: &str,
    since: i64,
) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "UPDATE kb_review_revisions SET state = 'in_force', in_force_since = ?1
         WHERE revision_id = ?2",
    )?;
    st.bind((1, since))?;
    st.bind((2, revision_id))?;
    st.next()?;
    Ok(())
}

/// End one revision in `state` at `at`, with an optional note (the reason)
/// and the revision whose act ended it (E2's `rejected_with`).
pub(crate) fn end_revision(
    conn: &sqlite::Connection,
    revision_id: &str,
    state: &str,
    at: i64,
    note: Option<&str>,
    ended_with: Option<&str>,
) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "UPDATE kb_review_revisions SET state = ?1, ended_at = ?2, end_note = ?3, ended_with = ?4
         WHERE revision_id = ?5",
    )?;
    st.bind((1, state))?;
    st.bind((2, at))?;
    st.bind((3, opt_text(note)))?;
    st.bind((4, opt_text(ended_with)))?;
    st.bind((5, revision_id))?;
    st.next()?;
    Ok(())
}

/// Each revision's end note and `ended_with`, by revision id (E2).
pub(crate) type EndNotes = std::collections::HashMap<String, (Option<String>, Option<String>)>;

/// The note and `ended_with` of every revision of a node that has them.
pub(crate) fn end_notes(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<EndNotes, StorageError> {
    let mut st = conn.prepare(
        "SELECT revision_id, end_note, ended_with FROM kb_review_revisions
         WHERE kb_id = ?1 AND node_id = ?2 AND (end_note IS NOT NULL OR ended_with IS NOT NULL)",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, node_id))?;
    let mut out = std::collections::HashMap::new();
    while st.next()? == sqlite::State::Row {
        out.insert(
            st.read::<String, _>("revision_id")?,
            (
                st.read::<Option<String>, _>("end_note")?,
                st.read::<Option<String>, _>("ended_with")?,
            ),
        );
    }
    Ok(out)
}

/// The next revision number for a node: one past its highest, or 0 for its
/// first approved revision.
pub(crate) fn next_rev_no(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<i64, StorageError> {
    let mut st = conn.prepare(
        "SELECT MAX(rev_no) AS m FROM kb_review_revisions WHERE kb_id = ?1 AND node_id = ?2",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, node_id))?;
    st.next()?;
    Ok(st.read::<Option<i64>, _>("m")?.map_or(0, |m| m + 1))
}

/// Every act on a revision, in order, as the revision read lists them (D5):
/// `{act, principal, at, override}`.
pub(crate) fn act_records(
    conn: &sqlite::Connection,
    revision_id: &str,
) -> Result<Vec<serde_json::Value>, StorageError> {
    let mut st = conn.prepare(
        "SELECT act, principal, at, override_note FROM kb_review_acts
         WHERE revision_id = ?1 ORDER BY rowid",
    )?;
    st.bind((1, revision_id))?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        let ovr = match st.read::<Option<String>, _>("override_note")? {
            Some(t) => serde_json::from_str(&t).map_err(|_| bad("override_note"))?,
            None => serde_json::Value::Null,
        };
        out.push(serde_json::json!({
            "act": st.read::<String, _>("act")?,
            "principal": st.read::<String, _>("principal")?,
            "at": crate::rfc3339::utc_millis(st.read::<i64, _>("at")?),
            "override": ovr,
        }));
    }
    Ok(out)
}

// ---------------------------------------------------------------- seed writes

/// One seed write to a node: its WAL id, the member the operator attested as
/// the content's author (`kb seed --author`), or none, who ran it, and from
/// which revision of the source.
pub struct SeedWrite<'a> {
    pub kb_id: &'a str,
    pub node_id: &'a str,
    pub wal_id: u64,
    pub author: Option<&'a str>,
    pub operator: &'a str,
    pub rev: &'a str,
    pub at: i64,
}

/// Log one seed write (append-only).
pub fn log_seed_write(conn: &sqlite::Connection, w: &SeedWrite<'_>) -> Result<(), StorageError> {
    let mut st = conn.prepare(
        "INSERT INTO kb_review_seed_writes
             (kb_id, node_id, wal_id, author, operator, rev, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    st.bind((1, w.kb_id))?;
    st.bind((2, w.node_id))?;
    st.bind((3, i64::try_from(w.wal_id).map_err(|_| bad("wal_id"))?))?;
    st.bind((4, opt_text(w.author)))?;
    st.bind((5, w.operator))?;
    st.bind((6, w.rev))?;
    st.bind((7, w.at))?;
    st.next()?;
    Ok(())
}

/// One logged seed write to a node: its WAL id and its attested author
/// (`None` when no one attested it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoggedSeedWrite {
    pub wal_id: u64,
    pub author: Option<String>,
}

/// Every logged seed write to a node, oldest first.
pub(crate) fn seed_writes(
    conn: &sqlite::Connection,
    kb_id: &str,
    node_id: &str,
) -> Result<Vec<LoggedSeedWrite>, StorageError> {
    let mut st = conn.prepare(
        "SELECT wal_id, author FROM kb_review_seed_writes
         WHERE kb_id = ?1 AND node_id = ?2 ORDER BY wal_id",
    )?;
    st.bind((1, kb_id))?;
    st.bind((2, node_id))?;
    let mut out = Vec::new();
    while st.next()? == sqlite::State::Row {
        out.push(LoggedSeedWrite {
            wal_id: u64::try_from(st.read::<i64, _>("wal_id")?).map_err(|_| bad("wal_id"))?,
            author: st.read::<Option<String>, _>("author")?,
        });
    }
    Ok(out)
}
