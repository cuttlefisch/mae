//! ADR-116 P4 + Amendment 2: `kb/history.rollback`, a restore requested with
//! a member-signed op, on a KB that requires signed content ops. Every
//! refusal writes nothing; the restore goes through the write path, reaches
//! a joined session, and is recorded with its request.

use super::collab_handler_history_tests::error_kind;
use super::collab_handler_hub_verify_tests::{hv, Hv, Key, Keys, KB};
use super::collab_handler_page_lifecycle_tests::{manifest, node_update};
use super::*;
use mae_sync::kb::KbNodeDoc;
use mae_sync::rollback_op::RollbackOp;

pub(super) const PAGE: &str = "8a1d7c2e-3b4f-4a5e-9c6d-0e1f2a3b4c5d";

fn node_doc() -> String {
    mae_sync::kb_node_doc_name(KB, PAGE)
}

/// `who` retitles the page (creating it on the first call), as a signed op.
async fn retitle(h: &mut Hv, who: &Key, epoch: u64, title: &str) {
    let cid = mae_sync::kb::derive_kb_client_id(&who.fp, epoch);
    let update = match h.store.encode_state_and_sv(&node_doc()).await {
        Ok((state, _)) if !state.is_empty() && h.store.has_doc(&node_doc()).await => {
            let mut d = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
            d.set_title(title)
        }
        _ => KbNodeDoc::new_with_client_id(PAGE, title, "", &[], cid).encode_state(),
    };
    let r = h
        .call(who.bearer(), node_update(who, PAGE, epoch, &update))
        .await;
    assert!(
        r.error.is_none(),
        "{} retitles {title:?}: {:?}",
        who.fp,
        r.error
    );
}

async fn title(h: &Hv) -> String {
    let (state, _) = h.store.encode_state_and_sv(&node_doc()).await.unwrap();
    KbNodeDoc::from_bytes(&state).unwrap().title()
}

async fn versions(h: &Hv) -> u64 {
    h.store.history_list(KB, PAGE).await.unwrap().len() as u64
}

/// The page with versions "A" (1), "B" (2) and "C" (3, named, the latest),
/// on a KB that requires signed content ops. Returns bob's and carol's epochs.
pub(super) async fn page() -> (Hv, Keys, u64, u64) {
    let (mut h, k) = hv(true, true, true).await;
    let (be, ce) = (h.epoch(&k.bob).await, h.epoch(&k.carol).await);
    retitle(&mut h, &k.bob, be, "A").await;
    retitle(&mut h, &k.carol, ce, "B").await;
    retitle(&mut h, &k.bob, be, "C").await;
    let named = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/history.checkpoint",
        "params":{"kb_id":KB,"node_id":PAGE,"name":"latest"}});
    let r = h.call(k.bob.bearer(), named).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(versions(&h).await, 3);
    (h, k, be, ce)
}

/// A signed rollback request by `who`, as `sign_rollback_op`'s result is sent.
pub(super) fn request(
    who: &Key,
    epoch: u64,
    seq: u64,
    base_seq: u64,
    issued_at: u64,
) -> serde_json::Value {
    let op = RollbackOp {
        kb_id: KB.into(),
        node_id: PAGE.into(),
        seq,
        base_seq,
        author: who.fp.clone(),
        epoch,
        issued_at,
    };
    serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/history.rollback","params":{
        "kb_id": KB, "node_id": PAGE, "seq": seq, "base_seq": base_seq,
        "author": op.author, "author_pubkey": update_to_base64(&who.pk),
        "epoch": epoch.to_string(), "issued_at": issued_at,
        "sig": update_to_base64(&op.sign(&who.id.secret_bytes())),
    }})
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A new member `name` at `role`, and its epoch.
async fn member(h: &mut Hv, k: &Keys, name: &str, role: &str) -> (Key, u64) {
    let who = super::collab_handler_hub_verify_tests::key(name);
    let add = kb_member_msg("kb/add_member", KB, &who.fp, Some(role));
    assert!(h.call(k.owner.bearer(), add).await.error.is_none());
    let epoch = h.epoch(&who).await;
    (who, epoch)
}

