//! Reading the directory file, and trusting only what can be trusted of it.
//!
//! **The file** is written by an infra job and holds, for each group, its
//! members as the identity provider names them:
//!
//! ```json
//! {"schema": 1, "groups": {"<group id>": [{"iss": "<issuer>", "sub": "<subject>"}]}}
//! ```
//!
//! `iss` is the token's `iss`, and `sub` the token's subject: the claim
//! `oauth.principal_claim` names (`sub` unless set), which also keys the
//! binding table. Both are compared byte for byte. Any
//! other key, anywhere, a group named twice, an empty or control-character
//! `iss`/`sub`, or another schema makes the whole file malformed: nothing is
//! applied from it, and the grants stop counting until a good file is read.
//!
//! **Who could have written it.** Whoever can write the file grants read
//! access, so it is refused unless, like `ssh` with a key (`StrictModes`):
//! - it is a regular file, opened without following a symlink, owned by the
//!   daemon's user or root and writable by nobody else;
//! - every directory above it, to `/`, is owned by the daemon's user or root
//!   and writable by no group or other, unless its sticky bit is set (as on
//!   `/tmp`): whoever can write a directory can rename what is in it.
//!
//! The checks are made on the open descriptor (`fstat`), and the bytes parsed
//! are read from that same descriptor, so the file cannot be swapped between
//! the check and the read. The directories are walked after resolving the
//! path's symlinks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The `schema` this daemon reads.
pub const SCHEMA: u64 = 1;

/// The largest file read. A pass holds the whole file and its parse in
/// memory, so an export gone wrong (a loop writing the same group forever, a
/// wrong query dumping the directory) must be refused before it is read, not
/// after it has exhausted the daemon. 8 MiB is some 50,000 subjects at
/// 150 bytes each, far above the groups a deployment maps to its KBs.
pub const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;

/// How far in the future a file's mtime may be and still count. A clock on
/// the exporting host may run slightly ahead of this one; without a bound, a
/// file dated a year ahead would read as fresh for a year after its export
/// stopped.
pub const FUTURE_MTIME_TOLERANCE_SECS: i64 = 300;

/// Longest group id, `iss` and `sub`, in bytes.
const MAX_GROUP_ID_BYTES: usize = 256;
const MAX_ISS_BYTES: usize = 2048;
const MAX_SUB_BYTES: usize = 1024;

/// A file read and trusted: each group with its subjects, the file's sha256
/// and its mtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub groups: BTreeMap<String, BTreeSet<(String, String)>>,
    pub sha256: String,
    pub mtime: i64,
}

/// Why a file is not trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// It could not be opened or read (missing, unreadable, a symlink).
    Unreadable(String),
    /// It is not a regular file.
    NotRegular,
    /// It, or a directory above it, could be written by someone other than
    /// the daemon's user or root.
    Writable {
        path: PathBuf,
        why: String,
    },
    TooLarge(u64),
    Malformed(String),
    /// Its mtime is ahead of this host's clock by more than the tolerance.
    FutureMtime {
        mtime: i64,
        now: i64,
    },
    /// It is older than `max_source_age_secs`.
    Stale {
        age: i64,
        max: u64,
    },
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::Unreadable(e) => write!(f, "unreadable: {e}"),
            SourceError::NotRegular => write!(f, "not a regular file"),
            SourceError::Writable { path, why } => {
                write!(f, "{} could be written by others: {why}", path.display())
            }
            SourceError::TooLarge(n) => write!(f, "{n} bytes, over {MAX_SOURCE_BYTES}"),
            SourceError::Malformed(e) => write!(f, "malformed: {e}"),
            SourceError::FutureMtime { mtime, now } => write!(
                f,
                "modified at {mtime}, {}s ahead of this host's clock (tolerance \
                 {FUTURE_MTIME_TOLERANCE_SECS}s)",
                mtime - now
            ),
            SourceError::Stale { age, max } => {
                write!(
                    f,
                    "modified {age}s ago, older than max_source_age_secs {max}"
                )
            }
        }
    }
}

impl SourceError {
    /// A stable name for the record.
    pub fn kind(&self) -> &'static str {
        match self {
            SourceError::Unreadable(_) => "unreadable",
            SourceError::NotRegular => "not_regular",
            SourceError::Writable { .. } => "writable_by_others",
            SourceError::TooLarge(_) => "too_large",
            SourceError::Malformed(_) => "malformed",
            SourceError::FutureMtime { .. } => "future_mtime",
            SourceError::Stale { .. } => "stale",
        }
    }
}

