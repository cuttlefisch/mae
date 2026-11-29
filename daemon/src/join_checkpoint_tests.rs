//! ADR-036 Amendment 3: an owner's `kb/join` reply checked by a joiner, with
//! fresh keys. Each refusal is a case a relay (or a lying owner) could serve;
//! each acceptance pins that the refusals are selective.

use super::*;
use crate::doc_editors::Attribution;
use crate::storage::SqliteBackend;
use mae_mcp::identity::Identity;
use mae_sync::kb::{Role, TransportPolicy};
use mae_sync::yrs::updates::decoder::Decode;
use mae_sync::yrs::{Map, ReadTxn, StateVector, Transact, Update};
use std::sync::Arc;

const KB: &str = "kbj";
const BY: Attribution<'static> = Attribution::Principal("seed");

struct Pair {
    owner: Arc<DocStore>,
    joiner: Arc<DocStore>,
    me: String,
}

fn store() -> Arc<DocStore> {
    Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        500,
    ))
}

/// An owner holding KB `KB` with nodes `n` and `m`, and a joiner (`me`, an
/// editor) that has anchored the KB to the owner's key and holds nothing yet.
async fn pair() -> Pair {
    let id = Arc::new(Identity::generate("owner"));
    let owner = store();
    owner.set_signer(Arc::clone(&id));
    let joiner_id = Identity::generate("joiner");
    let me = joiner_id.fingerprint();
    let mut coll = KbCollectionDoc::new_owned(KB, &id.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::P2p);
    coll.upsert_member(&me, "joiner", Role::Editor);
    for (n, t) in [("n", "N"), ("m", "M")] {
        let _ = coll.add_node(n, t);
        let doc = KbNodeDoc::new_with_client_id_created_at(n, t, "Body.", &[], 1, 1_700_000_000);
        owner
            .share_doc(&mae_sync::kb_node_doc_name(KB, n), &doc.encode_state(), BY)
            .await
            .unwrap();
    }
    owner
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), BY)
        .await
        .unwrap();
    let joiner = store();
    joiner
        .set_kb_anchor(KB, id.public().to_bytes())
        .await
        .unwrap();
    Pair { owner, joiner, me }
}

/// The owner's `kb/join` result: every node whole, or as a diff from the
/// joiner's own copy where `diff_from_joiner`, with its checkpoint.
async fn reply(p: &Pair, issued_at: u64, diff_from_joiner: bool) -> Value {
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let ids = vec!["m".to_string(), "n".to_string()];
    let mut nodes = Vec::new();
    let mut svs = std::collections::HashMap::new();
    for id in &ids {
        let name = mae_sync::kb_node_doc_name(KB, id);
        let held = p.joiner.has_durable_doc(&name).await;
        let node = if diff_from_joiner && held {
            let (_, sv) = p.joiner.encode_state_and_sv(&name).await.unwrap();
            svs.insert(id.clone(), sv);
            json!({"id": id})
        } else {
            let state = p.owner.encode_state(&name).await.unwrap();
            json!({"id": id, "state": update_to_base64(&state)})
        };
        nodes.push(node);
    }
    let checkpoint = build(&p.owner, KB, (&coll, &mut nodes), &svs, (0, issued_at))
        .await
        .unwrap();
    json!({"kb_id": KB, "collection_state": update_to_base64(&coll), "nodes": nodes,
           "epoch": 0, "checkpoint": checkpoint})
}

async fn check_it(p: &Pair, r: &Value) -> Result<Checked, String> {
    check(&p.joiner, KB, &p.me, r).await
}

/// Apply `r`'s collection and nodes to the joiner, as the dialer does once a
/// reply verified.
async fn merge(p: &Pair, r: &Value) {
    let b = |v: &Value| base64_to_update(v.as_str().unwrap()).unwrap();
    p.joiner
        .apply_update(&format!("kbc:{KB}"), &b(&r["collection_state"]), None, BY)
        .await
        .unwrap();
    for n in r["nodes"].as_array().unwrap() {
        let name = mae_sync::kb_node_doc_name(KB, n["id"].as_str().unwrap());
        let payload = n.get("state").or_else(|| n.get("diff")).unwrap();
        p.joiner
            .apply_update(&name, &b(payload), None, BY)
            .await
            .unwrap();
    }
}

/// Edit node `id` on `store` through the node API, as client `client`.
async fn edit(store: &DocStore, id: &str, client: u64, f: impl FnOnce(&mut KbNodeDoc) -> Vec<u8>) {
    let name = mae_sync::kb_node_doc_name(KB, id);
    let state = store.encode_state(&name).await.unwrap();
    let mut doc = KbNodeDoc::from_bytes_with_client_id(&state, client).unwrap();
    let up = f(&mut doc);
    store.apply_update(&name, &up, None, BY).await.unwrap();
}

