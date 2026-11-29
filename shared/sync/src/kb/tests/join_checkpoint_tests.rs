//! ADR-036 Amendment 3: the checkpoint's signed message, each reading's
//! digest, the closure check and snapshot coverage. Tampering is done the way
//! a relay would: on the document's yrs state, not through the node API.

use super::*;
use crate::kb::KbNodeDoc;
use std::collections::{BTreeMap, HashMap};
use yrs::updates::decoder::Decode;
use yrs::{Any, Doc, Map, ReadTxn, StateVector, Text, Transact, Update};

fn node(client: u64) -> KbNodeDoc {
    KbNodeDoc::new_with_client_id_created_at(
        "n1",
        "Title",
        "Body text.",
        &["t".into()],
        client,
        1_700_000_000,
    )
}

/// `state` decoded into a plain yrs document, `edit` applied, re-encoded.
fn tampered(state: &[u8], edit: impl FnOnce(&Doc)) -> Vec<u8> {
    let doc = crate::text::new_doc_with_client_id(4242);
    doc.transact_mut()
        .apply_update(Update::decode_v1(state).unwrap())
        .unwrap();
    edit(&doc);
    let out = doc
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    out
}

fn entry(state: &[u8]) -> Entry {
    Entry::of("n1", state).unwrap()
}

fn checkpoint(entries: Vec<Entry>) -> JoinCheckpoint {
    let mut list = BTreeMap::new();
    list.insert("n1".to_string(), "Title".to_string());
    JoinCheckpoint {
        kb_id: "kb-x".into(),
        epoch: 3,
        issued_at: 1_790_000_000,
        list_digest: list_digest(&list),
        collection_digest: collection_digest(b"collection"),
        entries,
    }
}

fn key(seed: u8) -> ([u8; 32], [u8; 32]) {
    let secret = [seed; 32];
    let public = ed25519_dalek::SigningKey::from_bytes(&secret)
        .verifying_key()
        .to_bytes();
    (secret, public)
}

#[test]
fn a_checkpoint_verifies_only_as_signed_and_only_under_its_key() {
    let (secret, public) = key(7);
    let (_, other) = key(8);
    let cp = checkpoint(vec![entry(&node(1).encode_state())]);
    let sig = cp.sign(&secret).unwrap();
    assert!(cp.verify(&sig, &public));
    assert!(!cp.verify(&sig, &other), "another key");
    let mut changed = vec![];
    let mut c = cp.clone();
    c.kb_id = "kb-y".into();
    changed.push(("kb_id", c));
    let mut c = cp.clone();
    c.epoch = 2;
    changed.push(("epoch", c));
    let mut c = cp.clone();
    c.issued_at -= 1;
    changed.push(("issued_at", c));
    let mut c = cp.clone();
    c.list_digest[0] ^= 1;
    changed.push(("list", c));
    let mut c = cp.clone();
    c.collection_digest[0] ^= 1;
    changed.push(("collection", c));
    let mut c = cp.clone();
    c.entries[0].node_digest[0] ^= 1;
    changed.push(("node digest", c));
    let mut c = cp.clone();
    c.entries[0].opset_digest[31] ^= 1;
    changed.push(("op-set digest", c));
    let mut c = cp.clone();
    c.entries[0].snapshot.sv.insert(99, 1);
    changed.push(("snapshot", c));
    let mut c = cp.clone();
    c.entries.clear();
    changed.push(("no entries", c));
    for (what, c) in changed {
        assert!(!c.verify(&sig, &public), "{what}");
    }
    let mut nul = cp.clone();
    nul.kb_id = "kb\0x".into();
    assert!(nul.sign(&secret).is_none() && !nul.verify(&sig, &public));
}

/// The entry is a function of the document's content and items, not of how
/// it was encoded or in what order its updates arrived.
#[test]
fn an_entry_does_not_depend_on_the_encoding_or_the_arrival_order() {
    let mut a = node(1);
    let u1 = a.set_title("Second");
    let u2 = a.set_body("Edited.");
    let base = node(1).encode_state();
    let mut b = KbNodeDoc::from_bytes(&base).unwrap();
    b.apply_update(&u2).unwrap();
    b.apply_update(&u1).unwrap();
    assert_eq!(entry(&a.encode_state()), entry(&b.encode_state()));
    assert_eq!(entry(&a.encode_state()), entry(&a.encode()));
}

/// One edit to a node.
type Edit = Box<dyn Fn(&mut KbNodeDoc)>;