/// Whether a file with `mtime` counts at `now`: at most `max_age` old and no
/// more than the tolerance ahead.
pub fn fresh(mtime: i64, now: i64, max_age: u64) -> Result<(), SourceError> {
    if mtime > now.saturating_add(FUTURE_MTIME_TOLERANCE_SECS) {
        return Err(SourceError::FutureMtime { mtime, now });
    }
    let age = now.saturating_sub(mtime);
    if age > i64::try_from(max_age).unwrap_or(i64::MAX) {
        return Err(SourceError::Stale { age, max: max_age });
    }
    Ok(())
}

/// Read, check and parse the file at `path` as of `now`.
#[cfg(unix)]
pub fn read(path: &Path, now: i64, max_age: u64) -> Result<Source, SourceError> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let unreadable = |e: std::io::Error| SourceError::Unreadable(e.to_string());
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(SourceError::Unreadable(format!(
            "{} names no file",
            path.display()
        )));
    };
    let parent = std::fs::canonicalize(parent).map_err(unreadable)?;
    for dir in parent.ancestors() {
        let meta = std::fs::symlink_metadata(dir).map_err(unreadable)?;
        trusted_dir(dir, meta.uid(), meta.mode())?;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(parent.join(name))
        .map_err(unreadable)?;
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.file_type().is_file() {
        return Err(SourceError::NotRegular);
    }
    trusted_file(path, meta.uid(), meta.mode())?;
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(SourceError::TooLarge(meta.len()));
    }
    fresh(meta.mtime(), now, max_age)?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(SourceError::TooLarge(bytes.len() as u64));
    }
    let groups = parse(&bytes).map_err(SourceError::Malformed)?;
    Ok(Source {
        groups,
        sha256: hex::encode(Sha256::digest(&bytes)),
        mtime: meta.mtime(),
    })
}

#[cfg(not(unix))]
pub fn read(_path: &Path, _now: i64, _max_age: u64) -> Result<Source, SourceError> {
    Err(SourceError::Unreadable(
        "the directory sync needs a unix host".into(),
    ))
}

/// The daemon's user, or root.
#[cfg(unix)]
fn trusted_owner(uid: u32) -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    uid == 0 || uid == unsafe { libc::geteuid() }
}

#[cfg(unix)]
pub(super) fn trusted_file(path: &Path, uid: u32, mode: u32) -> Result<(), SourceError> {
    let writable = |why: String| SourceError::Writable {
        path: path.to_path_buf(),
        why,
    };
    if !trusted_owner(uid) {
        return Err(writable(format!("owned by uid {uid}")));
    }
    if mode & 0o022 != 0 {
        return Err(writable(format!(
            "mode {:o} lets a group or others write it",
            mode & 0o7777
        )));
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn trusted_dir(dir: &Path, uid: u32, mode: u32) -> Result<(), SourceError> {
    let writable = |why: String| SourceError::Writable {
        path: dir.to_path_buf(),
        why,
    };
    if !trusted_owner(uid) {
        return Err(writable(format!("owned by uid {uid}")));
    }
    let sticky = mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !sticky {
        return Err(writable(format!(
            "mode {:o} lets a group or others rename what it holds",
            mode & 0o7777
        )));
    }
    Ok(())
}

/// Whether `g` may name a group: non-empty, bounded, no control character.
pub fn valid_group_id(g: &str) -> bool {
    !g.is_empty() && g.len() <= MAX_GROUP_ID_BYTES && !g.chars().any(char::is_control)
}

fn valid_claim(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Doc {
    schema: u64,
    groups: Groups,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subject {
    iss: String,
    sub: String,
}

/// The groups in file order, a group named twice kept twice so it is
/// refused rather than the last one silently winning.
struct Groups(Vec<(String, Vec<Subject>)>);

impl<'de> Deserialize<'de> for Groups {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Groups;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object of group id to subjects")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Groups, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = m.next_entry::<String, Vec<Subject>>()? {
                    out.push(entry);
                }
                Ok(Groups(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// Parse a file's bytes; any defect refuses the whole file.
pub fn parse(bytes: &[u8]) -> Result<BTreeMap<String, BTreeSet<(String, String)>>, String> {
    let doc: Doc = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if doc.schema != SCHEMA {
        return Err(format!("schema {} is not {SCHEMA}", doc.schema));
    }
    let mut out = BTreeMap::new();
    for (group, subjects) in doc.groups.0 {
        if !valid_group_id(&group) {
            return Err(format!("{group:?} is not a group id"));
        }
        let mut set = BTreeSet::new();
        for s in subjects {
            if !valid_claim(&s.iss, MAX_ISS_BYTES) || !valid_claim(&s.sub, MAX_SUB_BYTES) {
                return Err(format!(
                    "group {group}: a subject's iss or sub is empty, too long or has a \
                     control character"
                ));
            }
            set.insert((s.iss, s.sub));
        }
        if out.insert(group.clone(), set).is_some() {
            return Err(format!("group {group} is named twice"));
        }
    }
    Ok(out)
}
