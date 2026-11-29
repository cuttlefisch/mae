//! #727 part 3 (ADR-036 Amendment 2 on the mesh): a collection update the
//! owner pushes live is checked as the hub checks a session's. A change to the
//! node list must arrive with the signed manifest op that made it, and change
//! the list by exactly that op. Anything else ends the session as
//! [`Diverged`]: terminal and logged, never re-pulled (Hayden, 2026-11-29: stop
//! loudly rather than stall). A refused collection update would leave a gap in
//! the owner's clock, so every later collection update would stay pending.
//! Ending the session makes that visible.
//!
//! Driven through `apply_inbound`, the dialer's real per-message path, with
//! freshly generated keys. Each refusal case fails on a dialer that applies a
//! pushed collection unverified. The two "still applies" cases pin that the
//! refusals are selective.

use super::*;
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, Role, TransportPolicy};
use mae_sync::manifest_op::{ManifestAction, ManifestOp};
use serde_json::json;

const KB: &str = "kbm";

struct Joiner {
    store: Arc<DocStore>,
    ticket: JoinTicket,
    owner: Identity,
    editor: Identity,
    viewer: Identity,
}

/// A joiner's replica of KB `KB`: owned by `owner`, `editor` an editor and
/// `viewer` a viewer on its roster, one node `n`. The owner is the peer this
/// session dials.
async fn joiner() -> Joiner {
    let backend = Arc::new(crate::storage::SqliteBackend::open_memory().unwrap());
    let store = Arc::new(DocStore::new(backend, 500));
    let (owner, editor) = (Identity::generate("owner"), Identity::generate("editor"));
    let viewer = Identity::generate("viewer");
    let mut coll = KbCollectionDoc::new_owned(KB, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::P2p);
    coll.upsert_member(&editor.fingerprint(), "editor", Role::Editor);
    coll.upsert_member(&viewer.fingerprint(), "viewer", Role::Viewer);
    let _ = coll.add_node("n", "N");
    let seed = mae_daemon::doc_editors::Attribution::Principal("seed");
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), seed)
        .await
        .unwrap();
    let peer = iroh::SecretKey::from(owner.secret_bytes()).public();
    let ticket = JoinTicket::new(iroh::EndpointAddr::from_parts(peer, Vec::new()), KB);
    Joiner {
        store,
        ticket,
        owner,
        editor,
        viewer,
    }
}

impl Joiner {
    /// The owner's copy of the collection, to author an update against.
    async fn owner_copy(&self) -> KbCollectionDoc {
        let state = self.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
        KbCollectionDoc::from_bytes(&state).unwrap()
    }

    async fn nodes(&self) -> Vec<String> {
        let state = self.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
        let coll = KbCollectionDoc::from_bytes(&state).unwrap();
        let mut ids: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
        ids.sort();
        ids
    }

    fn epoch(&self, coll: &KbCollectionDoc, who: &Identity) -> u64 {
        coll.epoch_of(&who.fingerprint())
    }

    /// The owner pushing `update` to `kbc:KB`, as the live session delivers it.
    async fn push(
        &self,
        update: &[u8],
        header: Option<serde_json::Value>,
    ) -> Result<(), SessionEnd> {
        let mut data = json!({
            "buffer_name": format!("kbc:{KB}"),
            "update_base64": update_to_base64(update),
            "wal_seq": 0,
        });
        if let Some(h) = header {
            data["content_header"] = h;
        }
        let msg = json!({"jsonrpc": "2.0", "method": "notifications/sync_update",
                         "params": {"event": {"type": "sync_update", "data": data}}});
        apply_inbound(&self.store, &bc(), 7, &self.ticket, &msg.to_string()).await
    }
}

/// The session ended for good: refused, never re-pulled.
fn terminal(r: Result<(), SessionEnd>) -> bool {
    matches!(r, Err(SessionEnd::Terminal(_)))
}

fn bc() -> SharedBroadcaster {
    Arc::new(std::sync::Mutex::new(
        mae_mcp::broadcast::EventBroadcaster::new(),
    ))
}

/// A manifest op on `kb` by `author`, at `epoch`.
fn op(kb: &str, author: &Identity, add: bool, node: &str, title: &str, epoch: u64) -> ManifestOp {
    ManifestOp {
        kb_id: kb.to_string(),
        node_id: node.to_string(),
        action: if add {
            ManifestAction::Add
        } else {
            ManifestAction::Remove
        },
        title: if add {
            title.to_string()
        } else {
            String::new()
        },
        author: author.fingerprint(),
        epoch,
        issued_at: 1_700_000_000,
    }
}

