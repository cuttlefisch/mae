//! A KB's signed op-log holds only that KB's ops: an op signed for another KB
//! counts for nothing in it, whatever it is and however it got there.
//!
//! The owner signs the KB's id into every op (`canonical_bytes`), and one key
//! commonly owns many KBs, so an op it signed for KB A verifies under KB B's
//! anchor too. Anyone who can write B's collection (a key-blind relay, an
//! upstream peer, a member of A holding A's log) can append A's records to
//! B's. These tests are that attacker: they copy every record of an E2E KB A
//! (its genesis, its `SetEncryption`, an admit carrying a wrapped key, a
//! rebirth) into a plaintext KB B owned by the same key, with B rooted at its
//! own genesis and with no genesis at all, and require every derivation read
//! from B to be what it was before.
//!
//! The second half is the owner's switch on a log a member rooted (a
//! self-`Rebind` appended to a KB with no genesis): the owner can still
//! switch, and the members it admits afterwards still derive the key, for
//! every order the ops' hashes fall in.

use super::*;
use crate::content_crypto::{wrap_public_for, wrap_to_member, ContentKey};
use crate::membership::{
    derive_content_key, derive_encryption, derive_governance, derive_rebirths,
    derive_valid_members, find_wrapped_content_key, has_anchored_genesis, MembershipAction,
};

/// The derivations an attacker could move by replaying another KB's ops.
#[derive(Debug, PartialEq)]
struct Derived {
    encryption: Encryption,
    members: Vec<(String, Role)>,
    governance: crate::membership::Governance,
    rebirths: Vec<String>,
    anchored: bool,
    member_key: Option<Vec<u8>>,
}

fn derived(coll: &KbCollectionDoc, kb: &str, anchor: &[u8; 32], member: &str) -> Derived {
    let ops = coll.oplog_ops(kb);
    Derived {
        encryption: derive_encryption(&ops, anchor),
        members: derive_valid_members(&ops, anchor, 10_000)
            .into_values()
            .map(|m| (m.principal, m.role))
            .collect(),
        governance: derive_governance(&ops, anchor),
        rebirths: derive_rebirths(&ops, anchor).into_keys().collect(),
        anchored: has_anchored_genesis(&ops, anchor),
        member_key: find_wrapped_content_key(&ops, anchor, member),
    }
}

/// E2E KB `A`: the owner's genesis and switch, `member` admitted with the
/// content key wrapped to it, and one node reborn.
fn e2e_kb(seed: u8) -> (KbCollectionDoc, ContentKey) {
    let (osec, opk, ofp) = oplog_keypair(seed);
    let (msec, mpk, mfp) = oplog_keypair(seed + 100);
    let mut a = KbCollectionDoc::new_owned("A", &ofp, "owner");
    let k = ContentKey::generate();
    let self_wrap = wrap_to_member(&k, &wrap_public_for(&osec)).unwrap();
    a.author_e2e_genesis("A", &ofp, &osec, &opk, self_wrap, 1000);
    let wrap = wrap_to_member(&k, &wrap_public_for(&msec)).unwrap();
    a.author_member_admit(
        "A",
        &mfp,
        &mpk,
        &wrap_public_for(&msec),
        Role::Editor,
        "m",
        wrap,
        &ofp,
        &osec,
        &opk,
        1001,
    );
    let mut rb = a.build_membership_op(
        "A",
        MembershipAction::Rebirth,
        "n",
        None,
        false,
        &ofp,
        1002,
        None,
        3,
    );
    rb.content_hash = Some("ab".repeat(32));
    let sig = rb.sign(&osec);
    a.append_signed_op(&rb, &sig, &opk);
    (a, k)
}

/// Append every record of `from`'s log to `to`, and set `to`'s flag: what a
/// writer of `to`'s collection holding `from`'s log can do.
fn replay(from: &KbCollectionDoc, to: &mut KbCollectionDoc) {
    for o in from.oplog_ops_any_kb() {
        to.append_signed_op(&o.op, &o.sig, &o.author_pubkey);
    }
    let _ = to.set_encryption(Encryption::E2e);
}

