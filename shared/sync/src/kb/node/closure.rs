//! ADR-036 Amendment 3 (#727 part 3b): what a join checkpoint reads of a node
//! document, and what it does not.
//!
//! A checkpoint signs two readings of each node: its node digest (everything
//! `materialize` yields, and the legacy `meta` map, which it does not) and its
//! op-set digest (an E2E node's sealed ops). The signed snapshot pins clocks,
//! not content, so anything in the document that neither reading reads could
//! be swapped under the same clocks and nothing signed would move. A joiner
//! therefore refuses a node holding any such content ([`unread_content`]).
//!
//! Unlike `field_types`, which leaves an unknown key alone so a newer writer
//! never trips an older daemon, this is closed: a key a newer schema adds is
//! refused by an older joiner, so a schema addition reaches joiners before any
//! owner writes it (Amendment 3 H2).
//!
//! [`unread_content`]: KbNodeDoc::unread_content

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use yrs::types::text::YChange;
use yrs::{Any, Map, Out, ReadTxn, Text, Transact};

use super::field_types::{SCALARS, STRING_ARRAYS, TEXTS};
use super::KbNodeDoc;

/// The roots a checkpoint reads: the node's fields, its attachments
/// (ADR-115 D4) and, for an E2E node, its op-set (ADR-037).
pub const READ_ROOTS: [&str; 3] = ["node", "attachments", "ops"];
/// The `node` map's keys holding maps, read whole.
const MAPS: [&str; 3] = ["props", "meta", "org_header"];
const ORG_HEADER_KEYS: [&str; 3] = ["property_order", "has_title_line", "has_filetags_line"];
const ATTACHMENT_FIELDS: [&str; 3] = ["sha256", "size", "media_type"];

impl KbNodeDoc {
    /// Everything in this document that neither of a checkpoint's readings
    /// reads, named (`root:x`, `node:x`, `org_header:x`, `attachment:NAME:x`,
    /// `formatted:x`, `mistyped:x`). Empty for a document the checkpoint
    /// covers whole.
    pub fn unread_content(&self) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self
            .field_type_violations()
            .into_iter()
            .map(|k| format!("mistyped:{k}"))
            .collect();
        let txn = self.doc.transact();
        for (name, _) in txn.root_refs() {
            if !READ_ROOTS.contains(&name) {
                out.insert(format!("root:{name}"));
            }
        }
        if let Some(node) = txn.get_map("node") {
            for (k, v) in node.iter(&txn) {
                unread_in_node(&txn, (k, &v), &mut out);
            }
        }
        if let Some(att) = txn.get_map("attachments") {
            for (name, v) in att.iter(&txn) {
                for f in attachment_fields(&txn, &v) {
                    if !ATTACHMENT_FIELDS.contains(&f.as_str()) {
                        out.insert(format!("attachment:{name}:{f}"));
                    }
                }
            }
        }
        out
    }

    /// ADR-036 Amendment 3 H1: the node digest a join checkpoint signs.
    /// SHA-256 over everything `materialize` yields (its full digest) and the
    /// `meta` map's entries, sorted by key, which `materialize` does not read.
    ///
    /// @ai-caution: [protocol] Owners and joiners must agree on these bytes:
    /// any change to this encoding, or to `MaterializedNode::digest`'s, makes
    /// every join between builds disagree and be refused. It is a protocol
    /// change, rolled out like a schema addition; the golden test in
    /// `join_checkpoint_tests` pins it.
    pub fn checkpoint_digest(&self) -> [u8; 32] {
        let materialized = self.materialize().digest();
        let txn = self.doc.transact();
        let mut meta: Vec<(String, String)> =
            match txn.get_map("node").and_then(|n| n.get(&txn, "meta")) {
                Some(Out::YMap(m)) => m
                    .iter(&txn)
                    .map(|(k, v)| (k.to_string(), v.to_string(&txn)))
                    .collect(),
                _ => Vec::new(),
            };
        meta.sort();
        let mut h = Sha256::new();
        let mut put = |b: &[u8]| {
            h.update((b.len() as u64).to_le_bytes());
            h.update(b);
        };
        put(b"maecheckpoint-node/v1");
        put(&materialized);
        put(&(meta.len() as u64).to_le_bytes());
        for (k, v) in &meta {
            put(k.as_bytes());
            put(v.as_bytes());
        }
        h.finalize().into()
    }
}

/// What the `node` map's key `k` holds that no reading reads: the key itself
/// when unknown, formatting or embeds in a text, an unknown `org_header` key.
fn unread_in_node<T: ReadTxn>(txn: &T, (k, v): (&str, &Out), out: &mut BTreeSet<String>) {
    let known = TEXTS.contains(&k)
        || STRING_ARRAYS.contains(&k)
        || SCALARS.contains(&k)
        || MAPS.contains(&k);
    if !known {
        out.insert(format!("node:{k}"));
        return;
    }
    match (v, k) {
        (Out::YText(t), _) => {
            // `get_string` drops formatting and embeds.
            let plain = t
                .diff(txn, YChange::identity)
                .iter()
                .all(|d| d.attributes.is_none() && matches!(d.insert, Out::Any(Any::String(_))));
            if !plain {
                out.insert(format!("formatted:{k}"));
            }
        }
        // `meta` is read through `to_string`, which flattens a nested type:
        // only a plain string is what the digest reads.
        (Out::YMap(m), "meta") => {
            for (mk, mv) in m.iter(txn) {
                if !matches!(mv, Out::Any(Any::String(_))) {
                    out.insert(format!("mistyped:meta:{mk}"));
                }
            }
        }
        (Out::YMap(m), "org_header") => {
            for (hk, _) in m.iter(txn) {
                if !ORG_HEADER_KEYS.contains(&hk) {
                    out.insert(format!("org_header:{hk}"));
                }
            }
        }
        _ => {}
    }
}

/// The field names of one attachment entry, as an `Any` map or a shared one.
fn attachment_fields<T: ReadTxn>(txn: &T, v: &Out) -> Vec<String> {
    match v {
        Out::Any(Any::Map(m)) => m.keys().cloned().collect(),
        Out::YMap(m) => m.keys(txn).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}
