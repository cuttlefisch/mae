//! A KB's incarnation through real traffic: members edit a node over
//! `kb/node_update`, a checkpoint of the KB is restored, and every member's
//! next write is decided by the fence against the client id derived with the
//! incarnation the restore gave the KB (`derive_kb_client_id_at`).
//!
//! The guarantee: after a restore, no write continuing a lineage from before
//! it is accepted, a member that joins again and authors under the new client
//! id is, and no `(client id, clock)` pair names two different operations
//! across the restore.

use std::collections::BTreeSet;

use super::collab_handler_history_tests::error_kind;
use super::*;
use mae_sync::kb::{derive_kb_client_id_at, update_op_ids, KbNodeDoc};

const KB: &str = "kb-restore";
const NODE: &str = "n";
const MEMBERS: [&str; 3] = ["alice", "bob", "carol"];

struct Env {
    store: Arc<DocStore>,
    bc: SharedBroadcaster,
    docs: HashSet<String>,
}

async fn as_(env: &mut Env, who: &str, msg: serde_json::Value) -> JsonRpcResponse {
    let p = fp(who);
    dispatch_as(&env.store, &env.bc, Some(who), Some(&p), msg, &mut env.docs).await
}

fn ok(r: &JsonRpcResponse) -> &serde_json::Value {
    r.result.as_ref().unwrap_or_else(|| panic!("{:?}", r.error))
}

async fn list(env: &mut Env, who: &str, method: &str, node: &str) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,
        "params":{"kb_id":KB,"node_id":node,"title":format!("T-{node}")}});
    as_(env, who, msg).await
}

async fn node_update(env: &mut Env, who: &str, node: &str, update: &[u8]) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/node_update",
        "params":{"kb_id":KB,"node_id":node,"update":update_to_base64(update)}});
    as_(env, who, msg).await
}

/// A KB owned by alice, bob and carol editors, with node `n` listed and
/// created by alice under the client id her join reported.
async fn kb_of_three() -> Env {
    kb_of_three_in(test_doc_store()).await
}

async fn kb_of_three_in(store: Arc<DocStore>) -> Env {
    let mut env = Env {
        store,
        bc: test_broadcaster(),
        docs: HashSet::new(),
    };
    let alice = fp("alice");
    kb_share_as(
        &env.store,
        &env.bc,
        Some("alice"),
        Some(&alice),
        KB,
        "alice",
        &mut env.docs,
    )
    .await;
    for m in ["bob", "carol"] {
        let r = as_(
            &mut env,
            "alice",
            kb_member_msg("kb/add_member", KB, &fp(m), Some("editor")),
        )
        .await;
        ok(&r);
    }
    ok(&list(&mut env, "alice", "kb/collection_node_add", NODE).await);
    let (epoch, inc) = join(&mut env, "alice").await.1;
    let cid = derive_kb_client_id_at(&alice, epoch, inc);
    let node = KbNodeDoc::new_with_client_id(NODE, "N", "seed", &[], cid);
    ok(&node_update(&mut env, "alice", NODE, &node.encode()).await);
    env
}

/// The incarnation a join reported, read leniently: absent reads as 0, so a
/// daemon that does not report one still exercises the fence below.
fn join_incarnation(v: &serde_json::Value) -> u64 {
    v["incarnation"]
        .as_str()
        .map(|s| s.parse().expect("a decimal u64"))
        .unwrap_or(0)
}

/// `who` joins: the reply, and `(epoch, incarnation)` it reports.
async fn join(env: &mut Env, who: &str) -> (serde_json::Value, (u64, u64)) {
    let r = as_(env, who, kb_join_msg(KB)).await;
    let v = ok(&r).clone();
    let epoch = v["epoch"].as_u64().expect("an epoch");
    let inc = join_incarnation(&v);
    (v, (epoch, inc))
}

/// A member's client: its own copy of the node, under its own client id.
struct Member {
    who: &'static str,
    doc: KbNodeDoc,
}

impl Member {
    /// Built from the node state `join` sent, under the id it reported.
    async fn joined(env: &mut Env, who: &'static str) -> Member {
        let (v, (epoch, inc)) = join(env, who).await;
        let entry = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == NODE)
            .expect("the node is served")
            .clone();
        let state = base64_to_update(entry["state"].as_str().unwrap()).unwrap();
        let cid = derive_kb_client_id_at(&fp(who), epoch, inc);
        let doc = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
        Member { who, doc }
    }

    /// Append a line to the body: the update this client would send.
    fn append(&mut self, line: &str) -> Vec<u8> {
        let body = format!("{}\n{line}", self.doc.body());
        self.doc.set_body(&body)
    }
}

