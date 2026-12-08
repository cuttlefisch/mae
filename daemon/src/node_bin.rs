//! ADR-125: the node bin. A node removed from its KB's node list is kept, with
//! a bin row saying who removed it and when, until its owner purges it; the
//! owner may restore it at any time, and the principal that removed it may
//! undo the removal for a short window.
//!
//! This module holds the row, the operator's policy and the restore rule as
//! plain data and pure functions. The hook that writes rows and enforces the
//! rule on every write to a collection is `doc_store_bin`; the SQL is
//! `storage_bin`; the reads are `kb/bin.*` (`collab_handler::bin`).
//!
//! @ai-caution: [security] The restore rule is the only thing standing between
//! an editor and undoing anyone's delete by re-adding the id (a raw sync of the
//! collection can re-add any id). It runs in `DocStore`'s apply path for that
//! reason; never move it to a handler, which a raw sync does not pass.

use crate::doc_editors::{Attribution, Writer};

/// One node in the bin (ADR-125 D1). Daemon-local: never a CRDT field, so no
/// member can rewrite who deleted what, or when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinRow {
    pub kb_id: String,
    pub node_id: String,
    /// The node's title in the KB's listing at deletion (empty on an E2E KB,
    /// whose listing carries no cleartext title).
    pub title: String,
    /// The node's version at deletion; `None` when the daemon cannot read the
    /// node (E2E ciphertext, or no content yet).
    pub version: Option<String>,
    /// The principal that deleted it: the verified signer, else the
    /// session's principal, else the writer's own name (a mesh peer's
    /// fingerprint, `unauthenticated`, or the daemon's internal writer).
    pub deleted_by: String,
    /// Unix seconds, daemon clock.
    pub deleted_at: u64,
    /// Other nodes linking to it at deletion; `None` when it was not counted
    /// (an E2E KB, or a delete path that does not count: a raw sync).
    pub incoming_links: Option<u64>,
}

/// What one write does to the bin, written in its WAL transaction. A write
/// changes one collection, so one KB.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BinChange {
    pub kb_id: String,
    /// Rows for the nodes the write unlists; each carries `kb_id` too.
    pub binned: Vec<BinRow>,
    /// Node ids whose rows the write deletes: re-listed by someone allowed to.
    pub restored: Vec<String>,
}

impl BinChange {
    pub fn is_empty(&self) -> bool {
        self.binned.is_empty() && self.restored.is_empty()
    }
}

/// `[bin]` in `daemon.toml` (ADR-125 D7): the operator's, never a member's,
/// since a member able to shorten retention could purge at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BinSettings {
    /// How long the principal that deleted a node may undo it.
    pub undo_minutes: u64,
    /// How long a node stays in the bin before its owner may purge it.
    pub purge_after_days: u64,
}

impl Default for BinSettings {
    fn default() -> Self {
        BinSettings {
            undo_minutes: 10,
            purge_after_days: 30,
        }
    }
}

impl BinSettings {
    /// What stops the daemon at startup: a retention under a day (D7's floor),
    /// or a window too large to hold in seconds. Empty when they may run.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.purge_after_days < 1 {
            out.push("bin.purge_after_days = 0 is under its floor of 1".to_string());
        }
        if self.undo_minutes.checked_mul(60).is_none() {
            out.push(format!(
                "bin.undo_minutes = {} is too large",
                self.undo_minutes
            ));
        }
        if self.purge_after_days.checked_mul(86_400).is_none() {
            out.push(format!(
                "bin.purge_after_days = {} is too large",
                self.purge_after_days
            ));
        }
        out
    }

    /// The settings as the policy the store enforces (saturating: `problems`
    /// refuses what would not fit).
    pub fn policy(&self) -> BinPolicy {
        BinPolicy {
            undo_secs: self.undo_minutes.saturating_mul(60),
            purge_after_secs: self.purge_after_days.saturating_mul(86_400),
        }
    }
}

/// The operator's `[bin]` settings (ADR-125 D7), in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinPolicy {
    pub undo_secs: u64,
    pub purge_after_secs: u64,
}

impl Default for BinPolicy {
    fn default() -> Self {
        BinPolicy {
            undo_secs: 10 * 60,
            purge_after_secs: 30 * 86_400,
        }
    }
}

impl BinPolicy {
    /// The last second the deleter may undo `row`.
    pub fn undo_until(&self, row: &BinRow) -> u64 {
        row.deleted_at.saturating_add(self.undo_secs)
    }

    /// The first second the owner may purge `row` (B2).
    pub fn purgeable_after(&self, row: &BinRow) -> u64 {
        row.deleted_at.saturating_add(self.purge_after_secs)
    }

    /// ADR-125 D5: whether the KB's owner (`owner`) may purge `row` at `now`:
    /// from `purgeable_after` on, inclusive. Nobody else ever may. The second
    /// factor is the request's, decided apart.
    pub fn may_purge(&self, row: &BinRow, owner: bool, now: u64) -> bool {
        owner && now >= self.purgeable_after(row)
    }

