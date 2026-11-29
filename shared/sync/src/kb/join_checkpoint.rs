//! ADR-036 Amendment 3 (#727 part 3b): the owner-signed checkpoint a mesh
//! `kb/join` reply carries.
//!
//! The join snapshot is merged state, not ops: the WAL keeps no signatures, so
//! the ops that built it are not there to send. So the owner signs the state it
//! serves, the node list and, per node, what its state is ([`Entry`]), under
//! the key the joiner anchored the KB to. The joiner checks every node, on a
//! scratch copy holding only the owner's state, before merging anything.
//!
//! ```text
//! maecheckpoint/v1 \0 kb_id \0 epoch \0 issued_at \0 list_digest \0 collection_digest \0 entries_digest \0
//! ```
//!
//! Pure: no I/O. The daemon builds one on the owner side and checks it on the
//! joiner's (`daemon/src/join_checkpoint.rs`).

use std::collections::BTreeMap;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use yrs::updates::decoder::Decode;
use yrs::{ReadTxn, Transact, Update};

use super::KbNodeDoc;

/// A canonical yrs snapshot: the state vector and the delete set, clients in
/// order and each client's deleted ranges sorted and merged, so two documents
/// holding the same items encode the same bytes whatever their history.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub sv: BTreeMap<u64, u32>,
    pub ds: BTreeMap<u64, Vec<(u32, u32)>>,
}

impl Snapshot {
    /// The snapshot of the document `state` encodes.
    pub fn of(state: &[u8]) -> Result<Self, CheckpointError> {
        let doc = crate::text::new_doc();
        if !state.is_empty() {
            let u = Update::decode_v1(state).map_err(|e| CheckpointError::State(e.to_string()))?;
            doc.transact_mut()
                .apply_update(u)
                .map_err(|e| CheckpointError::State(e.to_string()))?;
        }
        let snap = doc.transact().snapshot();
        let sv = snap.state_map.iter().map(|(c, k)| (c.get(), *k)).collect();
        let mut ds: BTreeMap<u64, Vec<(u32, u32)>> = BTreeMap::new();
        for (client, ranges) in snap.delete_set.iter() {
            let mut rs: Vec<(u32, u32)> = ranges.iter().map(|r| (r.start, r.end)).collect();
            rs.sort();
            let mut merged: Vec<(u32, u32)> = Vec::new();
            for (s, e) in rs {
                match merged.last_mut() {
                    Some(last) if s <= last.1 => last.1 = last.1.max(e),
                    _ => merged.push((s, e)),
                }
            }
            if !merged.is_empty() {
                ds.insert(client.get(), merged);
            }
        }
        Ok(Snapshot { sv, ds })
    }

    /// Whether this snapshot holds everything `held` does: every client's
    /// clock at least as far, and every deleted range within this one's. A
    /// joiner whose node `held` is covered by the owner's contributed nothing
    /// the owner has not seen.
    pub fn covers(&self, held: &Snapshot) -> bool {
        let clocks = held
            .sv
            .iter()
            .all(|(c, k)| self.sv.get(c).is_some_and(|mine| mine >= k));
        let deletions = held.ds.iter().all(|(c, ranges)| {
            let mine = self.ds.get(c).map(Vec::as_slice).unwrap_or(&[]);
            ranges
                .iter()
                .all(|(s, e)| mine.iter().any(|(ms, me)| ms <= s && e <= me))
        });
        clocks && deletions
    }

    /// The canonical bytes: `sv` then `ds`, each count-prefixed, little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend((self.sv.len() as u64).to_le_bytes());
        for (c, k) in &self.sv {
            out.extend(c.to_le_bytes());
            out.extend(k.to_le_bytes());
        }
        out.extend((self.ds.len() as u64).to_le_bytes());
        for (c, ranges) in &self.ds {
            out.extend(c.to_le_bytes());
            out.extend((ranges.len() as u64).to_le_bytes());
            for (s, e) in ranges {
                out.extend(s.to_le_bytes());
                out.extend(e.to_le_bytes());
            }
        }
        out
    }

    /// The inverse of [`Self::encode`]; `None` for bytes it did not make.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        let mut sv = BTreeMap::new();
        for _ in 0..r.u64()? {
            sv.insert(r.u64()?, r.u32()?);
        }
        let mut ds = BTreeMap::new();
        for _ in 0..r.u64()? {
            let c = r.u64()?;
            let n = r.u64()?;
            let mut ranges = Vec::new();
            for _ in 0..n {
                ranges.push((r.u32()?, r.u32()?));
            }
            ds.insert(c, ranges);
        }
        let snap = Snapshot { sv, ds };
        (r.0.is_empty() && snap.encode() == bytes).then_some(snap)
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;
        head.try_into().ok()
    }
    fn u64(&mut self) -> Option<u64> {
        self.take::<8>().map(u64::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take::<4>().map(u32::from_le_bytes)
    }
}

/// What a checkpoint says of one node's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub node_id: String,
    /// [`KbNodeDoc::checkpoint_digest`]: a plaintext node's content.
    pub node_digest: [u8; 32],
    /// [`crate::op_set::entries_digest`]: an E2E node's sealed ops.
    pub opset_digest: [u8; 32],
    pub snapshot: Snapshot,
}

