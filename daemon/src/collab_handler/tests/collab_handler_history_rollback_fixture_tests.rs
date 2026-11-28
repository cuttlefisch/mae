//! `docs/verification/fixtures/kb-history/rollback.json`: a restore request
//! (ADR-116 P4 + Amendment 2) as mae-web signs and sends it, and what the
//! daemon answers: the request vector (mae-crypto's pinned one), a real
//! restore, its refusals, a replay, and `kb/history.checkpoint {if_changed}`.
//! Written with `MAE_BLESS_FIXTURES` set; compared whole after the
//! normalisation it states.

use super::collab_handler_history_rollback_tests::{now, page, request, PAGE};
use super::collab_handler_history_tests::error_kind;
use super::collab_handler_hub_verify_tests::{Hv, Key, KB};
use super::*;
use mae_sync::rollback_op::RollbackOp;

/// The requester: mae-crypto's test seed, so its fingerprint and key are
/// the same in every run.
fn dana() -> Key {
    let id = Arc::new(mae_mcp::identity::Identity::from_seed(&[0x5a; 32], "dana"));
    let (fp, pk) = (id.fingerprint(), id.public().to_bytes());
    Key { id, fp, pk }
}

/// What the requester's fingerprint is written as in the fixture.
const FP_MARKER: &str = "<the requester's fingerprint: mae-crypto's fingerprint of author_pubkey>";

/// mae-crypto's pinned vector, as the fields a client sends.
fn vector(k: &Key) -> serde_json::Value {
    let op = RollbackOp {
        kb_id: "kb-alpha".into(),
        node_id: "concept:buffer".into(),
        seq: 3,
        base_seq: 12,
        author: k.fp.clone(),
        epoch: 7,
        issued_at: 1_790_000_000,
    };
    let sig = op.sign(&k.id.secret_bytes());
    let hex: String = sig.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "7e49f96717f1e2b2abe8c957bcc66c6a144781cc8692983c568c033842ea93f7fb6365355cea1a9910ebc7d26912f9093c55c618018c1de0b36def70afd0bb01", "mae-crypto's pinned vector");
    serde_json::json!({
        "canonical": update_to_base64(&op.canonical_bytes()),
        "params": {"kb_id": op.kb_id, "node_id": op.node_id, "seq": op.seq,
            "base_seq": op.base_seq, "author": op.author, "author_pubkey": update_to_base64(&k.pk),
            "epoch": "7", "issued_at": op.issued_at, "sig": update_to_base64(&sig)},
    })
}

/// The values that differ between runs, replaced by a marker after their
/// shape is checked: hashes keyed by the KB's random history key, the clock,
/// and a signature over the clock.
fn normalise(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                let s = x.as_str().unwrap_or_default().to_string();
                let marker = match k.as_str() {
                    "content_hash" | "entry_hash" => {
                        assert!(
                            s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()),
                            "{k}: {s}"
                        );
                        "<64 hex>"
                    }
                    "created_at" => {
                        assert!(humantime::parse_rfc3339(&s).is_ok(), "{k}: {s}");
                        "<RFC 3339, the daemon's clock>"
                    }
                    "issued_at" => {
                        assert!(x.is_u64(), "{k}: {x}");
                        "<unix seconds, the client's clock>"
                    }
                    "sig" => {
                        assert_eq!(mae_sync::encoding::base64_to_update(&s).unwrap().len(), 64);
                        "<64-byte Ed25519 signature, base64>"
                    }
                    _ => {
                        normalise(x);
                        continue;
                    }
                };
                *x = serde_json::json!(marker);
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(normalise),
        _ => {}
    }
}

fn answer(r: &JsonRpcResponse) -> serde_json::Value {
    match (&r.result, &r.error) {
        (Some(v), _) => serde_json::json!({ "result": v }),
        (None, Some(e)) => {
            let reason = e
                .data
                .as_deref()
                .map_or(serde_json::Value::Null, |d| d["reason"].clone());
            serde_json::json!({ "error": { "kind": error_kind(r), "reason": reason } })
        }
        _ => unreachable!(),
    }
}

