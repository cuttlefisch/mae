//! RFC 8032 section 7.1's Ed25519 vectors through iroh's key type, which signs
//! with curve25519-dalek's 5.x line (via ed25519-dalek 3), and through
//! mae-mcp's `Identity`, which signs with the 4.x line (via ed25519-dalek 2).
//!
//! Why both: the daemon builds its iroh node key from the collab identity's
//! secret bytes (`iroh::SecretKey::from(identity.secret_bytes())`), so a peer's
//! mesh node ID and its trusted-peer fingerprint are the same key only while
//! both curve lines derive the same public key and the same signature from the
//! same seed. A curve25519-dalek bump (RUSTSEC-2026-0620 moved the 5.x line to
//! 5.1.0) or a backend change that broke that would split one peer into two.
//! The vectors are the fixed oracle; the cross-check pins the two lines to
//! each other.
//!
//! The vectors are shared with mae-crypto's `rfc_vectors` test, which also
//! documents how they were extracted.

use mae_mcp::identity::Identity;

const ED25519: &str = include_str!("../../shared/crypto/tests/data/rfc8032-ed25519.txt");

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

/// (name, secret, public, message, signature)
type Vector = (String, [u8; 32], [u8; 32], Vec<u8>, [u8; 64]);

fn vectors() -> Vec<Vector> {
    let v: Vec<_> = ED25519
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            assert_eq!(f.len(), 5, "malformed vector line: {l}");
            let msg = if f[3] == "-" { Vec::new() } else { hex(f[3]) };
            (f[0].to_string(), arr(f[1]), arr(f[2]), msg, arr(f[4]))
        })
        .collect();
    // A file that silently lost lines would make every loop below vacuous.
    assert_eq!(v.len(), 5, "RFC 8032 section 7.1 has five Ed25519 vectors");
    v
}

#[test]
fn iroh_keys_reproduce_rfc8032_byte_for_byte() {
    for (name, secret, public, msg, sig) in vectors() {
        let sk = iroh::SecretKey::from_bytes(&secret);
        assert_eq!(*sk.public().as_bytes(), public, "vector {name}: public key");
        let signed = sk.sign(&msg);
        assert_eq!(signed.to_bytes(), sig, "vector {name}: signature");
        let pk = iroh::PublicKey::from_bytes(&public).expect("public key decodes");
        pk.verify(&msg, &iroh::Signature::from_bytes(&sig))
            .unwrap_or_else(|e| panic!("vector {name}: verify: {e:?}"));
        for bit in [0usize, 255, 256, 511] {
            let mut bad = sig;
            bad[bit / 8] ^= 1 << (bit % 8);
            assert!(
                pk.verify(&msg, &iroh::Signature::from_bytes(&bad)).is_err(),
                "vector {name}: signature bit {bit} flipped still verifies"
            );
        }
    }
}

#[test]
fn an_identity_and_its_iroh_node_key_are_one_key() {
    for (name, secret, public, msg, sig) in vectors() {
        let id = Identity::from_seed(&secret, "rfc8032");
        let node = iroh::SecretKey::from(id.secret_bytes());
        assert_eq!(id.secret_bytes(), secret, "vector {name}: seed round-trip");
        assert_eq!(
            id.public().to_bytes(),
            *node.public().as_bytes(),
            "vector {name}: the identity and its node key differ"
        );
        assert_eq!(
            id.public().to_bytes(),
            public,
            "vector {name}: identity public key"
        );
        assert_eq!(
            id.sign(&msg),
            sig.to_vec(),
            "vector {name}: identity signature"
        );
        assert_eq!(
            node.sign(&msg).to_bytes(),
            sig,
            "vector {name}: node signature"
        );
        // Each line verifies the other's signature.
        assert!(
            id.public().verify(&msg, &node.sign(&msg).to_bytes()),
            "vector {name}: the identity refuses the node key's signature"
        );
        let mut tampered = msg.clone();
        tampered.push(0);
        assert!(
            !id.public().verify(&tampered, &sig),
            "vector {name}: a longer message verifies"
        );
    }
}
