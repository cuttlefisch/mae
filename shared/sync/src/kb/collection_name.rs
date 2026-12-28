//! `KbCollectionDoc`: a KB's owner-signed name (#1118).
//!
//! The name a KB is created with (`COLL_NAME_KEY`) is an unsigned CRDT field.
//! A rename is a **signed record** in its own grow-only map, outside the
//! ADR-026 membership op-log. An old peer that does not know this map ignores
//! it and keeps showing the name the KB was created with. It never misreads
//! the rename, and its membership chain is untouched. A new op-log action would
//! instead be undecodable to that peer, and every op chained after it would be
//! unreachable from genesis there.
//!
//! A record counts only when it verifies and names this KB, its name is
//! well formed, and its author speaks for the owner anchored at the trust root
//! the caller supplies (the genesis owner or a rotation successor, as for
//! [`crate::membership::derive_governance`]). The newest such record wins:
//! largest `issued_at`, then the largest record key, so every peer picks the
//! same one. What a relay can do is withhold the newest record and show an
//! older owner-signed name. It can never show a name the owner did not sign.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use yrs::{Map, MapPrelim, MapRef, Out, ReadTxn, Transact};

use super::*;
use crate::membership::{fingerprint_of, is_owner_principal};

/// Version tag of a name record's signed bytes.
const NAME_V1: &str = "maekbname/v1";
/// The longest name accepted, in bytes.
pub const MAX_KB_NAME_BYTES: usize = 200;

// Sub-keys of one record (a YMap value under COLL_SIGNED_NAMES_KEY).
const NAME_KBID_KEY: &str = "kb_id";
const NAME_NAME_KEY: &str = "name";
const NAME_AUTHOR_KEY: &str = "author";
const NAME_ISSUED_KEY: &str = "issued_at";
const NAME_SIG_KEY: &str = "sig";
const NAME_PUBKEY_KEY: &str = "author_pubkey";

/// Why a name is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KbNameError {
    /// Empty, or only whitespace.
    Empty,
    /// Longer than [`MAX_KB_NAME_BYTES`].
    TooLong,
    /// Holds a control character (NUL separates the signed fields).
    Control,
    /// Holds an invisible or direction-changing character, with which one
    /// name could be made to look like another.
    Invisible,
    /// Starts or ends with whitespace.
    Padded,
}

impl std::fmt::Display for KbNameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KbNameError::Empty => "a KB name must not be empty",
            KbNameError::TooLong => "a KB name must be at most 200 bytes",
            KbNameError::Control => "a KB name must not contain control characters",
            KbNameError::Invisible => {
                "a KB name must not contain invisible or direction-changing characters"
            }
            KbNameError::Padded => "a KB name must not start or end with whitespace",
        })
    }
}

/// Whether `name` may be a KB's name.
pub fn check_kb_name(name: &str) -> Result<(), KbNameError> {
    if name.trim().is_empty() {
        return Err(KbNameError::Empty);
    }
    if name.len() > MAX_KB_NAME_BYTES {
        return Err(KbNameError::TooLong);
    }
    if name.chars().any(char::is_control) {
        return Err(KbNameError::Control);
    }
    if name.chars().any(is_invisible) {
        return Err(KbNameError::Invisible);
    }
    if name.trim() != name {
        return Err(KbNameError::Padded);
    }
    Ok(())
}

/// Zero-width and bidirectional formatting characters: the ones that let a
/// name display as another (`is_control` covers only the C0/C1 controls).
/// The joiners U+200C and U+200D are allowed: Persian words and emoji
/// sequences need them.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}' | '\u{200F}'
        | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

/// What a rename says: this KB is called `name`, by `author`, at `issued_at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KbNameRecord {
    pub kb_id: String,
    pub name: String,
    /// The signer's fingerprint.
    pub author: String,
    /// Unix milliseconds.
    pub issued_at: u64,
}

impl KbNameRecord {
    /// The signed bytes: version-tagged, NUL-separated (no field may hold a
    /// NUL: a fingerprint and a decimal never do, and a name is checked).
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        for f in [
            NAME_V1,
            &self.kb_id,
            &self.name,
            &self.author,
            &self.issued_at.to_string(),
        ] {
            b.extend_from_slice(f.as_bytes());
            b.push(0);
        }
        b
    }

    /// Sign with the author's Ed25519 secret seed.
    pub fn sign(self, secret: &[u8; 32]) -> SignedKbName {
        let key = SigningKey::from_bytes(secret);
        let sig = key.sign(&self.canonical_bytes()).to_bytes().to_vec();
        SignedKbName {
            record: self,
            sig,
            author_pubkey: key.verifying_key().to_bytes(),
        }
    }
}