/// `state` with `f` applied on its raw yrs document, as a relay would.
fn raw(state: &[u8], f: impl FnOnce(&mae_sync::yrs::Doc)) -> Vec<u8> {
    let doc = mae_sync::yrs::Doc::with_client_id(4242);
    doc.transact_mut()
        .apply_update(Update::decode_v1(state).unwrap())
        .unwrap();
    f(&doc);
    let out = doc
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    out
}

fn set_node_state(r: &mut Value, id: &str, state: &[u8]) {
    for n in r["nodes"].as_array_mut().unwrap() {
        if n["id"] == id {
            *n = json!({"id": id, "state": update_to_base64(state)});
        }
    }
}

#[tokio::test]
async fn a_fresh_join_verifies_what_the_owner_signed() {
    let p = pair().await;
    let r = reply(&p, 100, false).await;
    assert_eq!(
        check_it(&p, &r).await,
        Ok(Checked::Verified { issued_at: 100 })
    );
}

#[tokio::test]
async fn a_reply_without_a_checkpoint_is_refused_with_the_upgrade_message() {
    let p = pair().await;
    let mut r = reply(&p, 100, false).await;
    r.as_object_mut().unwrap().remove("checkpoint");
    assert_eq!(check_it(&p, &r).await, Err(MISSING.to_string()));
}

/// Each way the reply can differ from what the KB's anchor signed.
#[tokio::test]
async fn a_reply_the_anchor_did_not_sign_is_refused() {
    let p = pair().await;
    let good = reply(&p, 100, false).await;
    let mut cases: Vec<(&str, Value)> = Vec::new();

    let mut r = good.clone();
    let other = store();
    other.set_signer(Arc::new(Identity::generate("not the owner")));
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let mut nodes = r["nodes"].as_array().unwrap().clone();
    let no_svs = std::collections::HashMap::new();
    r["checkpoint"] = build(&other, KB, (&coll, &mut nodes), &no_svs, (0, 100))
        .await
        .unwrap();
    cases.push(("another key", r));

    let mut r = good.clone();
    let mut c = KbCollectionDoc::from_bytes(&coll).unwrap();
    let _ = c.add_node("x", "Smuggled");
    r["collection_state"] = json!(update_to_base64(&c.encode_state()));
    cases.push(("another node list", r));

    let mut r = good.clone();
    let mut n = KbNodeDoc::from_bytes(
        &p.owner
            .encode_state(&mae_sync::kb_node_doc_name(KB, "n"))
            .await
            .unwrap(),
    )
    .unwrap();
    let _ = n.set_body("Not what the owner signed.");
    set_node_state(&mut r, "n", &n.encode_state());
    cases.push(("another node state", r));

    let mut r = good.clone();
    r["nodes"].as_array_mut().unwrap().pop();
    cases.push(("a node left out", r));

    let mut r = good.clone();
    r["checkpoint"]["sig"] = json!(update_to_base64(&[7u8; 64]));
    cases.push(("a forged signature", r));

    let mut r = good.clone();
    r["checkpoint"]["issued_at"] = json!(101);
    cases.push(("a field changed after signing", r));

    for (what, r) in cases {
        assert!(check_it(&p, &r).await.is_err(), "{what}");
    }
}

/// H2's closure: content neither reading reads is refused even when the
/// owner signed the node (a lying owner, or a legacy document).
#[tokio::test]
async fn a_node_holding_content_no_checkpoint_reads_is_refused() {
    let p = pair().await;
    let name = mae_sync::kb_node_doc_name(KB, "n");
    let state = p.owner.encode_state(&name).await.unwrap();
    let extra = raw(&state, |d| {
        let m = d.get_or_insert_map("hidden");
        let mut t = d.transact_mut();
        m.insert(&mut t, "k", "v");
    });
    p.owner.apply_update(&name, &extra, None, BY).await.unwrap();
    let r = reply(&p, 100, false).await;
    let err = check_it(&p, &r).await.unwrap_err();
    assert!(err.contains("root:hidden"), "{err}");
}

