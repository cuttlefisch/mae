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