#[test]
fn the_node_digest_moves_with_every_field_a_reader_sees_and_with_meta() {
    let base = node(1);
    let d0 = base.checkpoint_digest();
    let mut seen = vec![d0];
    let mut edits: Vec<(&str, Edit)> = vec![
        ("title", Box::new(|n| drop(n.set_title("T2")))),
        ("body", Box::new(|n| drop(n.set_body("B2")))),
        ("tags", Box::new(|n| drop(n.set_tags(&["u".into()])))),
        ("kind", Box::new(|n| drop(n.set_kind(Some("task"))))),
        (
            "props",
            Box::new(|n| {
                let mut p = HashMap::new();
                p.insert("K".to_string(), "v".to_string());
                drop(n.set_properties(&p));
            }),
        ),
        ("meta", Box::new(|n| drop(n.set_meta("legacy", "x")))),
    ];
    // A meta value changed under the same key: the count alone cannot show it.
    let mut x = node(1);
    let _ = x.set_meta("legacy", "x");
    let mut y = node(1);
    let _ = y.set_meta("legacy", "y");
    assert_ne!(x.checkpoint_digest(), y.checkpoint_digest(), "a meta value");
    for (what, edit) in edits.drain(..) {
        let mut n = node(1);
        edit(&mut n);
        let d = n.checkpoint_digest();
        assert!(!seen.contains(&d), "{what} did not move the node digest");
        seen.push(d);
    }
}

/// An E2E node's sealed ops are bound by what is stored, not by the op ids:
/// a blob swapped under an unchanged op id moves the digest.
#[test]
fn the_op_set_digest_binds_each_stored_blob_not_its_op_id() {
    let empty = crate::op_set::entries_digest(&[]).unwrap();
    assert_eq!(
        Entry::of("n1", &node(1).encode_state())
            .unwrap()
            .opset_digest,
        empty,
        "a plaintext node digests the empty set"
    );
    let key = crate::content_crypto::ContentKey::generate();
    let (op_id, sealed) = crate::op_set::seal_op(&[], &key, b"plaintext update", 77).unwrap();
    let state = crate::op_set::merge(&[], &sealed).unwrap();
    let real = crate::op_set::entries_digest(&state).unwrap();
    assert_ne!(real, empty);
    let swapped = tampered(&state, |doc| {
        let ops = doc.get_or_insert_map("ops");
        let mut txn = doc.transact_mut();
        ops.insert(&mut txn, op_id.as_str(), "c3dhcHBlZA==");
    });
    assert_eq!(
        crate::op_set::op_ids(&swapped),
        crate::op_set::op_ids(&state),
        "the same op ids"
    );
    assert_ne!(crate::op_set::entries_digest(&swapped).unwrap(), real);
}

