//! #1111: a switch to E2E is the owner's signed `SetEncryption` (ADR-039 D2),
//! never the collection's unsigned display flag. Where nothing plaintext is
//! held the plaintext guard has nothing to refuse, so these tests run there:
//! a writer that is not the owner flips the flag (alone, with a member's own
//! signed op, or with an op forged in the owner's name) and is refused, while
//! the owner's signed switch lands, on every replica, in any order.
//!
//! Keys are generated per case, and every attacker shape is run against
//! several of them.

use std::sync::Arc;

use mae_mcp::identity::Identity;
use mae_sync::kb::{Encryption, KbCollectionDoc, KbNodeDoc, Role};
use mae_sync::membership::MembershipAction;

use crate::doc_editors::Attribution;
use crate::doc_store::DocStore;
use crate::storage::{PlaintextHeld, SqliteBackend, StorageError};

const BY: Attribution<'static> = Attribution::Principal("seed");
const KB: &str = "kb";
const KBC: &str = "kbc:kb";

fn store() -> Arc<DocStore> {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    let store = Arc::new(DocStore::new(backend, 500));
    store.set_signer(Arc::new(Identity::generate("daemon")));
    store
}

async fn collection(s: &DocStore) -> KbCollectionDoc {
    KbCollectionDoc::from_bytes(&s.encode_state(KBC).await.unwrap()).unwrap()
}

async fn is_e2e(s: &DocStore) -> bool {
    s.collection_is_e2e(KB, &collection(s).await).await
}

/// The owner and a member the owner admitted, both with fresh keys.
struct Kb {
    owner: Identity,
    member: Identity,
    /// The collection as shared: plaintext, an owner-rooted signed log
    /// admitting `member` as an editor, one node.
    base: Vec<u8>,
}

fn sign_into(coll: &mut KbCollectionDoc, who: &Identity, op: &mae_sync::membership::MembershipOp) {
    let sig = op.sign(&who.secret_bytes());
    coll.append_signed_op(op, &sig, &who.public().to_bytes());
}

fn kb(round: usize) -> Kb {
    let owner = Identity::generate(&format!("owner-{round}"));
    let member = Identity::generate(&format!("member-{round}"));
    let (ofp, mfp) = (owner.fingerprint(), member.fingerprint());
    let mut coll = KbCollectionDoc::new_owned(KB, &ofp, "owner");
    let _ = coll.add_node("n", "N");
    let _ = coll.add_node(&format!("m{round}"), &format!("M{round}"));
    let g = coll.build_membership_op(
        KB,
        MembershipAction::Admit,
        &ofp,
        Some(Role::Owner),
        true,
        &ofp,
        0,
        None,
        0,
    );
    sign_into(&mut coll, &owner, &g);
    let admit = coll.build_membership_op(
        KB,
        MembershipAction::Admit,
        &mfp,
        Some(Role::Editor),
        false,
        &ofp,
        0,
        None,
        0,
    );
    sign_into(&mut coll, &owner, &admit);
    coll.upsert_member(&mfp, "member", Role::Editor);
    Kb {
        owner,
        member,
        base: coll.encode_state(),
    }
}

/// A replica of `kb`, anchored to its owner (as the hub records it at the
/// owner's share, and a mesh joiner from its ticket), holding no plaintext.
async fn replica(kb: &Kb) -> Arc<DocStore> {
    let s = store();
    s.share_doc(KBC, &kb.base, BY).await.unwrap();
    let node = KbNodeDoc::new("n", "N", "Body.", &[]).encode_state();
    s.share_doc(&mae_sync::kb_node_doc_name(KB, "n"), &node, BY)
        .await
        .unwrap();
    assert!(matches!(
        s.record_kb_anchor_if_absent(KB, kb.owner.public().to_bytes())
            .await,
        Ok(true)
    ));
    assert!(!is_e2e(&s).await);
    s
}

/// The ways a writer that is not the owner can try to switch the KB.
#[derive(Debug, Clone, Copy)]
enum Flip {
    /// The display flag alone: any raw writer of the collection.
    FlagOnly,
    /// The member's own validly signed `SetEncryption`, and the flag.
    MemberSigned,
    /// A `SetEncryption` naming the owner as author and the owner's key, with
    /// the attacker's signature, and the flag.
    ForgedSignature,
    /// A `SetEncryption` naming the owner as author, signed by and carrying
    /// the attacker's own key, and the flag.
    ForgedKey,
}