/// Each member in turn appends a line tagged `round`, and every accepted
/// update reaches the other two (as the broadcast would). Each update's op
/// ids go into `ids`.
async fn round(env: &mut Env, members: &mut [Member], round: &str, ids: &mut BTreeSet<(u64, u32)>) {
    for i in 0..members.len() {
        let who = members[i].who;
        let update = members[i].append(&format!("{who} {round}"));
        let r = node_update(env, who, NODE, &update).await;
        assert!(r.error.is_none(), "{who} {round}: {:?}", r.error);
        ids.extend(update_op_ids(&update).unwrap());
        for (j, other) in members.iter_mut().enumerate() {
            if j != i {
                other.doc.apply_update(&update).unwrap();
            }
        }
    }
}

async fn daemon_node(env: &Env) -> KbNodeDoc {
    let state = env
        .store
        .encode_state(&mae_sync::kb_node_doc_name(KB, NODE))
        .await
        .unwrap();
    KbNodeDoc::from_bytes(&state).unwrap()
}

/// Three members edit, a checkpoint is taken, all three edit again, and the
/// checkpoint is restored. Each member's next write continuing its own
/// lineage is refused as a restore (and changes nothing); after each joins
/// again and authors under the id derived with the reported incarnation, its
/// writes are accepted and all three converge on the restored content plus
/// the new edits. No op after the rejoin shares a `(client id, clock)` with
/// any op from before the restore, the lost ones included.
///
/// Kills: a restore that keeps the incarnation, a fence that derives without
/// it, a derivation that ignores it, and a join that does not report it.
#[tokio::test]
async fn a_restore_fences_every_earlier_lineage_and_members_that_join_again_converge() {
    let mut env = kb_of_three().await;
    let mut members = Vec::new();
    for who in MEMBERS {
        members.push(Member::joined(&mut env, who).await);
    }
    let old_ids: Vec<u64> = members.iter().map(|m| m.doc.client_id()).collect();
    let mut before = BTreeSet::new();
    round(&mut env, &mut members, "1", &mut before).await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    let restored_body = daemon_node(&env).await.body();
    round(&mut env, &mut members, "2", &mut before).await;
    assert_eq!(env.store.kb_incarnation(KB).await.unwrap(), 0);

    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    let inc = env.store.kb_incarnation(KB).await.unwrap();
    assert_ne!(inc, 0, "a restore gives the KB a new incarnation");
    assert_eq!(daemon_node(&env).await.body(), restored_body);

    for m in members.iter_mut() {
        let update = m.append(&format!("{} after", m.who));
        before.extend(update_op_ids(&update).unwrap());
        let r = node_update(&mut env, m.who, NODE, &update).await;
        assert!(
            r.error.is_some(),
            "{}: a pre-restore lineage is refused",
            m.who
        );
        assert_eq!(error_kind(&r), "epoch_fenced", "{}", m.who);
        let msg = &r.error.as_ref().unwrap().message;
        assert!(
            msg.contains("restored") && msg.contains("join"),
            "{}: {msg}",
            m.who
        );
        assert_eq!(daemon_node(&env).await.body(), restored_body, "unchanged");
    }

    let mut members2 = Vec::new();
    for who in MEMBERS {
        members2.push(Member::joined(&mut env, who).await);
    }
    for (m, old) in members2.iter().zip(&old_ids) {
        assert_ne!(m.doc.client_id(), *old, "{}: a new client id", m.who);
    }
    let mut after = BTreeSet::new();
    round(&mut env, &mut members2, "3", &mut after).await;

    let daemon = daemon_node(&env).await;
    let body = daemon.body();
    for who in MEMBERS {
        assert!(body.contains(&format!("{who} 1")), "{body}");
        assert!(body.contains(&format!("{who} 3")), "{body}");
        assert!(
            !body.contains(&format!("{who} 2")),
            "lost by the restore: {body}"
        );
        assert!(!body.contains(&format!("{who} after")), "refused: {body}");
    }
    for m in &members2 {
        assert_eq!(m.doc.body(), body, "{} converges", m.who);
        assert_eq!(m.doc.state_vector(), daemon.state_vector(), "{}", m.who);
    }
    let reused: Vec<_> = before.intersection(&after).collect();
    assert!(reused.is_empty(), "(client, clock) used twice: {reused:?}");
}