#[tokio::test]
async fn a_replayed_checkpoint_is_refused_and_an_equal_one_is_not() {
    let p = pair().await;
    p.joiner.record_join_checkpoint(KB, 100).await.unwrap();
    assert!(
        check_it(&p, &reply(&p, 99, false).await).await.is_err(),
        "older"
    );
    assert!(
        check_it(&p, &reply(&p, 100, false).await).await.is_ok(),
        "equal"
    );
    p.joiner.record_join_checkpoint(KB, 50).await.unwrap();
    assert_eq!(
        p.joiner.last_join_checkpoint(KB).await.unwrap(),
        Some(100),
        "the floor never moves back"
    );
}

#[tokio::test]
async fn a_checkpoint_below_the_joiners_epoch_is_refused() {
    let p = pair().await;
    let r = reply(&p, 100, false).await;
    merge(&p, &r).await;
    // A role change gives the joiner a new, non-zero epoch (#72).
    let (st, _) = p
        .joiner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let mut c = KbCollectionDoc::from_bytes(&st).unwrap();
    let up = c.upsert_member(&p.me, "joiner", Role::Viewer);
    p.joiner
        .apply_update(&format!("kbc:{KB}"), &up, None, BY)
        .await
        .unwrap();
    assert!(c.epoch_of(&p.me) > 0);
    let err = check_it(&p, &reply(&p, 200, false).await)
        .await
        .unwrap_err();
    assert!(err.contains("below this daemon's"), "{err}");
}

/// A reconnect: the owner moved on, the joiner did not. Its copy plus the
/// diff is the owner's state.
#[tokio::test]
async fn a_reconnect_from_a_covered_copy_verifies() {
    let p = pair().await;
    let r = reply(&p, 100, false).await;
    merge(&p, &r).await;
    edit(&p.owner, "n", 1, |d| d.set_body("The owner edited it.")).await;
    let r = reply(&p, 200, true).await;
    assert!(r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n.get("diff").is_some()));
    assert_eq!(
        check_it(&p, &r).await,
        Ok(Checked::Verified { issued_at: 200 })
    );
}

/// A joiner holding an unsent edit, or an unsent deletion (which moves no
/// clock), cannot use its copy as the base: that node is asked for whole.
#[tokio::test]
async fn a_node_with_unsent_changes_is_asked_for_again_whole() {
    for deletion in [false, true] {
        let p = pair().await;
        let r = reply(&p, 100, false).await;
        merge(&p, &r).await;
        let name = mae_sync::kb_node_doc_name(KB, "n");
        if deletion {
            let st = p.joiner.encode_state(&name).await.unwrap();
            let gone = raw(&st, |d| {
                let m = d.get_or_insert_map("node");
                let mut t = d.transact_mut();
                if let Some(mae_sync::yrs::Out::YText(b)) = m.get(&t, "body") {
                    mae_sync::yrs::Text::remove_range(&b, &mut t, 0, 2);
                }
            });
            p.joiner.apply_update(&name, &gone, None, BY).await.unwrap();
        } else {
            edit(&p.joiner, "n", 9, |d| d.set_title("Unsent")).await;
        }
        let r = reply(&p, 200, true).await;
        let mut want = BTreeSet::new();
        want.insert("n".to_string());
        assert_eq!(
            check_it(&p, &r).await,
            Ok(Checked::Refetch(want)),
            "deletion={deletion}"
        );
        // Asked for whole, it verifies (its own change is never part of the check).
        let r = reply(&p, 200, false).await;
        assert!(check_it(&p, &r).await.is_ok(), "deletion={deletion}");
    }
}

/// An E2E node: a blob swapped under its op id is caught, whoever signed.
#[tokio::test]
async fn an_e2e_node_with_a_swapped_blob_is_refused() {
    let p = pair().await;
    let key = mae_sync::content_crypto::ContentKey::generate();
    let (op_id, sealed) = mae_sync::op_set::seal_op(&[], &key, b"plaintext", 31).unwrap();
    let opset = mae_sync::op_set::merge(&[], &sealed).unwrap();
    let name = mae_sync::kb_node_doc_name(KB, "e");
    p.owner.share_doc(&name, &opset, BY).await.unwrap();
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let mut c = KbCollectionDoc::from_bytes(&coll).unwrap();
    let up = c.add_node("e", "");
    p.owner
        .apply_update(&format!("kbc:{KB}"), &up, None, BY)
        .await
        .unwrap();
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let mut sent = vec![json!({"id": "e", "state": update_to_base64(&opset)})];
    let no_svs = std::collections::HashMap::new();
    let cp = build(&p.owner, KB, (&coll, &mut sent), &no_svs, (0, 100))
        .await
        .unwrap();
    let good = json!({"kb_id": KB, "collection_state": update_to_base64(&coll),
        "nodes": [{"id": "e", "state": update_to_base64(&opset)}], "epoch": 0, "checkpoint": cp});
    // Signed for one node only: the reply's list holds three, but entries
    // cover the nodes sent, and the list digest covers the list.
    assert!(
        check_it(&p, &good).await.is_ok(),
        "{:?}",
        check_it(&p, &good).await
    );
    let swapped = raw(&opset, |d| {
        let ops = d.get_or_insert_map("ops");
        let mut t = d.transact_mut();
        ops.insert(&mut t, op_id.as_str(), "c3dhcHBlZA==");
    });
    let mut bad = good.clone();
    set_node_state(&mut bad, "e", &swapped);
    assert!(check_it(&p, &bad).await.is_err());
}

