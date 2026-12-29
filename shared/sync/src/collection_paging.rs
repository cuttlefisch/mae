//! A paged `kb/join`'s collection state, sent once and in parts (#1010,
//! ADR-022 Amendment 2).
//!
//! Without this, every page of a paged join carries the KB's whole collection
//! state, so a collection larger than the session's reply bound fits no page
//! and the KB cannot be joined over that session at all. A client that sends
//! `collection_paged: true` instead receives the collection after the nodes,
//! as byte ranges of one encoded state named by its SHA-256. The daemon keeps
//! no state between pages: each page re-reads the collection, and a cursor
//! that names a different state (the collection changed, or the cursor is
//! wrong) starts the collection over. The join ends only on a page whose part
//! completes the state as read on that page, so a client always adopts the
//! collection as of its last page, exactly as with the whole state per page.
//!
//! Both sides use this module: the daemon cuts the parts ([`collection_part`])
//! and the editor reassembles them ([`CollectionAssembly`]).

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::encoding::{base64_to_update, update_to_base64};

/// The request flag a client sends to receive the collection in parts, and
/// that the daemon echoes on every reply that honours it.
pub const COLLECTION_PAGED: &str = "collection_paged";
/// The request field carrying a [`CollectionCursor`].
pub const COLLECTION_FROM: &str = "collection_from";
/// The reply field carrying a [`CollectionPart`].
pub const COLLECTION_PART: &str = "collection_part";
/// Set on a reply when more of the collection follows on a later page.
pub const COLLECTION_MORE: &str = "collection_more";

/// The fewest bytes of collection a page with no node in it carries, so the
/// join always progresses, however small the bound. A page that already
/// carries nodes and has less room than this leaves the collection to the
/// next page instead of going over the bound.
pub const MIN_PART_BYTES: usize = 1024;

/// The lower-case hex SHA-256 of a collection state: the name its parts carry.
pub fn digest(state: &[u8]) -> String {
    hex::encode(Sha256::digest(state))
}

/// What a client already holds of a collection: the first `offset` bytes of
/// the state named `digest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionCursor {
    pub digest: String,
    pub offset: usize,
}

impl CollectionCursor {
    pub fn to_json(&self) -> Value {
        json!({"digest": self.digest, "offset": self.offset})
    }

    /// `None` for anything that is not a well-formed cursor: the daemon then
    /// starts the collection over.
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(CollectionCursor {
            digest: v.get("digest")?.as_str()?.to_string(),
            offset: usize::try_from(v.get("offset")?.as_u64()?).ok()?,
        })
    }
}

/// Bytes `offset .. offset + data.len()` of the state named `digest`, whose
/// whole length is `total`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionPart {
    pub digest: String,
    pub total: usize,
    pub offset: usize,
    pub data: Vec<u8>,
}

impl CollectionPart {
    /// Whether a client holding this part holds the whole state.
    pub fn completes(&self) -> bool {
        self.offset + self.data.len() == self.total
    }

    pub fn to_json(&self) -> Value {
        json!({
            "digest": self.digest,
            "total": self.total,
            "offset": self.offset,
            "data": update_to_base64(&self.data),
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        Some(CollectionPart {
            digest: v.get("digest")?.as_str()?.to_string(),
            total: usize::try_from(v.get("total")?.as_u64()?).ok()?,
            offset: usize::try_from(v.get("offset")?.as_u64()?).ok()?,
            data: base64_to_update(v.get("data")?.as_str()?).ok()?,
        })
    }
}

/// The daemon's side: the part of `state` one page carries.
///
/// It follows on from `from` when that names this very state and an offset
/// within it, and starts over at 0 otherwise. `room` is the page's remaining
/// budget in base64 bytes. With `must_progress` (the page carries no node) the
/// part is at least [`MIN_PART_BYTES`] even past `room`; without it, a page
/// with less room than that gets `None`, and the collection waits for the
/// next page. A client that already holds the whole current state gets an
/// empty part that completes it, which confirms it is current.
pub fn collection_part(
    state: &[u8],
    from: Option<&CollectionCursor>,
    room: usize,
    must_progress: bool,
) -> Option<CollectionPart> {
    let digest = digest(state);
    let start = match from {
        Some(c) if c.digest == digest && c.offset <= state.len() => c.offset,
        _ => 0,
    };
    let remaining = state.len() - start;
    let mut take = room / 4 * 3;
    if take < remaining && take < MIN_PART_BYTES {
        if !must_progress {
            return None;
        }
        take = MIN_PART_BYTES;
    }
    let take = take.min(remaining);
    Some(CollectionPart {
        digest,
        total: state.len(),
        offset: start,
        data: state[start..start + take].to_vec(),
    })
}

/// Why a client could not reassemble a collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssemblyError {
    /// A part neither starts a state nor follows on from the bytes held.
    OutOfOrder { held: usize, offset: usize },
    /// The parts add up past the total they announce.
    Overrun { total: usize },
    /// The join ended before the whole state arrived.
    Incomplete { held: usize, total: usize },
    /// The bytes held are not the state the digest names.
    DigestMismatch,
}

impl std::fmt::Display for AssemblyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfOrder { held, offset } => {
                write!(
                    f,
                    "collection part at {offset} does not follow the {held} bytes held"
                )
            }
            Self::Overrun { total } => write!(f, "collection parts exceed their total of {total}"),
            Self::Incomplete { held, total } => {
                write!(f, "join ended with {held} of {total} collection bytes")
            }
            Self::DigestMismatch => write!(f, "collection bytes do not match their digest"),
        }
    }
}

/// The client's side: the collection reassembled from its parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionAssembly {
    digest: Option<String>,
    total: usize,
    held: Vec<u8>,
}

impl CollectionAssembly {
    /// Take one page's part. A part at offset 0 starts the state over (the
    /// first part, or the collection changed between pages); any other must
    /// follow on from the bytes held, of the same state.
    pub fn accept(&mut self, part: CollectionPart) -> Result<(), AssemblyError> {
        if part.offset == 0 {
            self.digest = Some(part.digest);
            self.total = part.total;
            self.held = part.data;
        } else {
            let same =
                self.digest.as_deref() == Some(part.digest.as_str()) && self.total == part.total;
            if !same || part.offset != self.held.len() {
                return Err(AssemblyError::OutOfOrder {
                    held: self.held.len(),
                    offset: part.offset,
                });
            }
            self.held.extend_from_slice(&part.data);
        }
        if self.held.len() > self.total {
            return Err(AssemblyError::Overrun { total: self.total });
        }
        Ok(())
    }

    /// What to send as `collection_from` on the next page; `None` before the
    /// first part.
    pub fn cursor(&self) -> Option<CollectionCursor> {
        self.digest.as_ref().map(|d| CollectionCursor {
            digest: d.clone(),
            offset: self.held.len(),
        })
    }

    /// Whether any part has arrived.
    pub fn started(&self) -> bool {
        self.digest.is_some()
    }

    /// The whole state, once the last page has been taken: every byte, and
    /// the bytes the digest names.
    pub fn finish(self) -> Result<Vec<u8>, AssemblyError> {
        let Some(want) = self.digest else {
            return Err(AssemblyError::Incomplete { held: 0, total: 0 });
        };
        if self.held.len() != self.total {
            return Err(AssemblyError::Incomplete {
                held: self.held.len(),
                total: self.total,
            });
        }
        if digest(&self.held) != want {
            return Err(AssemblyError::DigestMismatch);
        }
        Ok(self.held)
    }
}

#[cfg(test)]
#[path = "collection_paging_tests.rs"]
mod tests;