/// The attacker's test: another KB's ops, replayed into a plaintext KB of the
/// same owner, change no derivation of it, rooted at its own genesis or not.
#[test]
fn another_kbs_ops_replayed_into_a_kb_count_for_nothing() {
    for seed in 1..=4u8 {
        let (_osec, opk, ofp) = oplog_keypair(seed);
        let (osec, _, _) = oplog_keypair(seed);
        let (_, _, mfp) = oplog_keypair(seed + 100);
        let (a, _k) = e2e_kb(seed);
        assert_eq!(
            derived(&a, "A", &opk, &mfp).encryption,
            Encryption::E2e,
            "A itself is E2E"
        );
        for rooted in [true, false] {
            let mut b = KbCollectionDoc::new_owned("B", &ofp, "owner");
            if rooted {
                let g = b.build_membership_op(
                    "B",
                    MembershipAction::Admit,
                    &ofp,
                    Some(Role::Owner),
                    true,
                    &ofp,
                    900,
                    None,
                    0,
                );
                let sig = g.sign(&osec);
                b.append_signed_op(&g, &sig, &opk);
            }
            let before = derived(&b, "B", &opk, &mfp);
            replay(&a, &mut b);
            let after = derived(&b, "B", &opk, &mfp);
            assert_eq!(after, before, "seed {seed}, rooted {rooted}");
            assert_eq!(after.encryption, Encryption::None);
            assert!(after.member_key.is_none(), "no key of A delivered in B");
            assert_eq!(after.anchored, rooted, "A's genesis does not root B");
            // The records are there; they are A's, not B's.
            assert!(b.oplog_ops_any_kb().len() > b.oplog_ops("B").len());
            assert!(b.oplog_ops("B").iter().all(|o| o.op.kb_id == "B"));
        }
    }
}

/// The derivations themselves keep only their genesis's KB's ops, for a slice
/// a caller assembles itself rather than reading through `oplog_ops`: B's
/// genesis with A's signed switch beside it derives B as plaintext, and with
/// A's admit beside it derives no member of A.
#[test]
fn a_derivation_counts_only_its_genesis_kbs_ops() {
    for seed in 1..=4u8 {
        let (osec, opk, ofp) = oplog_keypair(seed);
        let (_, _, mfp) = oplog_keypair(seed + 100);
        let (a, _) = e2e_kb(seed);
        let mut b = KbCollectionDoc::new_owned("B", &ofp, "owner");
        let g = b.build_membership_op(
            "B",
            MembershipAction::Admit,
            &ofp,
            Some(Role::Owner),
            true,
            &ofp,
            900,
            None,
            0,
        );
        let sig = g.sign(&osec);
        b.append_signed_op(&g, &sig, &opk);
        let mut slice = b.oplog_ops("B");
        slice.extend(
            a.oplog_ops("A")
                .into_iter()
                .filter(|o| o.op.action != MembershipAction::Admit || o.op.subject != ofp),
        );
        assert_eq!(
            derive_encryption(&slice, &opk),
            Encryption::None,
            "seed {seed}"
        );
        assert!(!derive_valid_members(&slice, &opk, 10_000).contains_key(&mfp));
        assert!(find_wrapped_content_key(&slice, &opk, &mfp).is_none());
        assert!(derive_rebirths(&slice, &opk).is_empty());
    }
}