const FLIPS: [Flip; 4] = [
    Flip::FlagOnly,
    Flip::MemberSigned,
    Flip::ForgedSignature,
    Flip::ForgedKey,
];

/// `flip` authored on `coll`: the update it makes.
fn flip(coll: &mut KbCollectionDoc, kb: &Kb, flip: Flip) -> Vec<u8> {
    let sv = coll.state_vector();
    let attacker = Identity::generate("attacker");
    let author = match flip {
        Flip::MemberSigned => kb.member.fingerprint(),
        _ => kb.owner.fingerprint(),
    };
    let op = coll.build_membership_op(
        KB,
        MembershipAction::SetEncryption,
        "e2e",
        None,
        false,
        &author,
        0,
        None,
        0,
    );
    match flip {
        Flip::FlagOnly => {}
        Flip::MemberSigned => sign_into(coll, &kb.member, &op),
        Flip::ForgedSignature => {
            let sig = op.sign(&attacker.secret_bytes());
            coll.append_signed_op(&op, &sig, &kb.owner.public().to_bytes());
        }
        Flip::ForgedKey => sign_into(coll, &attacker, &op),
    }
    let _ = coll.set_encryption(Encryption::E2e);
    coll.encode_diff(&sv).unwrap()
}

/// The owner's real switch (`author_e2e_genesis`, what the editor sends): the
/// signed `SetEncryption` and the display flag, in one update.
fn owner_switch(coll: &mut KbCollectionDoc, kb: &Kb) -> Vec<u8> {
    let o = &kb.owner;
    coll.author_e2e_genesis(
        KB,
        &o.fingerprint(),
        &o.secret_bytes(),
        &o.public().to_bytes(),
        vec![7; 80],
        0,
    )
}

fn refused_unsigned(r: &Result<impl std::fmt::Debug, StorageError>) -> bool {
    matches!(r, Err(StorageError::UnsignedE2eSwitch { .. }))
}

/// The attacker's test, by update: each flip, on a replica holding nothing
/// plaintext (so the plaintext guard passes it), is refused, and leaves the
/// collection unflagged and the KB plaintext. Then the titles stay as they
/// were (#1111's blank rides on the flip).
#[tokio::test]
async fn an_unsigned_or_forged_flip_to_e2e_is_refused_where_nothing_is_held() {
    for round in 0..3 {
        let kb = kb(round);
        for f in FLIPS {
            let s = replica(&kb).await;
            let mut c = collection(&s).await;
            let up = flip(&mut c, &kb, f);
            let r = s.apply_update(KBC, &up, None, BY).await;
            assert!(refused_unsigned(&r), "{f:?}, round {round}: {:?}", r.err());
            assert!(!is_e2e(&s).await, "{f:?}: still plaintext");
            let now = collection(&s).await;
            assert_eq!(now.encryption(), Encryption::None, "{f:?}: flag unset");
            assert_eq!(now.oplog_ops(KB).len(), 2, "{f:?}: nothing of it logged");
            assert_eq!(
                s.e2e_switches_refused(),
                0,
                "{f:?}: not a plaintext refusal"
            );
        }
    }
}

/// The same flips through the replace path (`restore_doc`, as a checkpoint
/// import or `sync/share` writes a collection whole): refused too.
#[tokio::test]
async fn an_unsigned_or_forged_flip_by_replace_is_refused() {
    for round in 0..2 {
        let kb = kb(round);
        for f in FLIPS {
            let s = replica(&kb).await;
            let mut c = collection(&s).await;
            let _ = flip(&mut c, &kb, f);
            let r = s.restore_doc(KBC, &c.encode_state(), BY).await;
            assert!(refused_unsigned(&r), "{f:?}: {:?}", r.err());
            assert!(!is_e2e(&s).await, "{f:?}");
            assert_eq!(collection(&s).await.encryption(), Encryption::None);
        }
    }
}

