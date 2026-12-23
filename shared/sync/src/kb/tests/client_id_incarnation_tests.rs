//! `derive_kb_client_id_at`: the KB client id with the KB's incarnation in it.
//!
//! Incarnation 0 is a KB never restored, and must give exactly the client id
//! every editor and daemon derives today, or every existing lineage would be
//! fenced on upgrade. Any other incarnation gives a different id, so a KB's
//! history going backwards never brings back a `(client id, clock)` pair.

use super::*;

/// The derivation as it stood before the incarnation existed, written out
/// independently: FNV-1a over the fingerprint, then the epoch's little-endian
/// bytes, folded into yrs' 53 bits. The oracle for incarnation 0.
fn reference_v0(fingerprint: &str, epoch: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in fingerprint.bytes().chain(epoch.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let folded = (h ^ (h >> 53)) & ((1u64 << 53) - 1);
    if folded < 2 {
        2
    } else {
        folded
    }
}

/// Seeded, varied inputs: real-looking and edge fingerprints, boundary and
/// random epochs. A small xorshift keeps it deterministic without a dep.
fn cases() -> Vec<(String, u64)> {
    let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut fps: Vec<String> = vec![
        String::new(),
        "SHA256:alice".into(),
        "ed25519:AAAA".into(),
        "SHA256:café-日本".into(),
    ];
    for _ in 0..12 {
        fps.push(format!("SHA256:{:016x}{:016x}", next(), next()));
    }
    let mut out = Vec::new();
    for fp in fps {
        for e in [0, 1, 2, u64::MAX, next(), next()] {
            out.push((fp.clone(), e));
        }
    }
    out
}

#[test]
fn incarnation_zero_is_the_client_id_every_peer_derives_today() {
    for (fp, epoch) in cases() {
        let want = reference_v0(&fp, epoch);
        assert_eq!(
            derive_kb_client_id_at(&fp, epoch, 0),
            want,
            "{fp:?} {epoch}"
        );
        assert_eq!(derive_kb_client_id(&fp, epoch), want, "{fp:?} {epoch}");
    }
}

#[test]
fn every_other_incarnation_gives_a_different_valid_client_id() {
    let incarnations = [
        1u64,
        2,
        0x8000_0000_0000_0000,
        u64::MAX,
        fresh_incarnation(),
    ];
    for (fp, epoch) in cases() {
        let base = derive_kb_client_id_at(&fp, epoch, 0);
        let mut seen = std::collections::BTreeSet::from([base]);
        for inc in incarnations {
            let id = derive_kb_client_id_at(&fp, epoch, inc);
            assert!(id < (1u64 << 53) && id > 1, "yrs range: {id}");
            assert!(
                seen.insert(id),
                "{fp:?} epoch {epoch} incarnation {inc}: id {id} repeats"
            );
            assert_eq!(id, derive_kb_client_id_at(&fp, epoch, inc), "deterministic");
        }
    }
}

#[test]
fn a_fresh_incarnation_is_never_zero_and_not_repeated() {
    let drawn: std::collections::BTreeSet<u64> = (0..64).map(|_| fresh_incarnation()).collect();
    assert!(!drawn.contains(&0), "0 means never restored");
    assert_eq!(drawn.len(), 64, "random, not a counter or a constant");
}

/// `update_op_ids` names exactly the ops an update carries: a second edit's
/// ids continue the first's clocks under the same client, and a different
/// client's edit shares none of them.
#[test]
fn update_op_ids_names_each_op_by_client_and_clock() {
    let a = derive_kb_client_id_at("SHA256:a", 0, 0);
    let b = derive_kb_client_id_at("SHA256:a", 0, fresh_incarnation());
    let mut doc = KbNodeDoc::new_with_client_id("n", "", "", &[], a);
    let first = update_op_ids(&doc.encode()).unwrap();
    assert!(!first.is_empty() && first.iter().all(|(c, _)| *c == a));
    let second = update_op_ids(&doc.set_title("two")).unwrap();
    let max_first = first.iter().map(|(_, k)| *k).max().unwrap();
    assert!(second.iter().all(|(c, k)| *c == a && *k > max_first));
    let mut other = KbNodeDoc::from_bytes_with_client_id(&doc.encode_state(), b).unwrap();
    let third = update_op_ids(&other.set_title("three")).unwrap();
    assert!(third.iter().all(|(c, _)| *c == b), "{third:?}");
    assert!(third.is_disjoint(&first) && third.is_disjoint(&second));
}

/// An update continuing a lineage whose earlier ops the base does not hold
/// (they were removed by a restore, or never arrived) cannot integrate and
/// stays pending, but its ops are still new and still its author's: the
/// fence must see that author whatever clock the update starts at.
#[test]
fn the_author_of_ops_the_base_cannot_integrate_is_still_named() {
    for inc in [0, fresh_incarnation()] {
        let a = derive_kb_client_id_at("SHA256:a", 3, inc);
        let b = derive_kb_client_id_at("SHA256:b", 0, inc);
        let mut doc = KbNodeDoc::new_with_client_id("n", "T", "base", &[], a);
        let base = doc.encode_state();
        let _missing = doc.set_body("base\nmissing");
        let cont = doc.set_body("base\nmissing\nnext");
        assert_eq!(update_new_op_authors(&cont, &base).unwrap(), vec![a]);
        // and an author it can integrate is named as before
        let mut other = KbNodeDoc::from_bytes_with_client_id(&base, b).unwrap();
        let ok = other.set_title("t2");
        assert_eq!(update_new_op_authors(&ok, &base).unwrap(), vec![b]);
    }
}