/// One exchange: the params sent and the answer, normalised.
async fn exchange(h: &mut Hv, who: &Key, name: &str, msg: serde_json::Value) -> serde_json::Value {
    let r = h.call(who.bearer(), msg.clone()).await;
    let mut v = serde_json::json!({"name": name, "method": msg["method"], "params": msg["params"],
        "answer": answer(&r)});
    normalise(&mut v);
    v
}

/// The refusals a client must handle, each with its kind and reason.
async fn refusals(h: &mut Hv, k: &Key, epoch: u64) -> Vec<serde_json::Value> {
    let t = now();
    let mut unsigned = request(k, epoch, 1, 3, t);
    unsigned["params"].as_object_mut().unwrap().remove("sig");
    let mut forged = request(k, epoch, 1, 3, t);
    forged["params"]["seq"] = serde_json::json!(2);
    let cases = [
        ("refused: unsigned", unsigned),
        ("refused: a field changed after signing", forged),
        ("refused: a stale epoch", request(k, epoch + 1, 1, 3, t)),
        (
            "refused: issued 10 minutes ago",
            request(k, epoch, 1, 3, t - 600),
        ),
        (
            "refused: from a version behind the latest",
            request(k, epoch, 1, 2, t),
        ),
    ];
    let mut out = Vec::new();
    for (name, msg) in cases {
        out.push(exchange(h, k, name, msg).await);
    }
    out
}

fn checkpoint_msg(if_changed: bool) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/history.checkpoint",
        "params":{"kb_id": KB, "node_id": PAGE, "name": "after the restore", "if_changed": if_changed}})
}

/// Write the fixture when blessing, then compare it whole.
fn check_fixture(fixture: &serde_json::Value) {
    let path = format!(
        "{}/../docs/verification/fixtures/kb-history/rollback.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
    let pinned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        &pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

#[tokio::test]
async fn the_rollback_fixture_is_what_the_daemon_answers() {
    let (mut h, k, _, _) = page().await;
    let d = dana();
    let add = kb_member_msg("kb/add_member", KB, &d.fp, Some("editor"));
    assert!(h.call(k.owner.bearer(), add).await.error.is_none());
    let epoch = h.epoch(&d).await;

    let mut cases = refusals(&mut h, &d, epoch).await;
    let restore = request(&d, epoch, 1, 3, now());
    cases.push(
        exchange(
            &mut h,
            &d,
            "restore version 1, seen with 3 the latest",
            restore.clone(),
        )
        .await,
    );
    cases.push(exchange(&mut h, &d, "refused: the same request again", restore).await);
    cases.push(
        exchange(
            &mut h,
            &d,
            "checkpoint if_changed, nothing changed",
            checkpoint_msg(true),
        )
        .await,
    );
    cases.push(
        exchange(
            &mut h,
            &d,
            "checkpoint without if_changed",
            checkpoint_msg(false),
        )
        .await,
    );

    let fixture = serde_json::json!({
        "about": "kb/history.rollback (ADR-116 P4 + Amendment 2) as a client signs and sends it, and what the daemon answers, on a page whose versions are A (1), B (2) and C (3, named). The requester's key is mae-crypto's test seed (0x5a repeated), so its fingerprint is fixed. Generated by daemon/src/collab_handler/tests/collab_handler_history_rollback_fixture_tests.rs.",
        "normalised": "content_hash and entry_hash (keyed by each KB's random history key), created_at (the daemon's clock), issued_at (the client's clock, which must be within 5 minutes of the daemon's) and sig (a signature over issued_at) are replaced by markers after their shape is checked; the requester's fingerprint is written as a marker everywhere, including in summaries (derive it from author_pubkey; the canonical bytes carry it). Every other value is exactly as sent or answered.",
        "vector": vector(&d),
        "vector_note": "mae-crypto's pinned rollback vector (rollback_op_tests.rs; signRollbackOp in mae-crypto-wasm 0.5.0 gives the same sig): canonical is the exact signed bytes, params what kb/history.rollback reads.",
        "cases": cases,
    });
    // The requester's fingerprint, though a test seed's, has the shape of a
    // real key's: it is written as a marker, and a client derives it from
    // `author_pubkey` (mae-crypto's `fingerprint` op).
    let text = fixture.to_string().replace(&d.fp, FP_MARKER);
    check_fixture(&serde_json::from_str(&text).unwrap());
}
