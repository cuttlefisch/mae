//! `sign_rollback_op` and `rollback_op_canonical_bytes` (ADR-116 Amendment 2)
//! against the verifier the daemon runs (`RollbackOp::verify`): the pinned
//! vector, each changed field failing, and the requests the encoding cannot
//! carry refused with their codes.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mae_crypto::rollback_op::RollbackOp;
use mae_crypto_wasm::api::{call, Op};
use serde_json::{json, Value};

fn resp(op: Op, req: &Value) -> Value {
    serde_json::from_str(&call(op as u32, req.to_string().as_bytes())).expect("JSON")
}

fn ok(op: Op, req: Value) -> Value {
    let r = resp(op, &req);
    assert_eq!(r["ok"], true, "{op:?} {req}: {r}");
    r["result"].clone()
}

fn code(op: Op, req: Value) -> String {
    let r = resp(op, &req);
    assert_eq!(r["ok"], false, "{op:?} {req}: {r}");
    r["code"].as_str().unwrap().to_string()
}

fn key() -> Value {
    ok(
        Op::ImportSeed,
        json!({ "seed": STANDARD.encode([0x5au8; 32]) }),
    )
}

/// mae-crypto's pinned vector: restore v3, seen with v12 the latest.
fn restore(key: &Value) -> Value {
    json!({ "key": key["key"], "kb_id": "kb-alpha", "node_id": "concept:buffer", "seq": 3,
            "base_seq": 12, "epoch": "7", "issued_at": 1_790_000_000u64 })
}

/// The op the daemon rebuilds from `kb/history.rollback`'s params.
fn as_daemon_reads(h: &Value) -> (RollbackOp, Vec<u8>, [u8; 32]) {
    let op = RollbackOp {
        kb_id: h["kb_id"].as_str().unwrap().into(),
        node_id: h["node_id"].as_str().unwrap().into(),
        seq: h["seq"].as_u64().unwrap(),
        base_seq: h["base_seq"].as_u64().unwrap(),
        author: h["author"].as_str().unwrap().into(),
        epoch: h["epoch"].as_str().unwrap().parse().unwrap(),
        issued_at: h["issued_at"].as_u64().unwrap(),
    };
    let sig = STANDARD.decode(h["sig"].as_str().unwrap()).unwrap();
    let pk: [u8; 32] = STANDARD
        .decode(h["author_pubkey"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    (op, sig, pk)
}

/// The WASM signature is mae-crypto's pinned vector, and the daemon's
/// verifier accepts it.
#[test]
fn a_signed_rollback_request_is_the_pinned_vector_and_verifies() {
    let h = ok(Op::SignRollbackOp, restore(&key()));
    let sig_hex: String = STANDARD
        .decode(h["sig"].as_str().unwrap())
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(sig_hex, "7e49f96717f1e2b2abe8c957bcc66c6a144781cc8692983c568c033842ea93f7fb6365355cea1a9910ebc7d26912f9093c55c618018c1de0b36def70afd0bb01");
    let (op, sig, pk) = as_daemon_reads(&h);
    assert!(op.verify(&sig, &pk));
}

/// Each field is bound: a request verifies only as signed.
#[test]
fn every_field_is_bound() {
    let h = ok(Op::SignRollbackOp, restore(&key()));
    let (op, sig, pk) = as_daemon_reads(&h);
    for changed in [
        RollbackOp {
            seq: 2,
            ..op.clone()
        },
        RollbackOp {
            base_seq: 13,
            ..op.clone()
        },
        RollbackOp {
            node_id: "concept:other".into(),
            ..op.clone()
        },
        RollbackOp {
            kb_id: "kb-beta".into(),
            ..op.clone()
        },
        RollbackOp {
            epoch: 8,
            ..op.clone()
        },
        RollbackOp {
            issued_at: 1,
            ..op.clone()
        },
    ] {
        assert!(!changed.verify(&sig, &pk), "{changed:?}");
    }
}

/// The canonical bytes for an outside key are exactly what the daemon
/// verifies, and the fields match `sign_rollback_op`'s.
#[test]
fn canonical_bytes_match_what_the_daemon_verifies() {
    let k = key();
    let mut req = restore(&k);
    req.as_object_mut().unwrap().remove("key");
    req["author_pubkey"] = k["public_key"].clone();
    let u = ok(Op::RollbackOpCanonicalBytes, req);
    let signed = ok(Op::SignRollbackOp, restore(&k));
    let (op, _, _) = as_daemon_reads(&signed);
    assert_eq!(
        STANDARD.decode(u["canonical"].as_str().unwrap()).unwrap(),
        op.canonical_bytes()
    );
    for f in ["author", "author_pubkey", "epoch", "seq", "base_seq"] {
        assert_eq!(u[f], signed[f], "{f}");
    }
}

/// A change to a request.
type Edit = dyn Fn(&mut Value);

/// What the encoding cannot carry, a restore of nothing, and malformed
/// requests are refused with their codes, before anything is signed.
#[test]
fn unencodable_and_malformed_requests_are_refused() {
    let k = key();
    let with = |f: &dyn Fn(&mut Value)| {
        let mut r = restore(&k);
        f(&mut r);
        r
    };
    let m = Op::SignRollbackOp;
    let cases: [(&Edit, &str); 8] = [
        (&|r| r["node_id"] = json!("x\u{0}y"), "nul-in-field"),
        (&|r| r["kb_id"] = json!(""), "empty-field"),
        (&|r| r["seq"] = json!(0), "seq-not-before-base"),
        (&|r| r["seq"] = json!(12), "seq-not-before-base"),
        (&|r| r["seq"] = json!(13), "seq-not-before-base"),
        (&|r| r["epoch"] = json!("07"), "bad-request"),
        (&|r| r["key"] = json!(99_999), "no-key"),
        (&|r| r["extra"] = json!(1), "bad-request"),
    ];
    for (f, want) in cases {
        assert_eq!(code(m, with(f)), want);
    }
    let mut both = restore(&k);
    both["author_pubkey"] = k["public_key"].clone();
    assert_eq!(code(m, both), "bad-request", "a key and an outside key");
}
