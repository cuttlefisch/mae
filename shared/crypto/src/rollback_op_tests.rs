use super::*;
use crate::content_op::ContentOp;
use crate::manifest_op::{ManifestAction, ManifestOp};

fn key() -> MemberKey {
    MemberKey::from_seed(&[0x5a; 32])
}

fn op(k: &MemberKey) -> RollbackOp {
    RollbackOp::for_key(k, "kb-alpha", "concept:buffer", 3, 12, 7, 1_790_000_000)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The vector every signer (the browser's WASM, the editor) and the daemon
/// share.
#[test]
fn the_canonical_bytes_and_signature_are_pinned() {
    let k = key();
    let o = op(&k);
    let mut want = b"maerollback/v1\0kb-alpha\0concept:buffer\x003\x0012\0".to_vec();
    want.extend_from_slice(k.fingerprint().as_bytes());
    want.extend_from_slice(b"\x007\x001790000000\0");
    assert_eq!(o.canonical_bytes(), want);
    let sig = o.sign_with(&k);
    assert_eq!(sig.to_vec(), o.sign(&[0x5a; 32]));
    assert_eq!(hex(&sig), PINNED_SIG, "the pinned signature moved");
}

const PINNED_SIG: &str = "7e49f96717f1e2b2abe8c957bcc66c6a144781cc8692983c568c033842ea93f7fb6365355cea1a9910ebc7d26912f9093c55c618018c1de0b36def70afd0bb01";

/// Any change to a field, another key, or a claimed author fails.
#[test]
fn a_signature_verifies_only_for_its_exact_request_and_key() {
    let k = key();
    let other = MemberKey::from_seed(&[0x11; 32]);
    let o = op(&k);
    let sig = o.sign_with(&k);
    assert!(o.verify(&sig, &k.public_key()));
    let changed = [
        RollbackOp {
            kb_id: "kb-beta".into(),
            ..o.clone()
        },
        RollbackOp {
            node_id: "concept:other".into(),
            ..o.clone()
        },
        RollbackOp {
            seq: 4,
            ..o.clone()
        },
        RollbackOp {
            base_seq: 13,
            ..o.clone()
        },
        RollbackOp {
            epoch: 8,
            ..o.clone()
        },
        RollbackOp {
            issued_at: 1_790_000_001,
            ..o.clone()
        },
    ];
    for c in changed {
        assert!(!c.verify(&sig, &k.public_key()), "{c:?}");
    }
    assert!(!o.verify(&sig, &other.public_key()), "another key");
    let claimed = RollbackOp {
        author: other.fingerprint(),
        ..o.clone()
    };
    assert!(!claimed.verify(&other.sign(&claimed.canonical_bytes()), &k.public_key()));
    assert!(!o.verify(&sig[..63], &k.public_key()), "a short signature");
}

/// A content or manifest signature by the same key never verifies as a
/// rollback request, nor the reverse: the domain tags differ.
#[test]
fn other_signed_ops_never_stand_for_a_rollback() {
    let k = key();
    let r = op(&k);
    let c = ContentOp::for_key(&k, "kb-alpha", "concept:buffer", &[], 7, 1_790_000_000);
    assert!(!r.verify(&c.sign_with(&k, b""), &k.public_key()));
    let m = ManifestOp::for_key(
        &k,
        "kb-alpha",
        "concept:buffer",
        ManifestAction::Remove,
        "",
        7,
        1_790_000_000,
    );
    assert!(!r.verify(&m.sign_with(&k), &k.public_key()));
    let rs = r.sign_with(&k);
    assert!(!m.verify(&rs, &k.public_key()));
    assert!(!c.verify(&rs, &k.public_key(), b""));
}

/// Headers the encoding cannot carry, or that name no real restore, never
/// verify.
#[test]
fn unencodable_or_empty_restores_are_refused() {
    let k = key();
    for (o, want) in [
        (
            RollbackOp {
                kb_id: String::new(),
                ..op(&k)
            },
            RollbackHeaderError::EmptyField("kb_id"),
        ),
        (
            RollbackOp {
                node_id: String::new(),
                ..op(&k)
            },
            RollbackHeaderError::EmptyField("node_id"),
        ),
        (
            RollbackOp {
                node_id: "a\0b".into(),
                ..op(&k)
            },
            RollbackHeaderError::NulInField("node_id"),
        ),
        (
            RollbackOp { seq: 0, ..op(&k) },
            RollbackHeaderError::SeqNotBeforeBase,
        ),
        (
            RollbackOp { seq: 12, ..op(&k) },
            RollbackHeaderError::SeqNotBeforeBase,
        ),
        (
            RollbackOp { seq: 13, ..op(&k) },
            RollbackHeaderError::SeqNotBeforeBase,
        ),
    ] {
        assert_eq!(o.check(), Err(want));
        let sig = o.sign_with(&k);
        assert!(!o.verify(&sig, &k.public_key()));
    }
}