/// A [`KbNameRecord`] with its signature and the signer's public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedKbName {
    pub record: KbNameRecord,
    pub sig: Vec<u8>,
    pub author_pubkey: [u8; 32],
}

impl SignedKbName {
    /// This record's key in the map: `hex(sha256(canonical ‖ sig))`.
    pub fn key(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.record.canonical_bytes());
        h.update(&self.sig);
        hex::encode(h.finalize())
    }

    /// The signature verifies under `author_pubkey`, and that key is the
    /// claimed author's.
    pub fn verifies(&self) -> bool {
        if fingerprint_of(&self.author_pubkey) != self.record.author {
            return false;
        }
        let Ok(vk) = VerifyingKey::from_bytes(&self.author_pubkey) else {
            return false;
        };
        let Ok(sig) = <[u8; 64]>::try_from(self.sig.as_slice()) else {
            return false;
        };
        vk.verify(&self.record.canonical_bytes(), &Signature::from_bytes(&sig))
            .is_ok()
    }
}

impl KbCollectionDoc {
    /// Add a signed name record. Returns the encoded update. Adding is all a
    /// writer can do: which record counts is decided on read.
    pub fn put_signed_name(&mut self, s: &SignedKbName) -> Vec<u8> {
        let root = self.doc.get_or_insert_map(COLLECTION_MAP);
        let mut txn = self.doc.transact_mut();
        let names = match root.get(&txn, COLL_SIGNED_NAMES_KEY) {
            Some(Out::YMap(m)) => m,
            _ => root.insert(&mut txn, COLL_SIGNED_NAMES_KEY, MapPrelim::default()),
        };
        let rec: MapRef = names.insert(&mut txn, s.key(), MapPrelim::default());
        rec.insert(&mut txn, NAME_KBID_KEY, s.record.kb_id.as_str());
        rec.insert(&mut txn, NAME_NAME_KEY, s.record.name.as_str());
        rec.insert(&mut txn, NAME_AUTHOR_KEY, s.record.author.as_str());
        rec.insert(&mut txn, NAME_ISSUED_KEY, s.record.issued_at.to_string());
        rec.insert(&mut txn, NAME_SIG_KEY, hex::encode(&s.sig));
        rec.insert(&mut txn, NAME_PUBKEY_KEY, hex::encode(s.author_pubkey));
        txn.encode_update_v1()
    }

    /// Every decodable name record, verified or not, in no particular order.
    pub fn signed_names(&self) -> Vec<SignedKbName> {
        let root = self.doc.get_or_insert_map(COLLECTION_MAP);
        let txn = self.doc.transact();
        let Some(Out::YMap(names)) = root.get(&txn, COLL_SIGNED_NAMES_KEY) else {
            return Vec::new();
        };
        names
            .iter(&txn)
            .filter_map(|(_, v)| match v {
                Out::YMap(rec) => decode_name(&rec, &txn),
                _ => None,
            })
            .collect()
    }

    /// The name the owner signed last, for the KB `kb_id`, under the trust
    /// root `anchor` (the owner's genesis key). `None` when no record counts.
    pub fn owner_signed_name(&self, kb_id: &str, anchor: &[u8; 32]) -> Option<String> {
        self.owner_signed_name_record(kb_id, anchor)
            .map(|s| s.record.name)
    }

    /// The record [`owner_signed_name`](Self::owner_signed_name) reads.
    pub fn owner_signed_name_record(&self, kb_id: &str, anchor: &[u8; 32]) -> Option<SignedKbName> {
        let ops = self.oplog_ops(kb_id);
        self.signed_names()
            .into_iter()
            .filter(|s| {
                s.record.kb_id == kb_id
                    && check_kb_name(&s.record.name).is_ok()
                    && s.verifies()
                    && is_owner_principal(&ops, anchor, &s.record.author)
            })
            .max_by(|a, b| (a.record.issued_at, a.key()).cmp(&(b.record.issued_at, b.key())))
    }
}

/// Decode one record; `None` when a field is missing or malformed.
fn decode_name(rec: &MapRef, txn: &impl ReadTxn) -> Option<SignedKbName> {
    let get = |k: &str| rec.get(txn, k).map(|v| v.to_string(txn));
    Some(SignedKbName {
        record: KbNameRecord {
            kb_id: get(NAME_KBID_KEY)?,
            name: get(NAME_NAME_KEY)?,
            author: get(NAME_AUTHOR_KEY)?,
            issued_at: get(NAME_ISSUED_KEY)?.parse().ok()?,
        },
        sig: hex::decode(get(NAME_SIG_KEY)?).ok()?,
        author_pubkey: hex::decode(get(NAME_PUBKEY_KEY)?).ok()?.try_into().ok()?,
    })
}

#[cfg(test)]
#[path = "collection_name_tests.rs"]
mod tests;