    /// ADR-125 D4: whether `who` may re-list `row`'s node at `now`. The owner
    /// always; the principal that deleted it until `undo_until`, inclusive;
    /// nobody else.
    pub fn may_restore(&self, row: &BinRow, who: &Restorer<'_>, now: u64) -> bool {
        match who {
            Restorer::Trusted => true,
            Restorer::Member { principal, owner } => {
                *owner || (*principal == row.deleted_by && now <= self.undo_until(row))
            }
        }
    }
}

/// Who re-lists a binned node, as the restore rule sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restorer<'a> {
    /// The daemon acting for no session (a seed update), or a session the
    /// operator runs without authentication (`kb_access` allows it
    /// everything): not subject to the rule, as to no other.
    Trusted,
    /// A principal, and whether it owns the KB.
    Member { principal: &'a str, owner: bool },
}

/// The principal a write is decided and recorded under: the verified signer,
/// else the session's principal. `None` for a writer that is no principal
/// (the daemon itself, an unauthenticated socket).
pub fn writer_principal<'a>(by: &Writer<'a>) -> Option<&'a str> {
    if let Some(s) = by.signer {
        return Some(s);
    }
    match by.by {
        Attribution::Principal(p) | Attribution::MeshPeer(p) => Some(p),
        Attribution::Unauthenticated | Attribution::Internal(_) => None,
    }
}

/// The name a bin row records for a writer (see [`BinRow::deleted_by`]).
pub fn deleted_by(by: &Writer<'_>) -> String {
    match writer_principal(by) {
        Some(p) => p.to_string(),
        None => match by.by {
            Attribution::Internal(w) => w.as_str().to_string(),
            _ => "unauthenticated".to_string(),
        },
    }
}

#[cfg(test)]
#[path = "node_bin_tests.rs"]
mod tests;

/// Where a `kb/bin.list` page resumes: entries are newest first, so the last
/// entry's deletion time and id. Clients treat it as opaque (`next` handed
/// back as `after`); it stays valid when the entry it names is restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinCursor {
    pub deleted_at: u64,
    pub node_id: String,
}

impl BinCursor {
    pub fn of(row: &BinRow) -> Self {
        BinCursor {
            deleted_at: row.deleted_at,
            node_id: row.node_id.clone(),
        }
    }

    /// `None` for a string no page ever handed out.
    pub fn parse(s: &str) -> Option<Self> {
        let (at, id) = s.split_once(':')?;
        if id.is_empty() || !at.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(BinCursor {
            deleted_at: at.parse().ok()?,
            node_id: id.to_string(),
        })
    }
}

impl std::fmt::Display for BinCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.deleted_at, self.node_id)
    }
}

/// What a purge record's `content_sha256` is the hash of (ADR-125 D5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashOf {
    /// The node's last state in ADR-116's canonical `maenode/v1` encoding, the
    /// encoding a revision's `source_sha256` uses, so an export or a revision
    /// can be matched against it.
    Canonical,
    /// The stored document state: an E2E KB, whose content the daemon cannot
    /// read.
    Ciphertext,
}

impl HashOf {
    pub fn as_str(self) -> &'static str {
        match self {
            HashOf::Canonical => "canonical",
            HashOf::Ciphertext => "ciphertext",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "canonical" => Some(HashOf::Canonical),
            "ciphertext" => Some(HashOf::Ciphertext),
            _ => None,
        }
    }
}

/// One purge (ADR-125 D5), recorded append-only in the purge's own
/// transaction. Daemon-local, as a bin row is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgeRecord {
    pub kb_id: String,
    pub node_id: String,
    /// From the bin row: the title, version and deletion the purge ended.
    pub title: String,
    pub version: Option<String>,
    pub deleted_by: String,
    pub deleted_at: u64,
    /// The principal that purged it: a person, the KB's owner.
    pub purged_by: String,
    /// Unix seconds, daemon clock.
    pub purged_at: u64,
    /// Lowercase hex SHA-256 of the node's last state; see [`HashOf`].
    pub content_sha256: String,
    pub content_hash_of: HashOf,
}

impl PurgeRecord {
    /// The record for purging `row`, by `purged_by` at `purged_at`.
    pub fn of(
        row: &BinRow,
        purged_by: &str,
        purged_at: u64,
        (content_sha256, content_hash_of): (String, HashOf),
    ) -> Self {
        PurgeRecord {
            kb_id: row.kb_id.clone(),
            node_id: row.node_id.clone(),
            title: row.title.clone(),
            version: row.version.clone(),
            deleted_by: row.deleted_by.clone(),
            deleted_at: row.deleted_at,
            purged_by: purged_by.to_string(),
            purged_at,
            content_sha256,
            content_hash_of,
        }
    }
}

/// What a purge's transaction found (ADR-125 D5). The caller judged a bin row;
/// the transaction purges only if that row is still the one in the bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeOutcome {
    Purged,
    /// No row: restored, or purged by a concurrent call.
    NotInBin,
    /// A different row: restored and deleted again since it was judged, so
    /// its retention starts again.
    Changed,
}

/// Where a `kb/bin.purges` page resumes: newest first, by the record's own
/// sequence number. Opaque to clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurgeCursor(pub u64);

impl PurgeCursor {
    pub fn parse(s: &str) -> Option<Self> {
        let n = s.strip_prefix('p')?;
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok().map(PurgeCursor)
    }
}

impl std::fmt::Display for PurgeCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "p{}", self.0)
    }
}