/// The legitimate path: the owner's signed switch lands where nothing is held
/// (by update and by replace), and the KB then reads as E2E. Over plaintext
/// history the plaintext guard still decides it, as before.
#[tokio::test]
async fn the_owners_signed_switch_lands_and_the_plaintext_guard_still_decides() {
    for round in 0..3 {
        let kb = kb(round);
        let s = replica(&kb).await;
        let mut c = collection(&s).await;
        let up = owner_switch(&mut c, &kb);
        s.apply_update(KBC, &up, None, BY).await.unwrap();
        assert!(is_e2e(&s).await);

        let s = replica(&kb).await;
        let mut c = collection(&s).await;
        let _ = owner_switch(&mut c, &kb);
        s.restore_doc(KBC, &c.encode_state(), BY).await.unwrap();
        assert!(is_e2e(&s).await);

        // Over plaintext history: the plaintext guard's refusal, not this one.
        let s = replica(&kb).await;
        let name = mae_sync::kb_node_doc_name(KB, "n");
        for (i, who) in ["alice", "bob"].into_iter().enumerate() {
            let st = s.encode_state(&name).await.unwrap();
            let mut d = KbNodeDoc::from_bytes_with_client_id(&st, 900 + i as u64).unwrap();
            let up = d.set_title(&format!("T{i}"));
            s.apply_update(&name, &up, None, Attribution::Principal(who))
                .await
                .unwrap();
        }
        let mut c = collection(&s).await;
        let up = owner_switch(&mut c, &kb);
        let r = s.apply_update(KBC, &up, None, BY).await;
        assert!(
            matches!(
                r,
                Err(StorageError::E2eSwitchRefused {
                    held: PlaintextHeld::History,
                    ..
                })
            ),
            "{:?}",
            r.err()
        );
        assert!(!is_e2e(&s).await);
    }
}

/// N-way convergence: the owner's admit of a second member, its switch (the
/// signed op and the flag, in the one update `author_e2e_genesis` makes) and
/// its title blank are applied in every order on a fresh replica each. Each
/// block's origins are in the base, so yrs integrates every update on
/// arrival, out of its author's clock order too. Every replica accepts every
/// update, ends in the same state, and reads as E2E. The switch's own two
/// halves split apart are the next test's.
#[tokio::test]
async fn the_owners_switch_converges_on_every_replica_in_any_order() {
    let kb = kb(9);
    let mut owner = KbCollectionDoc::from_bytes(&kb.base).unwrap();
    let late = Identity::generate("late");
    let sv = owner.state_vector();
    let admit = owner.build_membership_op(
        KB,
        MembershipAction::Admit,
        &late.fingerprint(),
        Some(Role::Viewer),
        false,
        &kb.owner.fingerprint(),
        0,
        None,
        0,
    );
    sign_into(&mut owner, &kb.owner, &admit);
    let u_admit = owner.encode_diff(&sv).unwrap();
    let u_switch = owner_switch(&mut owner, &kb);
    let u_blank = owner.blank_node_titles_delta();
    let ups = [u_admit, u_switch, u_blank];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut finals = Vec::new();
    for order in orders {
        let s = replica(&kb).await;
        for i in order {
            let r = s.apply_update(KBC, &ups[i], None, BY).await;
            assert!(r.is_ok(), "order {order:?}, update {i}: {:?}", r.err());
        }
        assert!(is_e2e(&s).await, "order {order:?}");
        let c = collection(&s).await;
        let mut nodes = c.list_nodes();
        nodes.sort();
        let mut log: Vec<String> = c.oplog_ops(KB).iter().map(|o| o.chain_hash()).collect();
        log.sort();
        let mut roles: Vec<String> = c
            .member_roles()
            .into_iter()
            .map(|m| format!("{}={:?}", m.fingerprint, m.role))
            .collect();
        roles.sort();
        finals.push((nodes, log, c.encryption(), roles));
    }
    assert!(finals.iter().all(|f| f == &finals[0]), "replicas diverged");
    assert!(
        finals[0].0.iter().all(|(_, t)| t.is_empty()),
        "titles blank"
    );
    assert_eq!(finals[0].1.len(), 4, "genesis, two admits, the switch");
}

