//! A signed request to restore a node to an earlier version (ADR-116
//! Amendment 2, R1): signed by the requesting member's key, under its own
//! domain tag so it cannot stand for a content or manifest op, or they for it.
//! The daemon applies the restored content as its own write; this signature
//! is what lets a reviewer verify who asked for it.
//!
//! @ai-caution: [security] `canonical_bytes` is a wire format: every signed
//! rollback request ever stored in a node's history verifies against it. A
//! change is a new tag (`maerollback/v2`), never an edit of this one.
//! `tests::the_canonical_bytes_and_signature_are_pinned` holds the vector.

use crate::member::{fingerprint, MemberKey};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

/// The domain tag that opens [`RollbackOp::canonical_bytes`], distinct from
/// `maecontent/v1` and `maemanifest/v1`.
pub const ROLLBACK_OP_DOMAIN: &str = "maerollback/v1";

/// A signed restore request's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackOp {
    pub kb_id: String,
    pub node_id: String,
    /// The version to restore.
    pub seq: u64,
    /// The latest version the requester saw: the daemon refuses the request
    /// once a later one exists, so a restore never lands on a state its
    /// author did not see.
    pub base_seq: u64,
    /// The fingerprint of the signing key.
    pub author: String,
    /// The author's ADR-023 epoch in the KB.
    pub epoch: u64,
    /// Unix seconds. The daemon accepts it only within its request window.
    pub issued_at: u64,
}

/// Why a header cannot be encoded unambiguously or names no real restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackHeaderError {
    EmptyField(&'static str),
    NulInField(&'static str),
    /// `seq` is 0, or not before `base_seq` (restoring the latest version
    /// changes nothing).
    SeqNotBeforeBase,
}

impl std::fmt::Display for RollbackHeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RollbackHeaderError::EmptyField(k) => write!(f, "{k} is empty"),
            RollbackHeaderError::NulInField(k) => write!(f, "{k} contains a NUL byte"),
            RollbackHeaderError::SeqNotBeforeBase => {
                f.write_str("seq must be at least 1 and before base_seq")
            }
        }
    }
}

impl std::error::Error for RollbackHeaderError {}

impl RollbackOp {
    /// The exact bytes signed and verified: the domain tag and every field,
    /// each NUL-terminated. NUL is refused in every text field, so the
    /// separation is unambiguous.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        for s in [
            ROLLBACK_OP_DOMAIN,
            &self.kb_id,
            &self.node_id,
            &self.seq.to_string(),
            &self.base_seq.to_string(),
            &self.author,
            &self.epoch.to_string(),
            &self.issued_at.to_string(),
        ] {
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
        b
    }

    /// Whether every field can be encoded unambiguously and names a restore;
    /// [`verify`](Self::verify) refuses a header that fails it.
    pub fn check(&self) -> Result<(), RollbackHeaderError> {
        for (name, v) in [("kb_id", &self.kb_id), ("node_id", &self.node_id)] {
            if v.is_empty() {
                return Err(RollbackHeaderError::EmptyField(name));
            }
        }
        for (name, v) in [
            ("kb_id", &self.kb_id),
            ("node_id", &self.node_id),
            ("author", &self.author),
        ] {
            if v.as_bytes().contains(&0) {
                return Err(RollbackHeaderError::NulInField(name));
            }
        }
        if self.seq == 0 || self.seq >= self.base_seq {
            return Err(RollbackHeaderError::SeqNotBeforeBase);
        }
        Ok(())
    }

    /// A header authored by `key`: the author is the key's own fingerprint.
    pub fn for_key(
        key: &MemberKey,
        kb_id: &str,
        node_id: &str,
        seq: u64,
        base_seq: u64,
        epoch: u64,
        issued_at: u64,
    ) -> Self {
        RollbackOp {
            kb_id: kb_id.to_string(),
            node_id: node_id.to_string(),
            seq,
            base_seq,
            author: key.fingerprint(),
            epoch,
            issued_at,
        }
    }

    /// Sign with a held member key.
    pub fn sign_with(&self, key: &MemberKey) -> [u8; 64] {
        key.sign(&self.canonical_bytes())
    }

    /// Sign with the author's Ed25519 seed (the editor path).
    pub fn sign(&self, secret: &[u8; 32]) -> Vec<u8> {
        SigningKey::from_bytes(secret)
            .sign(&self.canonical_bytes())
            .to_bytes()
            .to_vec()
    }

    /// Whether `sig` is `author_pubkey`'s signature over this header, and that
    /// key's fingerprint is the author. A header failing [`check`](Self::check)
    /// never verifies.
    pub fn verify(&self, sig: &[u8], author_pubkey: &[u8; 32]) -> bool {
        if self.check().is_err() || fingerprint(author_pubkey) != self.author {
            return false;
        }
        let Ok(vk) = VerifyingKey::from_bytes(author_pubkey) else {
            return false;
        };
        let Ok(arr) = <[u8; 64]>::try_from(sig) else {
            return false;
        };
        vk.verify(&self.canonical_bytes(), &Signature::from_bytes(&arr))
            .is_ok()
    }
}

#[cfg(test)]
#[path = "rollback_op_tests.rs"]
mod tests;