/// A KB never restored is at incarnation 0: its join says "0", its members'
/// client ids are the ones derived before incarnations existed, a write
/// under one is accepted, and a write under a stale epoch's id is refused
/// with the stale-epoch message, not the restore one.
#[tokio::test]
async fn a_kb_never_restored_keeps_its_client_ids_and_its_fence() {
    let mut env = kb_of_three().await;
    assert_eq!(env.store.kb_incarnation(KB).await.unwrap(), 0);
    for who in MEMBERS {
        let (v, (epoch, _)) = join(&mut env, who).await;
        assert_eq!(v["incarnation"], "0", "{who}");
        let fpw = fp(who);
        assert_eq!(
            derive_kb_client_id_at(&fpw, epoch, 0),
            derive_kb_client_id(&fpw, epoch)
        );
        let mut m = Member::joined(&mut env, who).await;
        assert_eq!(m.doc.client_id(), derive_kb_client_id(&fpw, epoch));
        let u = m.append(who);
        ok(&node_update(&mut env, who, NODE, &u).await);

        let state = env
            .store
            .encode_state(&mae_sync::kb_node_doc_name(KB, NODE))
            .await
            .unwrap();
        let stale_id = derive_kb_client_id(&fpw, epoch.wrapping_add(7));
        let mut stale = KbNodeDoc::from_bytes_with_client_id(&state, stale_id).unwrap();
        let r = node_update(&mut env, who, NODE, &stale.set_title("stale")).await;
        assert_eq!(error_kind(&r), "epoch_fenced", "{who}");
        let msg = &r.error.as_ref().unwrap().message;
        assert!(msg.contains("rebase required"), "{msg}");
        assert!(!msg.contains("restored"), "{msg}");
    }
}

/// A node listed after the checkpoint is not in the artefact: the import
/// takes it off the list into the bin, keeps its document, and the owner
/// restores it through the bin's own path. A node in the artefact is listed.
#[tokio::test]
async fn a_node_added_after_the_checkpoint_goes_to_the_bin_on_import() {
    let mut env = kb_of_three().await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    ok(&list(&mut env, "bob", "kb/collection_node_add", "late").await);
    let (_, (epoch, inc)) = join(&mut env, "bob").await;
    let cid = derive_kb_client_id_at(&fp("bob"), epoch, inc);
    let late = KbNodeDoc::new_with_client_id("late", "Late", "late body", &[], cid);
    ok(&node_update(&mut env, "bob", "late", &late.encode()).await);

    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();

    let listed = |coll: &KbCollectionDoc| -> Vec<String> {
        coll.list_nodes().into_iter().map(|(id, _)| id).collect()
    };
    let coll = load_coll(&env.store, KB).await;
    assert_eq!(listed(&coll), vec![NODE.to_string()]);
    let rows = env.store.bin_rows(KB, &["late".to_string()]).await.unwrap();
    assert_eq!(rows.len(), 1, "the late node is in the bin");
    assert_eq!(rows[0].title, "Late");
    let doc = mae_sync::kb_node_doc_name(KB, "late");
    assert!(env.store.has_durable_doc(&doc).await, "nothing deleted");

    let r = list(&mut env, "alice", "kb/collection_node_add", "late").await;
    assert_eq!(ok(&r)["restored"], true);
    assert!(listed(&load_coll(&env.store, KB).await).contains(&"late".to_string()));
    let state = env.store.encode_state(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "late body");
}

/// `kb/join` reports the incarnation as a decimal string (a u64 does not fit
/// a JSON number safely): "0" before any restore, the stored value after.
#[tokio::test]
async fn kb_join_reports_the_incarnation_as_a_decimal_string() {
    let mut env = kb_of_three().await;
    let (v, _) = join(&mut env, "bob").await;
    assert_eq!(v["incarnation"], serde_json::json!("0"));
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    let inc = env.store.kb_incarnation(KB).await.unwrap();
    for who in MEMBERS {
        let (v, _) = join(&mut env, who).await;
        assert_eq!(
            v["incarnation"],
            serde_json::json!(inc.to_string()),
            "{who}"
        );
    }
}