/// Another KB of the same owner, switched to E2E by that owner: its log holds
/// the owner's genesis and the owner's signed `SetEncryption`, for `other`.
fn other_e2e_kb(kb: &Kb, other: &str) -> KbCollectionDoc {
    let o = &kb.owner;
    let mut a = KbCollectionDoc::new_owned(other, &o.fingerprint(), "owner");
    let _ = a.author_e2e_genesis(
        other,
        &o.fingerprint(),
        &o.secret_bytes(),
        &o.public().to_bytes(),
        vec![7; 80],
        0,
    );
    a
}

/// #1111 review item 1, the attacker's test: the owner's signed switch of
/// ANOTHER of its KBs, replayed into this one's collection with the flag (by
/// anyone able to write it: a relay, an upstream peer, a member of the other
/// KB), is not this KB's switch. Refused, and the KB stays plaintext. Run with
/// the other KB's switch alone and with its whole log, genesis included.
#[tokio::test]
async fn another_kbs_signed_switch_replayed_here_is_refused() {
    for round in 0..3 {
        let kb = kb(round);
        let a = other_e2e_kb(&kb, &format!("other-{round}"));
        for whole_log in [false, true] {
            let s = replica(&kb).await;
            let mut c = collection(&s).await;
            let sv = c.state_vector();
            for o in a.oplog_ops_any_kb() {
                if whole_log || o.op.action == MembershipAction::SetEncryption {
                    c.append_signed_op(&o.op, &o.sig, &o.author_pubkey);
                }
            }
            let _ = c.set_encryption(Encryption::E2e);
            let up = c.encode_diff(&sv).unwrap();
            let r = s.apply_update(KBC, &up, None, BY).await;
            assert!(
                refused_unsigned(&r),
                "round {round}, whole log {whole_log}: {:?}",
                r.err()
            );
            assert!(!is_e2e(&s).await, "round {round}, whole log {whole_log}");
            // Without the flag the replayed ops are accepted, and still do
            // not make the KB read as E2E.
            let s = replica(&kb).await;
            let mut c = collection(&s).await;
            let sv = c.state_vector();
            for o in a.oplog_ops_any_kb() {
                if whole_log || o.op.action == MembershipAction::SetEncryption {
                    c.append_signed_op(&o.op, &o.sig, &o.author_pubkey);
                }
            }
            let up = c.encode_diff(&sv).unwrap();
            s.apply_update(KBC, &up, None, BY).await.unwrap();
            assert!(!is_e2e(&s).await, "round {round}, whole log {whole_log}");
            assert!(!s.signed_e2e(KB, &collection(&s).await).await);
        }
    }
}

/// A KB whose log a member rooted: no genesis, only the member's own
/// self-`Rebind` (appended to a KB that had none), its roster still the
/// member list. Anchored to the owner, holding no plaintext.
async fn member_rooted_replica(round: usize) -> (Kb, Arc<DocStore>) {
    let owner = Identity::generate(&format!("owner-r{round}"));
    let member = Identity::generate(&format!("member-r{round}"));
    let next = Identity::generate(&format!("next-r{round}"));
    let mut coll = KbCollectionDoc::new_owned(KB, &owner.fingerprint(), "owner");
    let _ = coll.add_node("n", "N");
    coll.upsert_member(&member.fingerprint(), "member", Role::Editor);
    let _ = coll.author_rebind(
        KB,
        &member.fingerprint(),
        &next.fingerprint(),
        &next.public().to_bytes(),
        &mae_sync::content_crypto::wrap_public_for(&next.secret_bytes()),
        &member.secret_bytes(),
        &member.public().to_bytes(),
        0,
    );
    let kb = Kb {
        owner,
        member,
        base: coll.encode_state(),
    };
    let s = replica(&kb).await;
    (kb, s)
}

