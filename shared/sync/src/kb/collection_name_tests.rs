//! The owner-signed KB name (#1118): only the anchored owner's newest record
//! counts. Every other kind of record is shown never to.

use super::*;
use crate::kb::Role;
use crate::membership::MembershipAction;

const KB: &str = "kb-name-test";

/// A fresh Ed25519 identity.
struct Who {
    secret: [u8; 32],
    pubkey: [u8; 32],
    fp: String,
}

fn who() -> Who {
    let secret: [u8; 32] = rand::random();
    let pubkey = SigningKey::from_bytes(&secret).verifying_key().to_bytes();
    Who {
        secret,
        pubkey,
        fp: fingerprint_of(&pubkey),
    }
}

/// Sign `action` on `subject` by `author` and append it to the log.
fn append(
    c: &mut KbCollectionDoc,
    author: &Who,
    action: MembershipAction,
    subject: &str,
    role: Role,
) {
    let op = c.build_membership_op(
        KB,
        action,
        subject,
        Some(role),
        false,
        &author.fp,
        1,
        None,
        0,
    );
    let sig = op.sign(&author.secret);
    c.append_signed_op(&op, &sig, &author.pubkey);
}

/// A KB `owner` created, with its genesis self-admit in the log.
fn anchored(owner: &Who) -> KbCollectionDoc {
    let mut c = KbCollectionDoc::new_owned("created name", &owner.fp, "owner");
    append(
        &mut c,
        owner,
        MembershipAction::Admit,
        &owner.fp,
        Role::Owner,
    );
    c
}

fn record(by: &Who, kb: &str, name: &str, at: u64) -> SignedKbName {
    KbNameRecord {
        kb_id: kb.into(),
        name: name.into(),
        author: by.fp.clone(),
        issued_at: at,
    }
    .sign(&by.secret)
}

/// The name a fresh peer reads after receiving `c` whole.
fn at_a_peer(c: &KbCollectionDoc, anchor: &[u8; 32]) -> Option<String> {
    KbCollectionDoc::from_bytes(&c.encode_state())
        .unwrap()
        .owner_signed_name(KB, anchor)
}

#[test]
fn the_owners_newest_name_counts_in_any_order() {
    let owner = who();
    let names = [("first", 10), ("third", 30), ("second", 20)];
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
        let mut c = anchored(&owner);
        assert_eq!(
            c.owner_signed_name(KB, &owner.pubkey),
            None,
            "no rename yet"
        );
        for i in order {
            let (n, at) = names[i];
            c.put_signed_name(&record(&owner, KB, n, at));
        }
        assert_eq!(
            c.owner_signed_name(KB, &owner.pubkey).as_deref(),
            Some("third")
        );
        assert_eq!(at_a_peer(&c, &owner.pubkey).as_deref(), Some("third"));
        // The name it was created with is untouched (what an old peer shows).
        assert_eq!(c.name(), "created name");
    }
}

#[test]
fn two_records_in_one_millisecond_resolve_the_same_everywhere() {
    let owner = who();
    let a = record(&owner, KB, "alpha", 50);
    let b = record(&owner, KB, "beta", 50);
    let mut one = anchored(&owner);
    one.put_signed_name(&a);
    one.put_signed_name(&b);
    let mut two = anchored(&owner);
    two.put_signed_name(&b);
    two.put_signed_name(&a);
    let got = one.owner_signed_name(KB, &owner.pubkey);
    assert!(got.is_some());
    assert_eq!(got, two.owner_signed_name(KB, &owner.pubkey));
    assert_eq!(got, at_a_peer(&two, &owner.pubkey));
}