impl Entry {
    /// The entry for node `node_id` whose document `state` encodes. Signs
    /// both readings for every node (Amendment 3 H1), so no one has to decide
    /// which kind it is. Closure is the joiner's to check, not this.
    pub fn of(node_id: &str, state: &[u8]) -> Result<Self, CheckpointError> {
        let doc =
            KbNodeDoc::from_bytes(state).map_err(|e| CheckpointError::State(e.to_string()))?;
        let opset_digest = crate::op_set::entries_digest(state)
            .map_err(|e| CheckpointError::State(format!("{e:?}")))?;
        Ok(Entry {
            node_id: node_id.to_string(),
            node_digest: doc.checkpoint_digest(),
            opset_digest,
            snapshot: Snapshot::of(state)?,
        })
    }

    fn put(&self, h: &mut Sha256) {
        let snap = self.snapshot.encode();
        for b in [
            self.node_id.as_bytes(),
            &self.node_digest,
            &self.opset_digest,
            &snap,
        ] {
            h.update((b.len() as u64).to_le_bytes());
            h.update(b);
        }
    }
}

/// SHA-256 of a collection state exactly as served.
pub fn collection_digest(collection_state: &[u8]) -> [u8; 32] {
    Sha256::digest(collection_state).into()
}

/// The update that takes a document holding `sv` to the one `state` encodes,
/// computed from `state` itself, so a diff and the state it is checked against
/// are one reading of the document.
pub fn diff_since(state: &[u8], sv: &[u8]) -> Result<Vec<u8>, CheckpointError> {
    let doc = crate::text::new_doc();
    let bad = |e: String| CheckpointError::State(e);
    if !state.is_empty() {
        let u = Update::decode_v1(state).map_err(|e| bad(e.to_string()))?;
        doc.transact_mut()
            .apply_update(u)
            .map_err(|e| bad(e.to_string()))?;
    }
    let sv = yrs::StateVector::decode_v1(sv).map_err(|e| bad(e.to_string()))?;
    let diff = doc.transact().encode_state_as_update_v1(&sv);
    Ok(diff)
}

/// SHA-256 over a node list (id to title), sorted by id, each field
/// NUL-terminated.
pub fn list_digest(nodes: &BTreeMap<String, String>) -> [u8; 32] {
    let mut h = Sha256::new();
    for (id, title) in nodes {
        h.update(id.as_bytes());
        h.update([0]);
        h.update(title.as_bytes());
        h.update([0]);
    }
    h.finalize().into()
}

/// A join reply's checkpoint, before or after signing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinCheckpoint {
    pub kb_id: String,
    /// The joiner's epoch in the KB, as the reply reports it.
    pub epoch: u64,
    /// The owner's clock, in seconds.
    pub issued_at: u64,
    pub list_digest: [u8; 32],
    /// SHA-256 of the collection state exactly as served, so the roster, the
    /// policy and the op-log under the same node list are signed too.
    pub collection_digest: [u8; 32],
    /// One per node in the reply, sorted by node id.
    pub entries: Vec<Entry>,
}

impl JoinCheckpoint {
    pub fn entries_digest(&self) -> [u8; 32] {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        entries.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        let mut h = Sha256::new();
        h.update((entries.len() as u64).to_le_bytes());
        for e in entries {
            e.put(&mut h);
        }
        h.finalize().into()
    }

    /// The signed message. A NUL inside `kb_id` would let two KBs share one;
    /// such an id is refused by [`Self::sign`] and never verifies.
    pub fn canonical_bytes(&self) -> Option<Vec<u8>> {
        if self.kb_id.is_empty() || self.kb_id.contains('\0') {
            return None;
        }
        let mut out = b"maecheckpoint/v1\0".to_vec();
        for field in [
            self.kb_id.clone(),
            self.epoch.to_string(),
            self.issued_at.to_string(),
            hex::encode(self.list_digest),
            hex::encode(self.collection_digest),
            hex::encode(self.entries_digest()),
        ] {
            out.extend(field.as_bytes());
            out.push(0);
        }
        Some(out)
    }

    pub fn sign(&self, secret: &[u8; 32]) -> Option<[u8; 64]> {
        let msg = self.canonical_bytes()?;
        Some(SigningKey::from_bytes(secret).sign(&msg).to_bytes())
    }

    /// Whether `sig` is the holder of `pubkey`'s signature over this
    /// checkpoint. The caller supplies the key it anchored the KB to, never
    /// one the reply names.
    pub fn verify(&self, sig: &[u8], pubkey: &[u8; 32]) -> bool {
        let (Some(msg), Ok(vk), Ok(sig)) = (
            self.canonical_bytes(),
            VerifyingKey::from_bytes(pubkey),
            <[u8; 64]>::try_from(sig),
        ) else {
            return false;
        };
        vk.verify(&msg, &Signature::from_bytes(&sig)).is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointError {
    /// A document state that does not decode.
    State(String),
}

impl std::fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckpointError::State(e) => write!(f, "a node state that does not decode: {e}"),
        }
    }
}

#[cfg(test)]
#[path = "tests/join_checkpoint_tests.rs"]
mod tests;