/// Every refusal names its reason and writes nothing: neither a version nor
/// a change to the page.
#[tokio::test]
async fn each_refused_restore_writes_nothing() {
    let (mut h, k, be, ce) = page().await;
    let t = now();
    let mut unsigned = request(&k.bob, be, 1, 3, t);
    unsigned["params"].as_object_mut().unwrap().remove("sig");
    let mut forged = request(&k.bob, be, 1, 3, t);
    forged["params"]["seq"] = serde_json::json!(2);
    let stranger = super::collab_handler_hub_verify_tests::key("mallory");
    let ((vic, ve), (rex, re)) = (
        member(&mut h, &k, "vic", "viewer").await,
        member(&mut h, &k, "rex", "editor").await,
    );
    let rm = kb_member_msg("kb/remove_member", KB, &rex.fp, None);
    assert!(h.call(k.owner.bearer(), rm).await.error.is_none());
    let cases: Vec<(&str, Session<'_>, serde_json::Value, &str)> = vec![
        ("unsigned", k.bob.bearer(), unsigned, "signature_required"),
        (
            "a field changed after signing",
            k.bob.bearer(),
            forged,
            "signature_invalid",
        ),
        (
            "signed by carol, sent by bob",
            k.bob.bearer(),
            request(&k.carol, ce, 1, 3, t),
            "not_author",
        ),
        (
            "a non-member",
            stranger.bearer(),
            request(&stranger, 0, 1, 3, t),
            "not_member",
        ),
        (
            "a removed editor",
            rex.bearer(),
            request(&rex, re, 1, 3, t),
            "not_member",
        ),
        (
            "a viewer",
            vic.bearer(),
            request(&vic, ve, 1, 3, t),
            "role_forbidden",
        ),
        (
            "a stale epoch",
            k.bob.bearer(),
            request(&k.bob, be + 1, 1, 3, t),
            "epoch_fenced",
        ),
        (
            "issued 10 minutes ago",
            k.bob.bearer(),
            request(&k.bob, be, 1, 3, t - 600),
            "invalid_transition",
        ),
        (
            "issued 10 minutes ahead",
            k.bob.bearer(),
            request(&k.bob, be, 1, 3, t + 600),
            "invalid_transition",
        ),
        (
            "from a version behind the latest",
            k.bob.bearer(),
            request(&k.bob, be, 1, 2, t),
            "stale_version",
        ),
    ];
    for (name, session, msg, want) in cases {
        let r = h.call(session, msg).await;
        assert!(r.error.is_some(), "{name} was applied: {:?}", r.result);
        assert_eq!(error_kind(&r), want, "{name}: {:?}", r.error);
    }
    assert_eq!(versions(&h).await, 3, "no version was cut");
    assert_eq!(title(&h).await, "C", "the page is untouched");
}

/// A restore lands through the write path: the page reads as the version,
/// a joined session receives it, the rollback version carries the verified
/// request, and the chain verifies. Replaying the same request is refused.
#[tokio::test]
async fn a_signed_restore_is_applied_broadcast_and_recorded() {
    let (mut h, k, be, _) = page().await;
    let mut rx = register_session(&h.bc, 901);
    {
        let mut b = h.bc.lock().unwrap();
        b.add_event_sub(901, "sync_update");
        b.subscribe_doc(901, &node_doc());
    }
    let msg = request(&k.bob, be, 1, 3, now());
    let r = h.call(k.bob.bearer(), msg.clone()).await;
    let v = r.result.clone().unwrap_or_else(|| panic!("{:?}", r.error));
    assert_eq!(v["kind"], "rollback");
    assert_eq!(v["restored_from"], 1);
    assert_eq!(v["requested_by"], k.bob.fp);
    assert_eq!(v["request_verified"], true);
    assert_eq!(
        v["seq"], 4,
        "the latest was named, so no pre-cut was needed"
    );
    assert_eq!(
        v["editors"],
        serde_json::json!([{"kind": "internal", "principal": "history-rollback"}]),
        "the daemon applied the content; the request says who asked"
    );
    assert_eq!(title(&h).await, "A");
    let mut got = false;
    while let Ok(ev) = rx.try_recv() {
        got |= matches!(ev, EditorEvent::SyncUpdate { ref buffer_name, .. } if *buffer_name == node_doc());
    }
    assert!(got, "a joined session received the restore");

    let verify = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/history.verify",
        "params":{"kb_id":KB,"node_id":PAGE}});
    let r = h.call(k.bob.bearer(), verify).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let stored = h.store.history_list(KB, PAGE).await.unwrap();
    let last = stored.last().unwrap();
    assert!(last
        .request
        .as_ref()
        .is_some_and(|q| q.verifies() && q.op.author == k.bob.fp));

    let replay = h.call(k.bob.bearer(), msg).await;
    assert_eq!(
        error_kind(&replay),
        "stale_version",
        "a replay names a stale base"
    );
    assert_eq!(versions(&h).await, 4);
}