/// The header a hub broadcasts with a verified node-list change: the change
/// as signed, and its signature, signed by `signer` (who may not be the
/// op's author, to forge one).
fn header(o: &ManifestOp, signer: &Identity) -> serde_json::Value {
    json!({
        "action": o.action.as_str(), "node_id": o.node_id, "title": o.title,
        "author": o.author, "epoch": o.epoch, "issued_at": o.issued_at,
        "author_pubkey": update_to_base64(&signer.public().to_bytes()),
        "sig": update_to_base64(&o.sign(&signer.secret_bytes())),
    })
}

#[tokio::test]
async fn a_signed_node_add_pushed_live_applies() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let up = c.add_node("m", "M");
    let h = header(&op(KB, &j.editor, true, "m", "M", epoch), &j.editor);
    assert!(j.push(&up, Some(h)).await.is_ok());
    assert_eq!(j.nodes().await, ["m", "n"]);
}

#[tokio::test]
async fn a_signed_node_removal_pushed_live_applies() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let up = c.remove_node("n");
    let h = header(&op(KB, &j.editor, false, "n", "", epoch), &j.editor);
    assert!(j.push(&up, Some(h)).await.is_ok());
    assert!(j.nodes().await.is_empty());
}

/// A collection change that leaves the node list alone (here, the roster)
/// needs no manifest op and applies unsigned, as on the hub: G3 judges the
/// node list only.
#[tokio::test]
async fn a_change_that_leaves_the_node_list_alone_applies_unsigned() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let other = Identity::generate("viewer").fingerprint();
    let up = c.upsert_member(&other, "viewer", Role::Viewer);
    assert!(j.push(&up, None).await.is_ok());
    let state = j.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    let held = KbCollectionDoc::from_bytes(&state).unwrap();
    assert_eq!(held.role_of(&other), Some(Role::Viewer));
}

#[tokio::test]
async fn an_unsigned_node_list_change_ends_the_session() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let up = c.add_node("m", "M");
    assert!(terminal(j.push(&up, None).await), "unsigned add");
    let mut c = j.owner_copy().await;
    let up = c.remove_node("n");
    assert!(terminal(j.push(&up, None).await), "unsigned remove");
    assert_eq!(j.nodes().await, ["n"], "nothing applied");
}

/// Every way a manifest op can fail to vouch for its change ends the session,
/// and none applies: a viewer's valid signature (the role cannot change the
/// list), a null signature, a forged one, an op signed for another KB, a
/// stranger's valid signature, an editor's at a stale epoch, a title other
/// than the one added, and a header missing what was signed.
#[tokio::test]
async fn a_manifest_op_that_does_not_verify_ends_the_session() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let up = c.add_node("m", "M");
    let stranger = Identity::generate("stranger");
    let good = op(KB, &j.editor, true, "m", "M", epoch);
    let mut missing = header(&good, &j.editor);
    missing.as_object_mut().unwrap().remove("action");
    let mut null_sig = header(&good, &j.editor);
    null_sig["sig"] = serde_json::Value::Null;
    let viewer_epoch = j.epoch(&c, &j.viewer);
    let cases = [
        (
            "a viewer",
            header(&op(KB, &j.viewer, true, "m", "M", viewer_epoch), &j.viewer),
        ),
        ("null signature", null_sig),
        ("forged", header(&good, &stranger)),
        (
            "another KB",
            header(&op("other", &j.editor, true, "m", "M", epoch), &j.editor),
        ),
        (
            "non-member",
            header(&op(KB, &stranger, true, "m", "M", 0), &stranger),
        ),
        (
            "stale epoch",
            header(&op(KB, &j.editor, true, "m", "M", epoch + 1), &j.editor),
        ),
        (
            "other title",
            header(&op(KB, &j.editor, true, "m", "Other", epoch), &j.editor),
        ),
        ("malformed", missing),
    ];
    for (what, h) in cases {
        assert!(terminal(j.push(&up, Some(h)).await), "{what}");
        assert_eq!(j.nodes().await, ["n"], "{what}: nothing applied");
    }
}