/// #1111 review item 3: on a log a member rooted, the owner's real switch
/// lands (the genesis the switch needs is the owner's to write), where the
/// signed-switch check would otherwise refuse it for good. A member's op can
/// never leave a KB its owner cannot switch.
#[tokio::test]
async fn the_owners_switch_lands_on_a_log_a_member_rooted() {
    for round in 0..4 {
        let (kb, s) = member_rooted_replica(round).await;
        let mut c = collection(&s).await;
        let up = owner_switch(&mut c, &kb);
        let r = s.apply_update(KBC, &up, None, BY).await;
        assert!(r.is_ok(), "round {round}: {:?}", r.err());
        assert!(is_e2e(&s).await, "round {round}");
        assert!(s.signed_e2e(KB, &collection(&s).await).await);
    }
}

/// #1111 review item 4: the owner's switch split in two. This yrs integrates
/// a block whose origins it holds even ahead of its author's earlier clocks
/// (`Update::integrate` fills the gap with a skip), and the flag's only origin
/// is the KB's earlier flag, which every replica holds: so a flag delivered
/// ahead of its signed op is NOT held pending. It integrates alone, and the
/// write is refused whole, leaving nothing.
///
/// No honest party delivers it that way. The only production writer of the
/// flag is `author_e2e_genesis`, which returns the op and the flag as ONE
/// update; the hub and the mesh forward an update as received; and a pull is
/// a state-vector diff, which carries every block of the author the receiver
/// lacks, so it carries the flag without the op only to a replica that holds
/// the op. Those are the deliveries checked here, from replicas holding none
/// of the switch and the op alone: each lands, and the KB ends E2E. And after
/// a refused split the replica is as it was, so the diff still lands.
#[tokio::test]
async fn the_owners_switch_lands_on_every_honest_delivery_and_a_split_flag_is_refused() {
    for round in 0..3 {
        let kb = kb(round);
        let mut owner = KbCollectionDoc::from_bytes(&kb.base).unwrap();
        let o = &kb.owner;
        let sv0 = owner.state_vector();
        let op = owner.build_membership_op(
            KB,
            MembershipAction::SetEncryption,
            "e2e",
            None,
            false,
            &o.fingerprint(),
            0,
            None,
            0,
        );
        sign_into(&mut owner, o, &op);
        let u_op = owner.encode_diff(&sv0).unwrap();
        let sv1 = owner.state_vector();
        let _ = owner.set_encryption(Encryption::E2e);
        let u_flag = owner.encode_diff(&sv1).unwrap();

        // The split: the flag first is refused, and nothing of it is held.
        let s = replica(&kb).await;
        let r = s.apply_update(KBC, &u_flag, None, BY).await;
        assert!(refused_unsigned(&r), "round {round}: {:?}", r.err());
        assert_eq!(collection(&s).await.encryption(), Encryption::None);
        // What a pull then serves this replica: the diff against its own
        // state vector, op and flag together. It lands.
        let pull = owner
            .encode_diff(&collection(&s).await.state_vector())
            .unwrap();
        s.apply_update(KBC, &pull, None, BY).await.unwrap();
        assert!(
            s.signed_e2e(KB, &collection(&s).await).await,
            "round {round}"
        );

        // The op first, then the flag: lands.
        let s = replica(&kb).await;
        s.apply_update(KBC, &u_op, None, BY).await.unwrap();
        s.apply_update(KBC, &u_flag, None, BY).await.unwrap();
        assert_eq!(collection(&s).await.encryption(), Encryption::E2e);
        assert!(s.signed_e2e(KB, &collection(&s).await).await);

        // A pull from a replica holding the switch, to replicas holding none
        // of it and the op alone: each lands.
        let upstream = replica(&kb).await;
        upstream.apply_update(KBC, &u_op, None, BY).await.unwrap();
        upstream.apply_update(KBC, &u_flag, None, BY).await.unwrap();
        let held = collection(&upstream).await;
        for has_op in [false, true] {
            let s = replica(&kb).await;
            if has_op {
                s.apply_update(KBC, &u_op, None, BY).await.unwrap();
            }
            let diff = held
                .encode_diff(&collection(&s).await.state_vector())
                .unwrap();
            let r = s.apply_update(KBC, &diff, None, BY).await;
            assert!(r.is_ok(), "round {round}, has op {has_op}: {:?}", r.err());
            assert!(
                s.signed_e2e(KB, &collection(&s).await).await,
                "has op {has_op}"
            );
        }
    }
}