/// ADR-125 D3: a rollback is written by the daemon but asked for by a
/// member, so a node in the bin is not rolled back and nothing is written;
/// once restored, the same request applies. Kills exempting every daemon
/// writer from the bin's edit refusal.
#[tokio::test]
async fn a_node_in_the_bin_is_not_rolled_back() {
    let (mut h, k, be, _) = page().await;
    for step in [Some("Page"), None] {
        let r = h
            .call(k.bob.bearer(), manifest(&k.bob, PAGE, step, be))
            .await;
        assert!(r.error.is_none(), "{step:?}: {:?}", r.error);
    }
    let r = h
        .call(k.bob.bearer(), request(&k.bob, be, 1, 3, now()))
        .await;
    assert_eq!(error_kind(&r), "in_bin", "{:?}", r.error);
    assert_eq!((title(&h).await, versions(&h).await), ("C".to_string(), 3));

    let undo = manifest(&k.bob, PAGE, Some("Page, back"), be);
    let r = h.call(k.bob.bearer(), undo).await;
    assert!(r.error.is_none(), "bob's undo: {:?}", r.error);
    let r = h
        .call(k.bob.bearer(), request(&k.bob, be, 1, 3, now()))
        .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(title(&h).await, "A");
}

/// A pruned or tampered target is refused; nothing is written. The tamper is
/// the one the chain exists for: version 1's row given version 2's content,
/// which still decodes, so only the chain check can refuse it.
#[tokio::test]
async fn a_pruned_or_tampered_target_is_refused() {
    let (mut h, k, be, _) = page().await;
    let backend = h.backend.clone();
    let set = |sql: &str| {
        backend.execute_for_test(&format!(
            "UPDATE kb_node_history SET {sql} WHERE kb_id = '{KB}' AND node_id = '{PAGE}' AND seq = 1"
        ))
    };
    set(&format!(
        "content = (SELECT content FROM kb_node_history WHERE kb_id = '{KB}' AND node_id = '{PAGE}' AND seq = 2)"
    ));
    let swapped = h.store.history_list(KB, PAGE).await.unwrap();
    assert_eq!(
        swapped[0]
            .node()
            .expect("content")
            .expect("it decodes")
            .title,
        "B",
        "the substituted content reads as a real version"
    );
    let r = h
        .call(k.bob.bearer(), request(&k.bob, be, 1, 3, now()))
        .await;
    assert_eq!(error_kind(&r), "invalid_transition");
    assert_eq!(
        r.error.unwrap().data.unwrap()["reason"],
        "target_unverified"
    );
    set("content = NULL");
    let r = h
        .call(k.bob.bearer(), request(&k.bob, be, 1, 3, now()))
        .await;
    assert_eq!(r.error.unwrap().data.unwrap()["reason"], "target_pruned");
    assert_eq!(versions(&h).await, 3);
    assert_eq!(title(&h).await, "C");
}

/// The rollback method, attacked with a member-signed restore of a private
/// note (the private-note sweep names this test for it). A rollback is a
/// write, so its answer is the write class's: out of scope
/// (`node_not_in_kb`), for a member who is not its latest writer and for its
/// latest writer too, since the daemon applies the restore. That a member can
/// tell this from a node that does not exist is the stated limit for writes.
/// Nothing is written and nothing is relayed. The same request on the page
/// while open applies (the test above).
#[tokio::test]
async fn a_signed_restore_of_a_private_note_is_refused_and_writes_nothing() {
    let (mut h, k, be, ce) = page().await;
    // Bob, its latest writer, marks it private.
    let cid = mae_sync::kb::derive_kb_client_id(&k.bob.fp, be);
    let (state, _) = h.store.encode_state_and_sv(&node_doc()).await.unwrap();
    let mark = KbNodeDoc::from_bytes_with_client_id(&state, cid)
        .unwrap()
        .add_tag("private");
    let r = h
        .call(k.bob.bearer(), node_update(&k.bob, PAGE, be, &mark))
        .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(
        crate::private_view::stored_node_private(&h.store, &node_doc()).await,
        "premise: the page is private"
    );
    let before = (
        h.store.encode_state(&node_doc()).await.unwrap(),
        versions(&h).await,
    );
    let mut rx = register_session(&h.bc, 902);
    h.bc.lock().unwrap().add_event_sub(902, "*");

    for (who, epoch) in [(&k.carol, ce), (&k.bob, be)] {
        let r = h.call(who.bearer(), request(who, epoch, 1, 3, now())).await;
        assert_eq!(
            error_kind(&r),
            "node_not_in_kb",
            "{}: {:?}",
            who.fp,
            r.error
        );
    }
    assert_eq!(
        (
            h.store.encode_state(&node_doc()).await.unwrap(),
            versions(&h).await
        ),
        before,
        "nothing written"
    );
    while let Ok(ev) = rx.try_recv() {
        let ev = serde_json::to_string(&ev).unwrap();
        assert!(!ev.contains(PAGE), "nothing relayed about it: {ev}");
    }
}