/// A verified op vouches for its own change only: an update that also adds
/// another node is refused whole.
#[tokio::test]
async fn an_update_that_changes_more_than_its_op_signed_ends_the_session() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let sv = c.state_vector();
    let _ = c.add_node("m", "M");
    let _ = c.add_node("x", "X");
    let up = c.encode_diff(&sv).unwrap();
    let h = header(&op(KB, &j.editor, true, "m", "M", epoch), &j.editor);
    assert!(terminal(j.push(&up, Some(h)).await));
    assert_eq!(j.nodes().await, ["n"]);
}

/// The owner is just a relay here: the owner's own signature on an op that
/// names the editor as author does not verify (the key must be the author's).
#[tokio::test]
async fn the_relay_cannot_sign_for_an_author() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let up = c.add_node("m", "M");
    let h = header(&op(KB, &j.editor, true, "m", "M", epoch), &j.owner);
    assert!(terminal(j.push(&up, Some(h)).await));
    assert_eq!(j.nodes().await, ["n"]);
}

/// An update this replica already holds, delivered again (a push racing the
/// join snapshot), changes nothing and is accepted, even though its op names
/// a title the node no longer has. Ending the session there would stop a
/// healthy mesh for good.
#[tokio::test]
async fn an_update_delivered_twice_is_accepted_the_second_time() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let first = c.add_node("m", "M");
    let h1 = header(&op(KB, &j.editor, true, "m", "M", epoch), &j.editor);
    assert!(j.push(&first, Some(h1.clone())).await.is_ok());
    let retitle = c.add_node("m", "M2");
    let h2 = header(&op(KB, &j.editor, true, "m", "M2", epoch), &j.editor);
    assert!(j.push(&retitle, Some(h2)).await.is_ok());
    assert!(j.push(&first, Some(h1)).await.is_ok(), "redelivered");
    let held = j.owner_copy().await;
    assert_eq!(
        held.list_nodes(),
        [("m".into(), "M2".into()), ("n".into(), "N".into())]
    );
}

/// The owner's switch to E2E blanks every manifest title, unsigned
/// (`blank_node_titles_delta`): accepted once the collection is E2E, and
/// refused (terminally) on a plaintext KB, where it would erase titles.
#[tokio::test]
async fn blanking_titles_is_accepted_only_on_an_e2e_kb() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let blank = c.blank_node_titles_delta();
    assert!(terminal(j.push(&blank, None).await), "plaintext KB");
    assert_eq!(
        j.owner_copy().await.list_nodes(),
        [("n".into(), "N".into())]
    );

    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let e2e = c.set_encryption(mae_sync::kb::Encryption::E2e);
    assert!(j.push(&e2e, None).await.is_ok(), "the switch itself");
    let blank = c.blank_node_titles_delta();
    assert!(j.push(&blank, None).await.is_ok(), "E2E KB");
    assert_eq!(j.owner_copy().await.list_nodes(), [("n".into(), "".into())]);
    // Blanking is all it allows: an unsigned add rides no exemption.
    let add = c.add_node("m", "");
    assert!(terminal(j.push(&add, None).await), "unsigned add on E2E");
    let rm = c.remove_node("n");
    assert!(terminal(j.push(&rm, None).await), "unsigned removal on E2E");
    assert_eq!(j.owner_copy().await.list_nodes(), [("n".into(), "".into())]);
}

/// A replica that cannot read its own collection to check a signed change
/// is not refusing the peer: the session ends transiently, and a reconnect's
/// re-pull fills the gap.
#[tokio::test]
async fn a_replica_that_cannot_read_its_collection_reconnects() {
    let j = joiner().await;
    let mut c = j.owner_copy().await;
    let epoch = j.epoch(&c, &j.editor);
    let up = c.add_node("m", "M");
    let h = header(&op(KB, &j.editor, true, "m", "M", epoch), &j.editor);
    let backend = Arc::new(crate::storage::SqliteBackend::open_memory().unwrap());
    let empty = Joiner {
        store: Arc::new(DocStore::new(backend, 500)),
        ticket: j.ticket.clone(),
        owner: Identity::generate("o"),
        editor: Identity::generate("e"),
        viewer: Identity::generate("v"),
    };
    assert!(matches!(
        empty.push(&up, Some(h)).await,
        Err(SessionEnd::Transient(_))
    ));
}