/// An incarnation the store cannot read refuses every write the fence
/// checks and every join, never reading as 0: the fence accepts only the
/// client id it derives from the current incarnation. Nothing is written.
#[tokio::test]
async fn an_unreadable_incarnation_refuses_writes_and_joins() {
    let dir = tempfile::TempDir::new().unwrap();
    let db = dir.path().join("state.db");
    let open = || {
        Arc::new(DocStore::new(
            Arc::new(SqliteBackend::open(&db).unwrap()),
            500,
        ))
    };
    let mut env = kb_of_three_in(open()).await;
    let mut bob = Member::joined(&mut env, "bob").await;
    let body = daemon_node(&env).await.body();
    drop(env);
    let conn = sqlite::open(&db).unwrap();
    conn.execute(format!(
        "INSERT INTO kb_incarnation (kb_id, incarnation, set_by, reason)
         VALUES ('{KB}', 'not-a-number', 't', 't')"
    ))
    .unwrap();
    drop(conn);
    let mut env = Env {
        store: open(),
        bc: test_broadcaster(),
        docs: HashSet::new(),
    };
    let r = node_update(&mut env, "bob", NODE, &bob.append("bob")).await;
    let msg = &r.error.as_ref().expect("refused").message;
    assert!(msg.contains("incarnation"), "{msg}");
    assert_eq!(daemon_node(&env).await.body(), body, "nothing written");
    let r = as_(&mut env, "carol", kb_join_msg(KB)).await;
    let msg = &r.error.as_ref().expect("refused").message;
    assert!(msg.contains("incarnation"), "{msg}");
}

/// After a restore, the first write to a node the daemon holds no document
/// for is accepted only when every op in it is the caller's current client
/// id's. The checkpoint is restored into a store that never held the node
/// (as a backup install's store may not): the member's copy from before,
/// whole or incremental, is refused and creates nothing, and the same member,
/// joined again, creates the node under its new id.
#[tokio::test]
async fn after_a_restore_a_first_write_to_a_node_without_a_document_needs_the_current_client_id() {
    let mut env = kb_of_three().await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    ok(&list(&mut env, "bob", "kb/collection_node_add", "late").await);
    let (_, (epoch, inc)) = join(&mut env, "bob").await;
    let old = derive_kb_client_id_at(&fp("bob"), epoch, inc);
    let mut late = KbNodeDoc::new_with_client_id("late", "Late", "late body", &[], old);
    ok(&node_update(&mut env, "bob", "late", &late.encode()).await);

    env.store = test_doc_store();
    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    assert_ne!(env.store.kb_incarnation(KB).await.unwrap(), 0);
    ok(&list(&mut env, "bob", "kb/collection_node_add", "late").await);
    let doc = mae_sync::kb_node_doc_name(KB, "late");
    assert!(!env.store.has_durable_doc(&doc).await, "precondition");
    let whole = late.encode();
    let incremental = late.set_body("late body, more");
    for (what, update) in [("whole", whole), ("incremental", incremental)] {
        let r = node_update(&mut env, "bob", "late", &update).await;
        assert_eq!(error_kind(&r), "epoch_fenced", "{what}: {:?}", r.error);
        let msg = &r.error.as_ref().unwrap().message;
        assert!(msg.contains("restored"), "{what}: {msg}");
        assert!(
            !env.store.has_durable_doc(&doc).await,
            "{what}: nothing created"
        );
    }

    let (_, (epoch, inc)) = join(&mut env, "bob").await;
    let now = derive_kb_client_id_at(&fp("bob"), epoch, inc);
    assert_ne!(now, old);
    let fresh = KbNodeDoc::new_with_client_id("late", "Late", "late again", &[], now);
    ok(&node_update(&mut env, "bob", "late", &fresh.encode()).await);
    let state = env.store.encode_state(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "late again");
}

/// A KB never restored keeps its first-write rule: the daemon holds no
/// document for the node, so the write that creates it is accepted whatever
/// client id authored it, a stale epoch's included.
#[tokio::test]
async fn a_kb_never_restored_accepts_a_first_write_to_a_node_without_a_document_as_before() {
    let mut env = kb_of_three().await;
    assert_eq!(env.store.kb_incarnation(KB).await.unwrap(), 0);
    ok(&list(&mut env, "bob", "kb/collection_node_add", "fresh").await);
    let (_, (epoch, _)) = join(&mut env, "bob").await;
    let other = derive_kb_client_id(&fp("bob"), epoch.wrapping_add(7));
    let node = KbNodeDoc::new_with_client_id("fresh", "Fresh", "first", &[], other);
    ok(&node_update(&mut env, "bob", "fresh", &node.encode()).await);
    let state = env
        .store
        .encode_state(&mae_sync::kb_node_doc_name(KB, "fresh"))
        .await
        .unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "first");
}