/// The owner's ops for B are still B's after A's are replayed in: the
/// owner's real switch of B lands, and B's member still derives B's key.
#[test]
fn a_kb_with_another_kbs_ops_in_it_still_switches_by_its_owner() {
    for seed in 1..=4u8 {
        let (osec, opk, ofp) = oplog_keypair(seed);
        let (msec, mpk, mfp) = oplog_keypair(seed + 100);
        let (a, _) = e2e_kb(seed);
        let mut b = KbCollectionDoc::new_owned("B", &ofp, "owner");
        replay(&a, &mut b);
        let kb = ContentKey::generate();
        let self_wrap = wrap_to_member(&kb, &wrap_public_for(&osec)).unwrap();
        b.author_e2e_genesis("B", &ofp, &osec, &opk, self_wrap, 2000);
        let wrap = wrap_to_member(&kb, &wrap_public_for(&msec)).unwrap();
        b.author_member_admit(
            "B",
            &mfp,
            &mpk,
            &wrap_public_for(&msec),
            Role::Viewer,
            "m",
            wrap,
            &ofp,
            &osec,
            &opk,
            2001,
        );
        let ops = b.oplog_ops("B");
        assert_eq!(
            derive_encryption(&ops, &opk),
            Encryption::E2e,
            "seed {seed}"
        );
        let got = derive_content_key(&ops, &opk, &mfp, &msec).map(|c| *c.as_bytes());
        assert_eq!(got, Some(*kb.as_bytes()), "seed {seed}: B's key, not A's");
    }
}

/// #1111 review item 3: a log a member rooted with its own self-`Rebind`
/// (a KB with no genesis) does not stop the owner's switch, and every member
/// the owner admits afterwards derives the key. The keys vary the order the
/// ops' hashes fall in, which decides which tip an unrooted head would pick.
#[test]
fn the_owner_switches_a_log_a_member_rooted_and_admits_after_it() {
    for seed in 1..=12u8 {
        let (osec, opk, ofp) = oplog_keypair(seed);
        let (msec, mpk, mfp) = oplog_keypair(seed + 100);
        let (_, npk, nfp) = oplog_keypair(seed + 150);
        let (lsec, lpk, lfp) = oplog_keypair(seed + 200);
        let mut b = KbCollectionDoc::new_owned("B", &ofp, "owner");
        b.upsert_member(&mfp, "m", Role::Editor);
        // The member's self-rotation, on a log with no genesis.
        b.author_rebind(
            "B",
            &mfp,
            &nfp,
            &npk,
            &wrap_public_for(&[seed + 150; 32]),
            &msec,
            &mpk,
            500,
        );
        assert!(!has_anchored_genesis(&b.oplog_ops("B"), &opk));

        let k = ContentKey::generate();
        let self_wrap = wrap_to_member(&k, &wrap_public_for(&osec)).unwrap();
        b.author_e2e_genesis("B", &ofp, &osec, &opk, self_wrap, 1000);
        let ops = b.oplog_ops("B");
        assert_eq!(
            derive_encryption(&ops, &opk),
            Encryption::E2e,
            "seed {seed}"
        );
        assert!(
            has_anchored_genesis(&ops, &opk),
            "seed {seed}: genesis seeded"
        );
        let own = derive_content_key(&ops, &opk, &ofp, &osec).map(|c| *c.as_bytes());
        assert_eq!(own, Some(*k.as_bytes()), "seed {seed}: owner's own key");

        for (i, at) in [1001u64, 1002, 1003].into_iter().enumerate() {
            let wrap = wrap_to_member(&k, &wrap_public_for(&lsec)).unwrap();
            b.author_member_admit(
                "B",
                &lfp,
                &lpk,
                &wrap_public_for(&lsec),
                Role::Viewer,
                "late",
                wrap,
                &ofp,
                &osec,
                &opk,
                at,
            );
            let ops = b.oplog_ops("B");
            let got = derive_content_key(&ops, &opk, &lfp, &lsec).map(|c| *c.as_bytes());
            assert_eq!(got, Some(*k.as_bytes()), "seed {seed}, admit {i}");
            assert!(
                derive_valid_members(&ops, &opk, 10_000).contains_key(&lfp),
                "seed {seed}, admit {i}: admitted"
            );
        }
    }
}
