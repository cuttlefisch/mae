//! ADR-116 Amendment 2 R3: a rollback entry carries the member-signed request
//! it carried out, hashed into the chain and verified inside it.

use super::*;
use crate::kb::history::*;

const KB: &str = "kb-1";
const NODE: &str = "n-1";

fn key() -> HistoryKey {
    HistoryKey::from_bytes([5; 32])
}

fn draft(seq: u64, request: Option<RestoreRequest>) -> Draft {
    let rollback = request.is_some();
    Draft {
        kind: if rollback {
            VersionKind::Rollback
        } else {
            VersionKind::Edit
        },
        created_at: 1_700_000_000 + seq as i64,
        editors: vec![Editor {
            kind: EditorKind::Internal,
            principal: String::new(),
        }],
        wal_from: seq,
        wal_to: seq,
        summary: None,
        name: None,
        restored_from: rollback.then_some(1),
        request,
        // A fixed creation time: `KbNodeDoc::new` stamps the clock, and the
        // pinned hash must not move with it.
        content: Some(
            KbNodeDoc::new_created_at(NODE, &format!("t{seq}"), "", &[], 1_700_000_000)
                .materialize(),
        ),
    }
}

/// Versions 1 and 2, then a rollback to 1 requested from 2.
fn chain() -> Vec<HistoryEntry> {
    let mut out: Vec<HistoryEntry> = Vec::new();
    for (seq, req) in [
        (1, None),
        (2, None),
        (3, Some(RestoreRequest::for_test(KB, NODE, 1, 2))),
    ] {
        let e = seal(KB, NODE, out.last(), draft(seq, req), &key()).unwrap();
        out.push(e);
    }
    out
}

fn hex(h: &[u8]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// An entry without a request hashes exactly as before the field existed:
/// the request section is appended only when there is one. Pinned, so any
/// later change to the encoding of an ordinary entry is seen.
#[test]
fn an_entry_without_a_request_hashes_as_before() {
    let e = seal(KB, NODE, None, draft(1, None), &key()).unwrap();
    assert_eq!(hex(&e.entry_hash), PINNED_V1_ENTRY_HASH);
}

/// Computed under main's code BEFORE the request field existed (2026-11-28,
/// the same draft run against origin/main's mae-sync), and equal to this
/// branch's: the change leaves ordinary entries byte for byte as they were.
const PINNED_V1_ENTRY_HASH: &str =
    "9a117887c3e23c6524908fe31585e478f0b1177424aa3f549796c5771239a971";

#[test]
fn a_rollback_with_its_signed_request_seals_and_verifies() {
    let c = chain();
    assert!(verify_chain(KB, NODE, &c, Some((3, c[2].entry_hash)), Some(&key())).is_ok());
    // The request is part of what the entry hash covers.
    let mut stripped = c[2].clone();
    stripped.request = None;
    assert_ne!(stripped.compute_hash(), c[2].entry_hash);
}

/// Someone who can rewrite the store and recompute every hash, but holds no
/// member key, cannot alter or forge the request: verification fails on it.
#[test]
fn a_rewritten_request_fails_verification_even_with_hashes_recomputed() {
    let tamper = |f: &dyn Fn(&mut RestoreRequest)| {
        let mut c = chain();
        let r = c[2].request.as_mut().unwrap();
        f(r);
        c[2].entry_hash = c[2].compute_hash();
        verify_chain(KB, NODE, &c, Some((3, c[2].entry_hash)), Some(&key()))
    };
    let broken = |res: Result<(), VerifyError>| res.unwrap_err().broken;
    assert_eq!(broken(tamper(&|r| r.sig[0] ^= 1)), Broken::Request);
    assert_eq!(broken(tamper(&|r| r.op.issued_at += 1)), Broken::Request);
    let other = mae_crypto::member::MemberKey::from_seed(&[0x11; 32]);
    assert_eq!(
        broken(tamper(&|r| r.author_pubkey = other.public_key())),
        Broken::Request,
        "another key cannot stand for the author"
    );
    // A request re-signed by another member names that member as author,
    // and is a different, valid request: it is the AUTHOR that changed.
    let mut c = chain();
    let forged = RestoreRequest {
        op: mae_crypto::rollback_op::RollbackOp::for_key(&other, KB, NODE, 1, 2, 0, 1_800_000_000),
        sig: Vec::new(),
        author_pubkey: other.public_key(),
    };
    let sig = forged.op.sign_with(&other).to_vec();
    c[2].request = Some(RestoreRequest { sig, ..forged });
    c[2].entry_hash = c[2].compute_hash();
    assert!(verify_chain(KB, NODE, &c, Some((3, c[2].entry_hash)), Some(&key())).is_ok());
    assert_ne!(
        c[2].request.as_ref().unwrap().op.author,
        chain()[2].request.as_ref().unwrap().op.author
    );
}

/// What seal never writes: a rollback without a request, a request on any
/// other kind, a request naming another node or version, or made from a
/// version the rollback is not after, or one that does not verify.
#[test]
fn seal_refuses_a_request_that_does_not_match_its_rollback() {
    let c = chain();
    let prev = Some(&c[1]);
    let refused = |d: Draft| seal(KB, NODE, prev, d, &key()).is_err();
    let mut no_request = draft(3, None);
    no_request.kind = VersionKind::Rollback;
    no_request.restored_from = Some(1);
    assert!(refused(no_request), "a rollback needs its request");
    let mut on_edit = draft(3, Some(RestoreRequest::for_test(KB, NODE, 1, 2)));
    on_edit.kind = VersionKind::Edit;
    on_edit.restored_from = None;
    assert!(refused(on_edit), "only a rollback carries one");
    for r in [
        RestoreRequest::for_test(KB, "n-other", 1, 2),
        RestoreRequest::for_test("kb-other", NODE, 1, 2),
        RestoreRequest::for_test(KB, NODE, 2, 3),
    ] {
        assert!(refused(draft(3, Some(r))));
    }
    let mut bad = RestoreRequest::for_test(KB, NODE, 1, 2);
    bad.sig[5] ^= 1;
    assert!(
        refused(draft(3, Some(bad))),
        "a request that does not verify"
    );
}

/// A rollback is cut one or two versions after the version its request saw
/// (two when the state before it is kept first), never later: an old signed
/// request cannot be appended to the chain afterwards as if just made.
#[test]
fn a_rollback_is_cut_right_after_the_version_its_request_saw() {
    let mut c: Vec<HistoryEntry> = Vec::new();
    for seq in 1..=5 {
        c.push(seal(KB, NODE, c.last(), draft(seq, None), &key()).unwrap());
    }
    let at6 = |base: u64| {
        seal(
            KB,
            NODE,
            c.last(),
            draft(6, Some(RestoreRequest::for_test(KB, NODE, 1, base))),
            &key(),
        )
    };
    assert!(at6(5).is_ok(), "right after the version seen");
    assert!(at6(4).is_ok(), "after the state before was kept");
    assert!(at6(3).is_err(), "three versions on: an old request");
    assert!(at6(1).is_err());
}