/// A member's own updates out of order on a restored KB: the second, which
/// depends on the first, reaches the daemon first and cannot integrate yet.
/// Every op in both is the member's current client id's, so the fence
/// accepts each, and once both are in the daemon holds exactly the member's
/// state.
#[tokio::test]
async fn a_members_own_updates_out_of_order_pass_the_fence_on_a_restored_kb() {
    let mut env = kb_of_three().await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    assert_ne!(env.store.kb_incarnation(KB).await.unwrap(), 0);
    let mut bob = Member::joined(&mut env, "bob").await;
    let first = bob.append("bob one");
    let second = bob.append("bob two");
    ok(&node_update(&mut env, "bob", NODE, &second).await);
    ok(&node_update(&mut env, "bob", NODE, &first).await);
    let daemon = daemon_node(&env).await;
    assert!(daemon.body().contains("bob one") && daemon.body().contains("bob two"));
    assert_eq!(daemon.body(), bob.doc.body());
    assert_eq!(daemon.state_vector(), bob.doc.state_vector());
}

/// On a restored KB, content by more than one author reaches a node without
/// a document only after the document exists. Alice, joined again, creates
/// a new node under her current id; Bob, joined again, takes her state as
/// the broadcast delivers it and edits it. His edit is accepted, and so is
/// his whole state sent again, Alice's ops included: once the daemon holds
/// the document, the fence looks only at ops it does not have yet.
#[tokio::test]
async fn on_a_restored_kb_a_new_node_takes_a_second_authors_edits_once_it_exists() {
    let mut env = kb_of_three().await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    assert_ne!(env.store.kb_incarnation(KB).await.unwrap(), 0);
    ok(&list(&mut env, "alice", "kb/collection_node_add", "new").await);
    let doc = mae_sync::kb_node_doc_name(KB, "new");
    assert!(!env.store.has_durable_doc(&doc).await, "precondition");

    let (_, (epoch, inc)) = join(&mut env, "alice").await;
    let alice = derive_kb_client_id_at(&fp("alice"), epoch, inc);
    let created = KbNodeDoc::new_with_client_id("new", "New", "by alice", &[], alice);
    ok(&node_update(&mut env, "alice", "new", &created.encode()).await);

    let (_, (epoch, inc)) = join(&mut env, "bob").await;
    let bob_id = derive_kb_client_id_at(&fp("bob"), epoch, inc);
    let mut bob = KbNodeDoc::from_bytes_with_client_id(&created.encode(), bob_id).unwrap();
    let edit = bob.set_body("by alice\nand bob");
    ok(&node_update(&mut env, "bob", "new", &edit).await);
    ok(&node_update(&mut env, "bob", "new", &bob.encode()).await);

    let state = env.store.encode_state(&doc).await.unwrap();
    let daemon = KbNodeDoc::from_bytes(&state).unwrap();
    assert_eq!(daemon.body(), "by alice\nand bob");
    assert_eq!(daemon.state_vector(), bob.state_vector());
}

/// After a restore, a member whose whole-state update carries another
/// member's op from before the restore, and none of its own, is told the KB
/// was restored, naming that op's author.
#[tokio::test]
async fn after_a_restore_another_members_earlier_op_is_reported_as_a_restore() {
    let mut env = kb_of_three().await;
    let artifact = crate::checkpoint::export_kb(&env.store, KB).await.unwrap();
    let mut carol = Member::joined(&mut env, "carol").await;
    let mut bob = Member::joined(&mut env, "bob").await;
    let update = carol.append("carol");
    ok(&node_update(&mut env, "carol", NODE, &update).await);
    bob.doc.apply_update(&update).unwrap();

    crate::checkpoint::import_kb(&env.store, &artifact)
        .await
        .unwrap();
    let body = daemon_node(&env).await.body();

    let r = node_update(&mut env, "bob", NODE, &bob.doc.encode()).await;
    assert_eq!(error_kind(&r), "epoch_fenced");
    let msg = &r.error.as_ref().unwrap().message;
    assert!(msg.contains("restored") && msg.contains("join"), "{msg}");
    let author = format!("from client {},", carol.doc.client_id());
    assert!(msg.contains(&author), "{msg}");
    assert_eq!(daemon_node(&env).await.body(), body, "unchanged");
}
