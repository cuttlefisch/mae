//! The published Ed25519 (RFC 8032 section 7.1) and X25519 (RFC 7748 section
//! 6.1) test vectors, run through the curve library mae-crypto signs and wraps
//! keys with.
//!
//! Why: RFC 8032 signing is deterministic, so a key, a public key and a
//! signature are fixed bytes. Every correct curve25519-dalek backend (serial,
//! fiat, simd) must reproduce them exactly. RUSTSEC-2026-0620 was a backend
//! that did not: its AVX-512 code could compute a wrong scalar multiplication.
//! These vectors are the oracle that a dependency bump, a backend change or a
//! build flag leaves every signature and key byte-identical. Each vector also
//! has the attacker's case: one flipped bit in the signature, the message or
//! the public key must not verify.
//!
//! The vectors live in `tests/data/` and were extracted from the RFC texts by
//! script, never typed (each file names its source and that source's sha256).
//! The daemon's `rfc8032_iroh_keys` test reads the same Ed25519 file through
//! iroh's key type, which uses the curve25519-dalek 5.x line.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use x25519_dalek::{PublicKey, StaticSecret};

const ED25519: &str = include_str!("data/rfc8032-ed25519.txt");
const X25519: &str = include_str!("data/rfc7748-x25519.txt");

fn hex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd-length hex");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
        .collect()
}

fn arr<const N: usize>(s: &str) -> [u8; N] {
    hex(s).try_into().expect("wrong length")
}

struct Ed25519Vector {
    name: String,
    secret: [u8; 32],
    public: [u8; 32],
    message: Vec<u8>,
    signature: [u8; 64],
}

fn ed25519_vectors() -> Vec<Ed25519Vector> {
    ED25519
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            assert_eq!(f.len(), 5, "malformed vector line: {l}");
            Ed25519Vector {
                name: f[0].to_string(),
                secret: arr(f[1]),
                public: arr(f[2]),
                message: if f[3] == "-" { Vec::new() } else { hex(f[3]) },
                signature: arr(f[4]),
            }
        })
        .collect()
}

fn flip(bytes: &mut [u8], bit: usize) {
    bytes[bit / 8] ^= 1 << (bit % 8);
}

#[test]
fn every_rfc8032_vector_is_present() {
    // A data file that silently lost lines would make the loops below vacuous.
    let names: Vec<String> = ed25519_vectors().into_iter().map(|v| v.name).collect();
    assert_eq!(names, ["1", "2", "3", "1024", "SHA(abc)"]);
    let v = ed25519_vectors();
    assert_eq!(v[3].message.len(), 1023);
    assert_eq!(v[4].message.len(), 64);
}

#[test]
fn rfc8032_keys_and_signatures_are_reproduced_byte_for_byte() {
    for v in ed25519_vectors() {
        let sk = SigningKey::from_bytes(&v.secret);
        assert_eq!(
            sk.verifying_key().to_bytes(),
            v.public,
            "vector {}: public key",
            v.name
        );
        assert_eq!(
            sk.sign(&v.message).to_bytes(),
            v.signature,
            "vector {}: signature",
            v.name
        );
        let vk = VerifyingKey::from_bytes(&v.public).expect("public key decodes");
        let sig = Signature::from_bytes(&v.signature);
        vk.verify_strict(&v.message, &sig)
            .unwrap_or_else(|e| panic!("vector {}: verify_strict: {e}", v.name));
        vk.verify(&v.message, &sig)
            .unwrap_or_else(|e| panic!("vector {}: verify: {e}", v.name));
    }
}

#[test]
fn rfc8032_signatures_refuse_any_single_flipped_bit() {
    for v in ed25519_vectors() {
        let vk = VerifyingKey::from_bytes(&v.public).expect("public key decodes");
        // Every bit of the signature: R and S both bind.
        for bit in 0..512 {
            let mut s = v.signature;
            flip(&mut s, bit);
            assert!(
                vk.verify_strict(&v.message, &Signature::from_bytes(&s))
                    .is_err(),
                "vector {}: signature bit {bit} flipped still verifies",
                v.name
            );
        }
        // The first, a middle and the last bit of a non-empty message.
        if !v.message.is_empty() {
            let bits = v.message.len() * 8;
            for bit in [0, bits / 2, bits - 1] {
                let mut m = v.message.clone();
                flip(&mut m, bit);
                assert!(
                    vk.verify_strict(&m, &Signature::from_bytes(&v.signature))
                        .is_err(),
                    "vector {}: message bit {bit} flipped still verifies",
                    v.name
                );
            }
        }
        // Another vector's key over this message and signature.
        let other = ed25519_vectors()
            .into_iter()
            .find(|o| o.name != v.name)
            .unwrap();
        let other_vk = VerifyingKey::from_bytes(&other.public).unwrap();
        assert!(
            other_vk
                .verify_strict(&v.message, &Signature::from_bytes(&v.signature))
                .is_err(),
            "vector {}: verifies under vector {}'s key",
            v.name,
            other.name
        );
    }
}

#[test]
fn rfc7748_x25519_agreement_is_reproduced() {
    let line = X25519
        .lines()
        .find(|l| !l.starts_with('#') && !l.trim().is_empty())
        .expect("one vector line");
    let f: Vec<&str> = line.split(' ').collect();
    assert_eq!(f.len(), 5, "malformed vector line: {line}");
    let a = StaticSecret::from(arr::<32>(f[0]));
    let b = StaticSecret::from(arr::<32>(f[2]));
    let (a_pub, b_pub, k) = (arr::<32>(f[1]), arr::<32>(f[3]), arr::<32>(f[4]));
    assert_eq!(PublicKey::from(&a).to_bytes(), a_pub, "Alice's public key");
    assert_eq!(PublicKey::from(&b).to_bytes(), b_pub, "Bob's public key");
    assert_eq!(
        a.diffie_hellman(&PublicKey::from(b_pub)).to_bytes(),
        k,
        "Alice's shared secret"
    );
    assert_eq!(
        b.diffie_hellman(&PublicKey::from(a_pub)).to_bytes(),
        k,
        "Bob's shared secret"
    );
}