#[test]
fn a_name_not_signed_by_the_owner_never_counts() {
    let owner = who();
    let editor = who();
    let stranger = who();
    let mut c = anchored(&owner);
    append(
        &mut c,
        &owner,
        MembershipAction::Admit,
        &editor.fp,
        Role::Editor,
    );
    c.put_signed_name(&record(&owner, KB, "owners", 10));

    // A member of the KB, an editor, and someone with no role at all: both
    // sign validly, later than the owner did.
    c.put_signed_name(&record(&editor, KB, "editors", 20));
    c.put_signed_name(&record(&stranger, KB, "strangers", 30));
    // Claims to be the owner, signed with another key.
    let mut claimed = record(&stranger, KB, "claimed", 40);
    claimed.record.author = owner.fp.clone();
    c.put_signed_name(&claimed);
    // Claims to be the owner with the owner's public key, signature not the owner's.
    let mut forged = record(&stranger, KB, "forged", 50);
    forged.record.author = owner.fp.clone();
    forged.author_pubkey = owner.pubkey;
    c.put_signed_name(&forged);
    // The owner's record, its name changed after signing.
    let mut altered = record(&owner, KB, "signed", 60);
    altered.record.name = "altered".into();
    c.put_signed_name(&altered);
    // The owner's record for another KB, replayed here.
    c.put_signed_name(&record(&owner, "another-kb", "replayed", 70));

    assert_eq!(
        c.owner_signed_name(KB, &owner.pubkey).as_deref(),
        Some("owners")
    );
    assert_eq!(at_a_peer(&c, &owner.pubkey).as_deref(), Some("owners"));
}

/// The op-log is grow-only, so a relay can add a genesis of its own. Under the
/// owner's anchor, the relay's genesis makes it no owner, and its name never
/// counts.
#[test]
fn an_injected_genesis_does_not_make_its_author_the_owner() {
    let owner = who();
    let mallory = who();
    let mut c = anchored(&owner);
    let op = KbCollectionDoc::new_owned("x", &mallory.fp, "m").build_membership_op(
        KB,
        MembershipAction::Admit,
        &mallory.fp,
        Some(Role::Owner),
        true,
        &mallory.fp,
        1,
        None,
        0,
    );
    let sig = op.sign(&mallory.secret);
    c.append_signed_op(&op, &sig, &mallory.pubkey);
    c.put_signed_name(&record(&mallory, KB, "mallorys", 99));
    assert_eq!(c.owner_signed_name(KB, &owner.pubkey), None);
}

#[test]
fn a_malformed_name_never_counts_even_from_the_owner() {
    let owner = who();
    let mut c = anchored(&owner);
    c.put_signed_name(&record(&owner, KB, "good", 1));
    for (bad, at) in [
        ("", 2),
        ("   ", 3),
        ("tab\there", 4),
        ("nul\0here", 5),
        (&"x".repeat(MAX_KB_NAME_BYTES + 1) as &str, 6),
    ] {
        c.put_signed_name(&record(&owner, KB, bad, at));
    }
    assert_eq!(
        c.owner_signed_name(KB, &owner.pubkey).as_deref(),
        Some("good")
    );
}

#[test]
fn check_kb_name_takes_names_and_refuses_the_rest() {
    assert_eq!(check_kb_name("Mapa de red"), Ok(()));
    assert_eq!(check_kb_name("語 🙂"), Ok(()));
    assert_eq!(check_kb_name(&"x".repeat(MAX_KB_NAME_BYTES)), Ok(()));
    assert_eq!(check_kb_name(""), Err(KbNameError::Empty));
    assert_eq!(check_kb_name(" \n"), Err(KbNameError::Empty));
    assert_eq!(
        check_kb_name(&"x".repeat(MAX_KB_NAME_BYTES + 1)),
        Err(KbNameError::TooLong)
    );
    assert_eq!(check_kb_name("a\u{7}b"), Err(KbNameError::Control));
    // Joiners are part of real words and emoji.
    assert_eq!(check_kb_name("می\u{200C}خواهم"), Ok(()));
    assert_eq!(check_kb_name("👩\u{200D}🔬"), Ok(()));
    // A name that would display as another one.
    for spoof in [
        "Ventas\u{202E}txt",
        "Ven\u{200B}tas",
        "\u{2066}Ventas\u{2069}",
        "\u{FEFF}Ventas",
    ] {
        assert_eq!(
            check_kb_name(spoof),
            Err(KbNameError::Invisible),
            "{spoof:?}"
        );
    }
    for padded in [" Ventas", "Ventas ", "Ventas\u{3000}"] {
        assert_eq!(
            check_kb_name(padded),
            Err(KbNameError::Padded),
            "{padded:?}"
        );
    }
}
