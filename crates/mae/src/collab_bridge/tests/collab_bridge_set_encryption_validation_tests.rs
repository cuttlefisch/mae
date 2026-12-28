//! #340 regression coverage: `kb-set-encryption`'s local validation failures (invalid
//! mode, not-owner, wrong governance, collection-decode failure, self-wrap failure, no
//! signing identity) used to be `warn!`-log-only — no status message, no notification,
//! no MCP-visible error. A demo of "let's turn on E2E" that silently no-ops looked
//! like nothing happened. Reuses the real-connection harness from
//! `collab_bridge_write_failure_tests.rs` (`spawn_fake_daemon`/`connect_client`/
//! `owned_e2e_collection_state`) since, like that file's bugs, these checks live
//! inline in `run_collab_task`'s match arms with no extractable pure-function seam.

use super::collab_bridge_write_failure_tests::{
    connect_client, owned_e2e_collection_state, recv_until, spawn_capturing_daemon,
    spawn_fake_daemon,
};
use super::*;
use mae_mcp::identity::Identity;
use std::time::Duration;

#[tokio::test]
async fn invalid_encryption_mode_reports_a_visible_error() {
    let client_id = Identity::from_seed(&[91u8; 32], "client");
    let server_id = Identity::from_seed(&[92u8; 32], "daemon");
    let client_pub = client_id.public();
    let server_pub = server_id.public();

    let (addr, _hangup_tx, _daemon_handle) = spawn_fake_daemon(server_id, client_pub).await;
    let (cmd_tx, mut evt_rx) = connect_client(addr, client_id, server_pub).await;

    cmd_tx
        .send(CollabCommand::KbSetEncryption {
            kb_id: "kb-mode-test".to_string(),
            mode: "plaintext-ish-typo".to_string(),
            collection_state: Vec::new(),
            node_states: Vec::new(),
        })
        .await
        .unwrap();

    let ev = tokio::time::timeout(
        Duration::from_secs(2),
        recv_until(&mut evt_rx, |e| matches!(e, CollabEvent::Error { .. })),
    )
    .await
    .expect("an invalid mode must produce a visible CollabEvent::Error, not silence");
    match ev {
        CollabEvent::Error { message } => {
            assert!(message.contains("kb-mode-test"));
            assert!(message.contains("plaintext-ish-typo"));
        }
        other => panic!("expected CollabEvent::Error, got {other:?}"),
    }
}

#[tokio::test]
async fn non_owner_set_encryption_reports_a_visible_error() {
    let client_id = Identity::from_seed(&[93u8; 32], "client");
    let true_owner = Identity::from_seed(&[94u8; 32], "someone-else");
    let server_id = Identity::from_seed(&[95u8; 32], "daemon");
    let client_pub = client_id.public();
    let server_pub = server_id.public();

    let (addr, _hangup_tx, _daemon_handle) = spawn_fake_daemon(server_id, client_pub).await;
    let (cmd_tx, mut evt_rx) = connect_client(addr, client_id, server_pub).await;

    // Collection genesis-owned by a DIFFERENT identity than the connecting client —
    // the client attempting kb-set-encryption is not the owner.
    let collection_state = owned_e2e_collection_state("kb-not-mine", &true_owner);
    cmd_tx
        .send(CollabCommand::KbSetEncryption {
            kb_id: "kb-not-mine".to_string(),
            mode: "e2e".to_string(),
            collection_state,
            node_states: Vec::new(),
        })
        .await
        .unwrap();

    let ev = tokio::time::timeout(
        Duration::from_secs(2),
        recv_until(&mut evt_rx, |e| matches!(e, CollabEvent::Error { .. })),
    )
    .await
    .expect("a non-owner set-encryption attempt must produce a visible error, not silence");
    match ev {
        CollabEvent::Error { message } => {
            assert!(message.contains("kb-not-mine"));
            assert!(message.to_lowercase().contains("owner"));
        }
        other => panic!("expected CollabEvent::Error, got {other:?}"),
    }
}

/// Re-running the switch on a KB whose flag is already set but whose log holds
/// no owner-signed switch is allowed, and ships the genesis and the switch: the
/// repair for such a KB.
#[tokio::test]
async fn rerunning_the_switch_on_a_flagged_kb_ships_the_genesis_and_the_switch() {
    use mae_sync::kb::{Encryption, KbCollectionDoc};
    use mae_sync::membership::{derive_encryption, has_anchored_genesis};

    let client_id = Identity::generate("client");
    let server_id = Identity::generate("daemon");
    let (client_pub, server_pub) = (client_id.public(), server_id.public());
    let owner_pubkey = client_pub.to_bytes();

    let mut flagged = KbCollectionDoc::new_owned("kb-flagged", &client_id.fingerprint(), "owner");
    flagged.set_encryption(Encryption::E2e);
    let base = flagged.encode_state();

    let (seen_tx, mut seen_rx) = tokio::sync::mpsc::unbounded_channel();
    let (addr, _hangup_tx, _daemon_handle) =
        spawn_capturing_daemon(server_id, client_pub, Some(seen_tx)).await;
    let (cmd_tx, _evt_rx) = connect_client(addr, client_id, server_pub).await;
    cmd_tx
        .send(CollabCommand::KbSetEncryption {
            kb_id: "kb-flagged".to_string(),
            mode: "e2e".to_string(),
            collection_state: base.clone(),
            node_states: Vec::new(),
        })
        .await
        .unwrap();

    let update = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let text = seen_rx.recv().await.expect("daemon closed early");
            let msg: serde_json::Value = serde_json::from_str(&text).unwrap();
            if msg["method"] == "kb/collection_op" {
                return msg["params"]["update"].as_str().unwrap().to_string();
            }
        }
    })
    .await
    .expect("the switch must be shipped as a collection op");

    let mut replica = KbCollectionDoc::from_bytes(&base).unwrap();
    replica
        .apply_update(&mae_sync::encoding::base64_to_update(&update).unwrap())
        .unwrap();
    let ops = replica.oplog_ops("kb-flagged");
    assert!(has_anchored_genesis(&ops, &owner_pubkey), "the genesis");
    assert_eq!(
        derive_encryption(&ops, &owner_pubkey),
        Encryption::E2e,
        "the owner's signed switch"
    );
}
