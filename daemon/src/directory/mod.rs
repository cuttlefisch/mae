//! Directory reader grants (G5.7, design A; amends ADR-098 D1 and ADR-117 D5).
//!
//! An organisation's directory says who belongs to which group. An infra job
//! outside MAE exports the groups MAE cares about to a local file of
//! `(iss, sub)` subjects (the identity provider's own identifiers: the
//! token's `iss`, and its subject as `oauth.principal_claim` names it), and this
//! daemon's **directory sync** turns that file into **reader grants**: rows in
//! a SQLite file of its own ([`GRANTS_FILE`]), outside every CRDT, keyed by
//! the exact `(iss, sub)` and the KB. `[directory.kbs]` in `daemon.toml` says
//! which groups read which KB.
//!
//! What a grant gives, and nothing more:
//! - **Read**, as a `viewer` would read: the published view of a KB with
//!   review on, the working copy otherwise; over the HTTPS listener only
//!   (`kb/query.*` reads, the live site, attachment downloads). The `/ws`
//!   socket never takes it: `/ws/ticket` already refuses an unbound subject
//!   `identity_not_bound`, and a bound one's session principal is its key.
//! - **To an identity-provider sign-in only**, matched on the token's `iss`
//!   and `sub` byte for byte. A daemon-issued token (an agent's, ADR-118)
//!   never matches, whatever its subject. It works before the first sign-in:
//!   no key binding (ADR-098) is needed.
//! - **Never on an E2E KB**, and never a write, a review act, an approval or
//!   administration: the role is `viewer`, decided in [`member_role`]'s one
//!   place, so every write and administrative gate refuses it as it refuses
//!   any viewer.
//!
//! **Fail closed.** A grant counts only while the source is healthy: this
//! process's latest pass read the file successfully (present, regular, owned by the
//! daemon's user or root, writable by no one else, nor any directory above
//! it; well-formed), the file was modified no more than
//! `max_source_age_secs` ago, and not more than
//! [`source::FUTURE_MTIME_TOLERANCE_SECS`] in the future. A pass that fails
//! makes every directory grant stop counting at once, even when its failure
//! cannot be recorded; the rows are kept, for the record, and count again
//! after the next good pass. After a restart, no grant counts until the new
//! process's first good pass. A request reads an in-memory copy of the last
//! good pass's grants, never the file and never the table. Within a good file,
//! a mapped group the file does not contain applies nothing (and is logged),
//! while a group present with no subject removes its readers.
//!
//! Every grant and revocation is an entry of an append-only, hash-chained
//! log ([`store`]), with the pass's run id and the file's sha256, so who could
//! read a KB on a date is answered from the log and the pass record alone.
//!
//! [`member_role`]: crate::collab_handler::member_role
//!
//! @ai-caution: [security] A directory principal ([`principal`]) is minted only
//! by the HTTPS listener from a validated identity-provider token, and only
//! for the read methods. Any other way of producing one — a token minted with
//! such a principal, a network method, an MCP tool or a Scheme primitive that
//! writes [`GRANTS_FILE`] — makes it a way to grant access (principle #16).

pub mod claims;
pub mod reader;
pub mod source;
pub mod store;
pub mod sync;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use source::{Source, SourceError};
pub use store::{GrantStore, Health, StoreError};
pub use sync::{run_pass, Change, PassOutcome};

/// The grants file, in the collab data directory beside `state.db`, as the
/// binding table is: the daemon writes it on each pass and reads it on each
/// request, and the operator's `directory status` reads it while it serves.
pub const GRANTS_FILE: &str = "directory-grants.db";

/// The shortest `interval_secs`: a pass reads and hashes the whole file.
pub const MIN_INTERVAL_SECS: u64 = 10;

/// The prefix of a directory principal.
pub const PRINCIPAL_PREFIX: &str = "directory:";

/// The actor every grant and revocation is recorded under.
pub const ACTOR: &str = "system:directory-sync";

