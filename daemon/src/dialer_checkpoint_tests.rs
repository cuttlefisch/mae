//! ADR-036 Amendment 3 through the dialer's join path: a reply is checked
//! before any of it is merged, a refusal ends the session with nothing
//! applied, a node with unsent changes is asked for again, and a verified
//! join records its replay floor.

use super::*;
use mae_daemon::doc_editors::Attribution;
use mae_daemon::doc_store::DocStore;
use mae_daemon::join_checkpoint::{build, MISSING};
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::json;

const KB: &str = "kbq";
const BY: Attribution<'static> = Attribution::Principal("seed");
const PEER: Attribution<'static> = Attribution::MeshPeer("owner-peer");

fn store() -> Arc<DocStore> {
    let backend = Arc::new(crate::storage::SqliteBackend::open_memory().unwrap());
    Arc::new(DocStore::new(backend, 500))
}

struct Pair {
    owner: Arc<DocStore>,
    joiner: Arc<DocStore>,
    me: String,
}

async fn pair() -> Pair {
    let id = Arc::new(Identity::generate("owner"));
    let owner = store();
    owner.set_signer(Arc::clone(&id));
    let me = Identity::generate("joiner").fingerprint();
    let mut coll = KbCollectionDoc::new_owned(KB, &id.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::P2p);
    coll.upsert_member(&me, "joiner", Role::Editor);
    let _ = coll.add_node("n", "N");
    let node = KbNodeDoc::new_with_client_id_created_at("n", "N", "Body.", &[], 1, 1_700_000_000);
    owner
        .share_doc(
            &mae_sync::kb_node_doc_name(KB, "n"),
            &node.encode_state(),
            BY,
        )
        .await
        .unwrap();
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

/// The owner's reply, framed as the dialer reads it: node `n` whole, or as a
/// diff from the joiner's copy.
async fn reply(p: &Pair, issued_at: u64, diff: bool) -> Value {
    let (coll, _) = p
        .owner
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    let name = mae_sync::kb_node_doc_name(KB, "n");
    let node = if diff {
        let (_, sv) = p.joiner.encode_state_and_sv(&name).await.unwrap();
        let (d, _) = p.owner.encode_diff_and_sv(&name, &sv).await.unwrap();
        json!({"id": "n", "diff": update_to_base64(&d)})
    } else {
        let st = p.owner.encode_state(&name).await.unwrap();
        json!({"id": "n", "state": update_to_base64(&st)})
    };
    let ids = vec!["n".to_string()];
    let cp = build(&p.owner, KB, (&coll, &ids), 0, issued_at)
        .await
        .unwrap();
    json!({"jsonrpc": "2.0", "id": 1, "result": {"kb_id": KB,
        "collection_state": update_to_base64(&coll), "nodes": [node], "epoch": 0,
        "checkpoint": cp}})
}

async fn apply(p: &Pair, r: &Value) -> JoinOutcome {
    apply_join_response(&r.to_string(), KB, &p.joiner, (None, 7), PEER, &p.me)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_verified_join_applies_and_records_its_checkpoint() {
    let p = pair().await;
    let out = apply(&p, &reply(&p, 500, false).await).await;
    assert_eq!(out, JoinOutcome::Pulled { nodes: 1 });
    assert!(p.joiner.has_doc(&mae_sync::kb_node_doc_name(KB, "n")).await);
    assert_eq!(p.joiner.last_join_checkpoint(KB).await.unwrap(), Some(500));
}

#[tokio::test]
async fn a_reply_without_a_checkpoint_ends_the_session_and_applies_nothing() {
    let p = pair().await;
    let mut r = reply(&p, 500, false).await;
    r["result"].as_object_mut().unwrap().remove("checkpoint");
    match apply(&p, &r).await {
        JoinOutcome::Diverged(why) => assert!(why.contains(MISSING), "{why}"),
        other => panic!("expected a terminal refusal, got {other:?}"),
    }
    assert!(
        !p.joiner.has_doc(&format!("kbc:{KB}")).await,
        "no collection"
    );
    assert!(
        !p.joiner.has_doc(&mae_sync::kb_node_doc_name(KB, "n")).await,
        "no node"
    );
    assert_eq!(p.joiner.last_join_checkpoint(KB).await.unwrap(), None);
}

#[tokio::test]
async fn a_reply_with_a_node_the_owner_did_not_sign_applies_nothing() {
    let p = pair().await;
    let mut r = reply(&p, 500, false).await;
    let mut n =
        KbNodeDoc::new_with_client_id_created_at("n", "N", "Tampered.", &[], 1, 1_700_000_000);
    let _ = n.set_title("N");
    r["result"]["nodes"][0] = json!({"id": "n", "state": update_to_base64(&n.encode_state())});
    assert!(matches!(apply(&p, &r).await, JoinOutcome::Diverged(_)));
    assert!(!p.joiner.has_doc(&format!("kbc:{KB}")).await);
    assert!(!p.joiner.has_doc(&mae_sync::kb_node_doc_name(KB, "n")).await);
}

#[tokio::test]
async fn a_replayed_reply_is_refused_after_a_newer_one_verified() {
    let p = pair().await;
    let old = reply(&p, 400, false).await;
    assert_eq!(
        apply(&p, &reply(&p, 500, false).await).await,
        JoinOutcome::Pulled { nodes: 1 }
    );
    assert!(matches!(apply(&p, &old).await, JoinOutcome::Diverged(_)));
}

/// An unsent edit on the joiner: nothing is applied from the diff reply, and
/// the node is named to be asked for whole.
#[tokio::test]
async fn a_reconnect_over_an_unsent_edit_asks_for_the_node_whole() {
    let p = pair().await;
    assert_eq!(
        apply(&p, &reply(&p, 500, false).await).await,
        JoinOutcome::Pulled { nodes: 1 }
    );
    let name = mae_sync::kb_node_doc_name(KB, "n");
    let st = p.joiner.encode_state(&name).await.unwrap();
    let mut mine = KbNodeDoc::from_bytes_with_client_id(&st, 9).unwrap();
    let up = mine.set_title("Unsent");
    p.joiner.apply_update(&name, &up, None, BY).await.unwrap();
    let st = p.owner.encode_state(&name).await.unwrap();
    let mut theirs = KbNodeDoc::from_bytes_with_client_id(&st, 1).unwrap();
    let up = theirs.set_body("The owner's edit.");
    p.owner.apply_update(&name, &up, None, BY).await.unwrap();
    let before = p.joiner.encode_state(&name).await.unwrap();
    let mut want = std::collections::BTreeSet::new();
    want.insert("n".to_string());
    assert_eq!(
        apply(&p, &reply(&p, 600, true).await).await,
        JoinOutcome::Refetch(want)
    );
    assert_eq!(
        p.joiner.encode_state(&name).await.unwrap(),
        before,
        "nothing applied"
    );
    // Asked for whole, it verifies and merges, keeping the joiner's own edit.
    assert_eq!(
        apply(&p, &reply(&p, 600, false).await).await,
        JoinOutcome::Pulled { nodes: 1 }
    );
    let merged = KbNodeDoc::from_bytes(&p.joiner.encode_state(&name).await.unwrap()).unwrap();
    assert_eq!(merged.title(), "Unsent");
    assert_eq!(merged.body(), "The owner's edit.");
}

/// The whole join over a stream: a fake owner answers each `kb/join`, with a
/// diff while the request names the node's state vector and whole once it
/// does not. A joiner holding an unsent edit asks a second time without it,
/// verifies the whole node and merges it.
#[tokio::test]
async fn pull_kb_asks_again_for_a_node_it_cannot_check_and_merges_it_whole() {
    let p = Arc::new(pair().await);
    assert_eq!(
        apply(&p, &reply(&p, 500, false).await).await,
        JoinOutcome::Pulled { nodes: 1 }
    );
    let name = mae_sync::kb_node_doc_name(KB, "n");
    let st = p.joiner.encode_state(&name).await.unwrap();
    let mut mine = KbNodeDoc::from_bytes_with_client_id(&st, 9).unwrap();
    let up = mine.set_title("Unsent");
    p.joiner.apply_update(&name, &up, None, BY).await.unwrap();

    let (joiner_end, owner_end) = tokio::io::duplex(1 << 20);
    let (j_read, mut j_write) = tokio::io::split(joiner_end);
    let (o_read, mut o_write) = tokio::io::split(owner_end);
    let owner = Arc::clone(&p);
    let fake_owner = tokio::spawn(async move {
        let mut o_read = tokio::io::BufReader::new(o_read);
        let mut asked = Vec::new();
        for _ in 0..2 {
            let Ok(Some(req)) = mae_mcp::read_message(&mut o_read).await else {
                break;
            };
            let req: Value = serde_json::from_str(&req).unwrap();
            let names_n = req["params"]["node_svs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == "n");
            asked.push(names_n);
            let r = reply(&owner, 600, names_n).await;
            mae_mcp::write_framed(
                &mut o_write,
                r.to_string().as_bytes(),
                std::time::Duration::from_secs(5),
            )
            .await
            .unwrap();
        }
        asked
    });
    let ticket = JoinTicket::new(
        iroh::EndpointAddr::from_parts(
            iroh::SecretKey::from(Identity::generate("o").secret_bytes()).public(),
            Vec::new(),
        ),
        KB,
    );
    let mut j_read = tokio::io::BufReader::new(j_read);
    let out = pull_kb(
        &mut j_write,
        &mut j_read,
        &p.joiner,
        None,
        (7, &p.me),
        &ticket,
    )
    .await
    .unwrap();
    assert_eq!(out, JoinOutcome::Pulled { nodes: 1 });
    assert_eq!(
        fake_owner.await.unwrap(),
        [true, false],
        "asked again without n's sv"
    );
    let merged = KbNodeDoc::from_bytes(&p.joiner.encode_state(&name).await.unwrap()).unwrap();
    assert_eq!(merged.title(), "Unsent", "the joiner's own edit kept");
}
