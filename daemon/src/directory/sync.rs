//! One directory pass: read the file, and make the grant table say what it
//! says for the groups `[directory.kbs]` maps.
//!
//! - A file that cannot be read or trusted applies nothing and is recorded
//!   as a failed pass, which ends every directory grant until a good one.
//! - In a good file, a mapped group the file does not contain applies
//!   nothing: its readers stay as they were, and the pass names the group.
//!   An export that lost one group must not read as that group emptied.
//! - A group the file contains with no subject removes its readers.
//! - A grant whose KB or group the mapping no longer names is revoked.

use std::collections::BTreeSet;

use super::source::{self, SourceError};
use super::store::{Applied, Grant, GrantStore, StoreError};
use super::DirectorySettings;

/// One grant or revocation a pass made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub action: &'static str,
    pub grant: Grant,
}

/// What a pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassOutcome {
    pub run_id: String,
    pub at: i64,
    /// `None` when the file was read and applied; the refusal otherwise.
    pub error: Option<SourceError>,
    pub source_sha256: Option<String>,
    pub source_mtime: Option<i64>,
    pub changes: Vec<Change>,
    /// Mapped groups the file did not contain: nothing applied for them.
    pub absent_groups: Vec<String>,
}

/// Run one pass as of `now`.
pub fn run_pass(
    store: &GrantStore,
    settings: &DirectorySettings,
    now: i64,
) -> Result<PassOutcome, StoreError> {
    // Whatever ends this pass other than a good apply (an early `?`, a
    // panic) ends the grants: only `apply` disarms this.
    let mut pending = Pending {
        store,
        applied: false,
    };
    let mut id = [0u8; 16];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut id);
    let run_id = hex::encode(id);
    let max_age = settings.max_source_age_secs.unwrap_or(0);
    let read = match &settings.file {
        Some(path) => source::read(path, now, max_age),
        None => Err(SourceError::Unreadable("[directory] names no file".into())),
    };
    let src = match read {
        Ok(src) => src,
        Err(e) => {
            store.record_failure(&run_id, now, max_age, &e)?;
            return Ok(PassOutcome {
                run_id,
                at: now,
                error: Some(e),
                source_sha256: None,
                source_mtime: None,
                changes: Vec::new(),
                absent_groups: Vec::new(),
            });
        }
    };
    let current: BTreeSet<Grant> = store.grants()?.into_iter().collect();
    let (wanted, kept, absent_groups) = desired(settings, &src, &current);
    let grant: Vec<Grant> = wanted.difference(&current).cloned().collect();
    let revoke: Vec<Grant> = current
        .iter()
        .filter(|g| !wanted.contains(*g) && !kept.contains(*g))
        .cloned()
        .collect();
    store.apply(&Applied {
        run_id: &run_id,
        at: now,
        source: &src,
        max_source_age_secs: max_age,
        grant: &grant,
        revoke: &revoke,
        absent_groups: &absent_groups,
    })?;
    pending.applied = true;
    let changes = grant
        .into_iter()
        .map(|g| Change {
            action: "grant",
            grant: g,
        })
        .chain(revoke.into_iter().map(|g| Change {
            action: "revoke",
            grant: g,
        }))
        .collect();
    Ok(PassOutcome {
        run_id,
        at: now,
        error: None,
        source_sha256: Some(src.sha256),
        source_mtime: Some(src.mtime),
        changes,
        absent_groups,
    })
}

/// The grants the mapping and the file call for; the current grants of
/// mapped groups the file lacks, which stay; and those groups.
fn desired(
    settings: &DirectorySettings,
    src: &source::Source,
    current: &BTreeSet<Grant>,
) -> (BTreeSet<Grant>, BTreeSet<Grant>, Vec<String>) {
    let mut wanted = BTreeSet::new();
    let mut kept = BTreeSet::new();
    let mut absent = BTreeSet::new();
    for (kb, groups) in &settings.kbs {
        for group in groups {
            match src.groups.get(group) {
                Some(subjects) => {
                    wanted.extend(subjects.iter().map(|(iss, sub)| Grant {
                        kb_id: kb.clone(),
                        issuer: iss.clone(),
                        subject: sub.clone(),
                        group_id: group.clone(),
                    }));
                }
                None => {
                    absent.insert(group.clone());
                    kept.extend(
                        current
                            .iter()
                            .filter(|g| &g.kb_id == kb && &g.group_id == group)
                            .cloned(),
                    );
                }
            }
        }
    }
    (wanted, kept, absent.into_iter().collect())
}

/// Clears the grants when dropped, unless the pass applied: a pass that ends
/// any other way, by error or by panic, leaves no grant counting.
struct Pending<'a> {
    store: &'a GrantStore,
    applied: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.applied {
            self.store.forget();
        }
    }
}