/// `[directory]` in `daemon.toml`. Off unless something is set; once
/// anything is, every field is required ([`DirectorySettings::issues`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DirectorySettings {
    /// Where a reader's groups come from (ADR-117 Amendment 2): `file`, the
    /// default, or `claims`, the sign-in's own `oauth.groups_claim`.
    pub source: ReaderSource,
    /// The infra-written file of groups and subjects (absolute).
    pub file: Option<PathBuf>,
    /// How often a pass runs: the revocation window. No default.
    pub interval_secs: Option<u64>,
    /// How old the file may be and still count. No default; at least
    /// `interval_secs`.
    pub max_source_age_secs: Option<u64>,
    /// Each KB, by id, with the group ids whose members read it.
    pub kbs: BTreeMap<String, Vec<String>>,
}

/// Where a directory reader's groups come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderSource {
    /// An infra-written file, synced into local grants (Amendment 1).
    #[default]
    File,
    /// The sign-in's own group claim, per request (Amendment 2).
    Claims,
}

impl DirectorySettings {
    /// Whether the operator configured the directory at all.
    pub fn configured(&self) -> bool {
        self.source == ReaderSource::Claims
            || self.file.is_some()
            || self.interval_secs.is_some()
            || self.max_source_age_secs.is_some()
            || !self.kbs.is_empty()
    }

    /// Every problem with the configuration; empty when it is usable or
    /// absent. The daemon refuses to start on any.
    pub fn issues(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.configured() {
            return out;
        }
        self.kb_issues(&mut out);
        if self.source == ReaderSource::Claims {
            for (set, name) in [
                (self.file.is_some(), "file"),
                (self.interval_secs.is_some(), "interval_secs"),
                (self.max_source_age_secs.is_some(), "max_source_age_secs"),
            ] {
                if set {
                    out.push(format!(
                        "[directory] {name} is for source = \"file\"; source = \"claims\" reads no file"
                    ));
                }
            }
            return out;
        }
        if cfg!(not(unix)) {
            out.push("[directory] needs a unix host: the file's owner and mode are checked".into());
        }
        match &self.file {
            None => out.push("[directory] file is required".into()),
            Some(p) if !p.is_absolute() => {
                out.push(format!("[directory] file {} is not absolute", p.display()))
            }
            Some(_) => {}
        }
        match self.interval_secs {
            None => out.push("[directory] interval_secs is required (no default)".into()),
            Some(i) if i < MIN_INTERVAL_SECS => out.push(format!(
                "[directory] interval_secs {i} is under the minimum {MIN_INTERVAL_SECS}"
            )),
            Some(_) => {}
        }
        match (self.max_source_age_secs, self.interval_secs) {
            (None, _) => {
                out.push("[directory] max_source_age_secs is required (no default)".into())
            }
            (Some(m), Some(i)) if m < i => out.push(format!(
                "[directory] max_source_age_secs {m} is under interval_secs {i}: every file \
                 would be stale before the next pass"
            )),
            _ => {}
        }
        out
    }

    /// The `[directory.kbs]` problems every source shares.
    fn kb_issues(&self, out: &mut Vec<String>) {
        if self.kbs.is_empty() {
            out.push("[directory] kbs names no KB".into());
        }
        for (kb, groups) in &self.kbs {
            if kb.is_empty() || groups.is_empty() {
                out.push(format!(
                    "[directory.kbs] '{kb}' needs a KB id and at least one group"
                ));
            }
            for g in groups {
                if !source::valid_group_id(g) {
                    out.push(format!("[directory.kbs] '{kb}': {g:?} is not a group id"));
                }
            }
        }
    }
}

/// The principal a request reads under when a directory grant admits it:
/// `directory:` and the JSON array `[iss, sub]`, exactly as given.
pub fn principal(issuer: &str, subject: &str) -> String {
    let pair = serde_json::Value::from(vec![issuer, subject]);
    format!("{PRINCIPAL_PREFIX}{pair}")
}

/// The `(iss, sub)` of a directory principal; `None` for any other string,
/// including one that is not exactly what [`principal`] writes.
pub fn parse_principal(p: &str) -> Option<(String, String)> {
    let rest = p.strip_prefix(PRINCIPAL_PREFIX)?;
    let pair: (String, String) = serde_json::from_str(rest).ok()?;
    (principal(&pair.0, &pair.1) == p).then_some(pair)
}

/// Seconds since the epoch.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