#[test]
fn a_node_with_content_neither_reading_reads_is_named() {
    let state = node(1).encode_state();
    let doc = KbNodeDoc::from_bytes(&state).unwrap();
    assert!(
        doc.unread_content().is_empty(),
        "{:?}",
        doc.unread_content()
    );
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "root:extra",
            tampered(&state, |d| {
                let m = d.get_or_insert_map("extra");
                let mut t = d.transact_mut();
                m.insert(&mut t, "k", "v");
            }),
        ),
        (
            "node:hidden",
            tampered(&state, |d| {
                let m = d.get_or_insert_map("node");
                let mut t = d.transact_mut();
                m.insert(&mut t, "hidden", "v");
            }),
        ),
        (
            "formatted:body",
            tampered(&state, |d| {
                let m = d.get_or_insert_map("node");
                let mut t = d.transact_mut();
                let Some(yrs::Out::YText(body)) = m.get(&t, "body") else {
                    panic!("body");
                };
                let mut attrs = HashMap::new();
                attrs.insert("bold".into(), Any::Bool(true));
                body.format(&mut t, 0, 4, attrs.into_iter().collect());
            }),
        ),
        (
            "mistyped:meta:nested",
            tampered(&state, |d| {
                let m = d.get_or_insert_map("node");
                let mut t = d.transact_mut();
                let Some(yrs::Out::YMap(meta)) = m.get(&t, "meta") else {
                    panic!("meta");
                };
                meta.insert(&mut t, "nested", yrs::TextPrelim::new("hidden"));
            }),
        ),
        (
            "mistyped:title",
            tampered(&state, |d| {
                let m = d.get_or_insert_map("node");
                let mut t = d.transact_mut();
                m.insert(&mut t, "title", "a plain string, not a text");
            }),
        ),
    ];
    for (want, bytes) in cases {
        let got = KbNodeDoc::from_bytes(&bytes).unwrap().unread_content();
        assert!(got.contains(want), "{want}: {got:?}");
    }
    // An E2E node's op-set is read whole.
    let key = crate::content_crypto::ContentKey::generate();
    let (_, sealed) = crate::op_set::seal_op(&[], &key, b"x", 5).unwrap();
    let opset = crate::op_set::merge(&[], &sealed).unwrap();
    let got = KbNodeDoc::from_bytes(&opset).unwrap().unread_content();
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn a_snapshot_covers_what_the_owner_holds_and_not_a_joiners_unsent_change() {
    let mut owner = node(1);
    let shared = owner.encode_state();
    let _ = owner.set_body("The owner edited it.");
    let owner_snap = Snapshot::of(&owner.encode_state()).unwrap();
    assert!(
        owner_snap.covers(&Snapshot::of(&shared).unwrap()),
        "older state"
    );

    let mut edited = KbNodeDoc::from_bytes_with_client_id(&shared, 9).unwrap();
    let _ = edited.set_title("Joiner's edit");
    assert!(!owner_snap.covers(&Snapshot::of(&edited.encode_state()).unwrap()));

    // A deletion advances no state vector; only the delete set shows it.
    let deleted = tampered(&shared, |d| {
        let m = d.get_or_insert_map("node");
        let mut t = d.transact_mut();
        let Some(yrs::Out::YText(body)) = m.get(&t, "body") else {
            panic!("body");
        };
        body.remove_range(&mut t, 0, 4);
    });
    let del = Snapshot::of(&deleted).unwrap();
    let base = Snapshot::of(&shared).unwrap();
    assert_eq!(del.sv, base.sv, "no clock moved");
    assert!(!base.covers(&del), "but the deletion is not covered");
    assert!(del.covers(&base));
}

#[test]
fn a_snapshot_round_trips_and_refuses_bytes_it_did_not_make() {
    let mut n = node(1);
    let _ = n.set_body("x");
    let s = Snapshot::of(&n.encode_state()).unwrap();
    let bytes = s.encode();
    assert_eq!(Snapshot::decode(&bytes), Some(s));
    assert_eq!(Snapshot::decode(&bytes[..bytes.len() - 1]), None);
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(Snapshot::decode(&longer), None);
}

/// The encoding is protocol (Amendment 3 H1): owners and joiners on
/// different builds must compute the same bytes, or every join is refused.
/// A change to any of these values is a protocol change, rolled out like a
/// schema addition, never a test to re-bless.
#[test]
fn the_digest_encodings_are_pinned() {
    let n = node(1);
    let mut list = BTreeMap::new();
    list.insert("n1".to_string(), "Title".to_string());
    list.insert("n2".to_string(), String::new());
    let mut opset = crate::text::new_doc_with_client_id(11);
    {
        let ops = opset.get_or_insert_map("ops");
        let mut t = opset.transact_mut();
        ops.insert(&mut t, "op-a", "AAEC");
        ops.insert(&mut t, "op-b", "not base64!");
    }
    let opset_state = opset
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    let _ = &mut opset;
    let got = (
        hex::encode(n.checkpoint_digest()),
        hex::encode(crate::op_set::entries_digest(&opset_state).unwrap()),
        hex::encode(list_digest(&list)),
    );
    assert_eq!(
        got,
        (
            "da694949f9f44a9264e966bd9552282b3907e477619dfeb993528d2ef6788451".to_string(),
            "9c1eb823599c2c6c4a776a8d3c570ce7b8af50789861bc73a7d841afb7a905b8".to_string(),
            "dbd3da50235784fefb8f6f92c44624d7f1e5a8d409eb147c6e49e7f1d3a477f4".to_string()
        )
    );
}

/// A diff computed from a state takes a document holding the older state
/// vector to exactly that state.
#[test]
fn a_diff_since_a_state_vector_reaches_the_state_it_was_computed_from() {
    let old = node(1).encode_state();
    let mut n = node(1);
    let _ = n.set_body("Moved on.");
    let new = n.encode_state();
    let sv = KbNodeDoc::from_bytes(&old).unwrap().state_vector();
    let diff = diff_since(&new, &sv).unwrap();
    let mut joiner = KbNodeDoc::from_bytes(&old).unwrap();
    joiner.apply_update(&diff).unwrap();
    assert_eq!(entry(&joiner.encode_state()), entry(&new));
}