/// H5 is stored data: the floor survives a restart (rule (b)).
#[tokio::test]
async fn the_last_verified_checkpoint_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    {
        let s = DocStore::new(Arc::new(SqliteBackend::open(&path).unwrap()), 500);
        s.record_join_checkpoint(KB, 1234).await.unwrap();
    }
    let s = DocStore::new(Arc::new(SqliteBackend::open(&path).unwrap()), 500);
    assert_eq!(s.last_join_checkpoint(KB).await.unwrap(), Some(1234));
    assert_eq!(s.last_join_checkpoint("other").await.unwrap(), None);
}

/// The owner signs what it serves: an edit landing between the payload and
/// the signature leaves the reply consistent, for a whole node and a diff.
#[tokio::test]
async fn a_write_while_the_reply_is_built_does_not_break_it() {
    let p = pair().await;
    merge(&p, &reply(&p, 100, false).await).await;
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let m = mae_sync::kb_node_doc_name(KB, "m");
    let n = mae_sync::kb_node_doc_name(KB, "n");
    let whole = p.owner.encode_state(&m).await.unwrap();
    let (_, sv) = p.joiner.encode_state_and_sv(&n).await.unwrap();
    // As kb/join builds it: a diff read now, before the edit below.
    let (stale, _) = p.owner.encode_diff_and_sv(&n, &sv).await.unwrap();
    let mut nodes = vec![
        json!({"id": "m", "state": update_to_base64(&whole)}),
        json!({"id": "n", "diff": update_to_base64(&stale)}),
    ];
    let mut svs = std::collections::HashMap::new();
    svs.insert("n".to_string(), sv);
    // Both nodes change after the payloads were read.
    edit(&p.owner, "m", 1, |d| d.set_body("Edited meanwhile.")).await;
    edit(&p.owner, "n", 1, |d| d.set_body("Edited meanwhile.")).await;
    let cp = build(&p.owner, KB, (&coll, &mut nodes), &svs, (0, 200))
        .await
        .unwrap();
    let r = json!({"kb_id": KB, "collection_state": update_to_base64(&coll), "nodes": nodes,
        "epoch": 0, "checkpoint": cp});
    assert_eq!(
        check_it(&p, &r).await,
        Ok(Checked::Verified { issued_at: 200 })
    );
    // The diff node's state vector is the signed reading's, not the earlier one.
    let (_, now_sv) = p.owner.encode_state_and_sv(&n).await.unwrap();
    assert_eq!(r["nodes"][1]["sv"], json!(update_to_base64(&now_sv)));
}

/// The whole collection is signed, not only its node list: a roster change
/// under the same list is refused.
#[tokio::test]
async fn a_collection_changed_beyond_its_node_list_is_refused() {
    let p = pair().await;
    let mut r = reply(&p, 100, false).await;
    let b = base64_to_update(r["collection_state"].as_str().unwrap()).unwrap();
    let mut c = KbCollectionDoc::from_bytes(&b).unwrap();
    let _ = c.upsert_member(
        &Identity::generate("smuggled").fingerprint(),
        "x",
        Role::Owner,
    );
    r["collection_state"] = json!(update_to_base64(&c.encode_state()));
    let err = check_it(&p, &r).await.unwrap_err();
    assert!(err.contains("collection is not the one"), "{err}");
}

/// A checkpoint from the future would raise the floor past every honest one
/// after it; beyond the skew bound it is refused, within it accepted.
#[tokio::test]
async fn a_checkpoint_far_ahead_of_the_joiners_clock_is_refused() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let p = pair().await;
    let far = reply(&p, now + MAX_CLOCK_AHEAD_SECS + 120, false).await;
    assert!(check_it(&p, &far)
        .await
        .unwrap_err()
        .contains("ahead of this daemon's clock"));
    let near = reply(&p, now + 60, false).await;
    assert!(check_it(&p, &near).await.is_ok());
}
