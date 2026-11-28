//! ADR-116 D2 through real traffic: members of a shared KB edit one node with
//! `sync/update`, as their clients would, and the daemon cuts a version at
//! each handoff. Each version's editors and WAL range are checked against the
//! editor record, which is written independently of history.

use super::*;
use mae_sync::kb::history::{verify_chain, HistoryEntry, VersionKind};
use mae_sync::kb::KbNodeDoc;

pub(super) const KB: &str = "kbhist";
pub(super) const NODE: &str = "n";

pub(super) struct Env {
    pub(super) store: Arc<DocStore>,
    pub(super) bc: SharedBroadcaster,
    pub(super) docs: HashSet<String>,
    pub(super) backend: Arc<SqliteBackend>,
}

fn node_doc() -> String {
    mae_sync::kb_node_doc_name(KB, NODE)
}

/// A KB owned by alice, with bob and carol as editors (dave is no member).
pub(super) async fn shared_kb() -> Env {
    shared_kb_clocked(None).await
}

/// [`shared_kb`] with the editor-record clock given (versions are dated by
/// it), for output that must not move between runs.
pub(super) async fn shared_kb_clocked(clock: Option<crate::doc_editors::EditClock>) -> Env {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    let store = DocStore::new(backend.clone(), 500);
    let store = match clock {
        Some(c) => store.with_clock(c),
        None => store,
    };
    let mut env = Env {
        store: Arc::new(store),
        bc: test_broadcaster(),
        docs: HashSet::new(),
        backend,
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
    for member in [fp("bob"), fp("carol")] {
        let add = kb_member_msg("kb/add_member", KB, &member, Some("editor"));
        let r = dispatch_as(
            &env.store,
            &env.bc,
            Some("alice"),
            Some(&alice),
            add,
            &mut env.docs,
        )
        .await;
        assert!(r.error.is_none(), "admit: {:?}", r.error);
        let join = dispatch_as(
            &env.store,
            &env.bc,
            None,
            Some(&member),
            kb_join_msg(KB),
            &mut env.docs,
        )
        .await;
        assert!(join.error.is_none(), "join: {:?}", join.error);
    }
    env
}

/// `who` sends one `sync/update` made by `edit` on the node as the daemon holds
/// it (a new node, when it has none), with their own fenced client id.
pub(super) async fn edit(
    env: &mut Env,
    who: &str,
    edit: impl FnOnce(&mut KbNodeDoc) -> Vec<u8>,
) -> JsonRpcResponse {
    let cid = derive_kb_client_id(&fp(who), 0);
    let update = if env.store.has_durable_doc(&node_doc()).await {
        let state = env.store.encode_state(&node_doc()).await.unwrap();
        let mut node = KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap();
        edit(&mut node)
    } else {
        let mut node = KbNodeDoc::new_with_client_id(NODE, "", "", &[], cid);
        let _ = edit(&mut node);
        node.encode()
    };
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"sync/update",
        "params":{"doc":node_doc(),"kb_id":KB,"update":update_to_base64(&update)}});
    dispatch_as(
        &env.store,
        &env.bc,
        None,
        Some(&fp(who)),
        msg,
        &mut env.docs,
    )
    .await
}

/// `who` retitles the node; returns the WAL id the update landed at.
pub(super) async fn retitle(env: &mut Env, who: &str, title: &str) -> u64 {
    let r = edit(env, who, |n| n.set_title(title)).await;
    assert!(r.error.is_none(), "{who} retitles {title:?}: {:?}", r.error);
    env.store.wal_high_water(&node_doc()).await.unwrap()
}

async fn history(env: &Env) -> Vec<HistoryEntry> {
    env.store.history_list(KB, NODE).await.unwrap()
}

fn titles(h: &[HistoryEntry]) -> Vec<String> {
    h.iter().map(|e| e.node().unwrap().unwrap().title).collect()
}

fn editor_sets(h: &[HistoryEntry]) -> Vec<Vec<String>> {
    h.iter()
        .map(|e| e.editors.iter().map(|ed| ed.principal.clone()).collect())
        .collect()
}

/// Alice creates the node; bob, carol and bob again take over. Each handoff
/// cuts the state the previous principal left, attributed to them; bob's
/// second edit in his own session cuts nothing. Kills a cut taken after the
/// update (wrong content), one attributed to the incoming principal, and one
/// cut on every update.
#[tokio::test]
async fn each_handoff_cuts_the_state_the_previous_session_left() {
    let mut env = shared_kb().await;
    let a = retitle(&mut env, "alice", "by alice").await;
    retitle(&mut env, "bob", "bob 1").await;
    let b = retitle(&mut env, "bob", "bob 2").await;
    let c = retitle(&mut env, "carol", "by carol").await;
    retitle(&mut env, "bob", "bob 3").await;
    let h = history(&env).await;
    assert_eq!(titles(&h), ["by alice", "bob 2", "by carol"]);
    assert_eq!(
        editor_sets(&h),
        [vec![fp("alice")], vec![fp("bob")], vec![fp("carol")]]
    );
    let ranges: Vec<(u64, u64)> = h.iter().map(|e| (e.wal_from, e.wal_to)).collect();
    assert_eq!(
        ranges,
        [(0, a), (a, b), (b, c)],
        "each covers its session's updates"
    );
    assert!(h.iter().all(|e| e.kind == VersionKind::Edit));
    let last = h.last().unwrap();
    let key = env
        .store
        .history_key(KB)
        .await
        .unwrap()
        .expect("the KB's history key");
    assert!(verify_chain(KB, NODE, &h, Some((last.seq, last.entry_hash)), Some(&key)).is_ok());
}

/// A long session by one principal cuts no version, however many updates.
#[tokio::test]
async fn a_long_single_principal_session_cuts_nothing() {
    let mut env = shared_kb().await;
    for i in 0..25 {
        retitle(&mut env, "alice", &format!("draft {i}")).await;
    }
    assert!(history(&env).await.is_empty());
    retitle(&mut env, "bob", "bob").await;
    assert_eq!(titles(&history(&env).await), ["draft 24"]);
}

/// A handoff that finds the content unchanged since the last version writes
/// nothing, and still starts a new session, so the handoff after it is cut.
/// Kills a no-op cut that writes, and a session left open after one.
#[tokio::test]
async fn an_unchanged_handoff_writes_nothing_but_starts_a_session() {
    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    retitle(&mut env, "bob", "B").await;
    retitle(&mut env, "bob", "A").await;
    retitle(&mut env, "carol", "C").await;
    assert_eq!(
        titles(&history(&env).await),
        ["A"],
        "bob left it as the last version had it"
    );
    retitle(&mut env, "bob", "D").await;
    let h = history(&env).await;
    assert_eq!(titles(&h), ["A", "C"]);
    assert_eq!(
        editor_sets(&h)[1],
        vec![fp("bob"), fp("carol")],
        "everyone since the last version"
    );
}

/// A refused write cuts nothing: a non-member's, and a member's that would
/// leave a field mistyped. The next accepted write by that member is the
/// handoff.
#[tokio::test]
async fn a_refused_write_cuts_nothing() {
    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    let r = edit(&mut env, "dave", |n| n.set_title("dave")).await;
    assert!(r.error.is_some(), "precondition: dave is refused");
    let r = edit(&mut env, "bob", mistype_title).await;
    assert!(
        r.error.is_some(),
        "precondition: a mistyped field is refused"
    );
    assert!(history(&env).await.is_empty());
    retitle(&mut env, "bob", "B").await;
    assert_eq!(titles(&history(&env).await), ["A"]);
}

/// An update, by `n`'s own client, setting the title to a plain string
/// instead of text.
fn mistype_title(n: &mut KbNodeDoc) -> Vec<u8> {
    use mae_sync::yrs::updates::decoder::Decode;
    use mae_sync::yrs::{Map, ReadTxn, Transact};
    let doc = mae_sync::yrs::Doc::with_client_id(n.client_id());
    let state = n.encode_state();
    doc.transact_mut()
        .apply_update(mae_sync::yrs::Update::decode_v1(&state).unwrap())
        .unwrap();
    let sv = doc.transact().state_vector();
    let root = doc.get_or_insert_map("node");
    root.insert(&mut doc.transact_mut(), "title", "plain");
    let out = doc.transact().encode_state_as_update_v1(&sv);
    out
}

/// A node document that does not read as a node (plain text here; E2E
/// ciphertext likewise) is never versioned, whoever edits it.
#[tokio::test]
async fn a_document_that_is_not_a_readable_node_is_not_versioned() {
    let mut env = shared_kb().await;
    for (who, text) in [("alice", "a"), ("bob", "b"), ("carol", "c")] {
        let msg = kb_node_update_msg_as(KB, &fp(who), 0, text);
        let r = dispatch_as(
            &env.store,
            &env.bc,
            None,
            Some(&fp(who)),
            msg,
            &mut env.docs,
        )
        .await;
        assert!(r.error.is_none(), "{who}: {:?}", r.error);
    }
    let h = env.store.history_list(KB, "concept:n").await.unwrap();
    assert!(h.is_empty(), "{h:?}");
}

pub(super) async fn checkpoint(
    env: &mut Env,
    who: &str,
    node: &str,
    name: &str,
) -> JsonRpcResponse {
    checkpoint_with(env, who, node, name, serde_json::json!({})).await
}

/// [`checkpoint`] with `extra` params (`if_changed`).
pub(super) async fn checkpoint_with(
    env: &mut Env,
    who: &str,
    node: &str,
    name: &str,
    extra: serde_json::Value,
) -> JsonRpcResponse {
    let mut params = serde_json::json!({"kb_id":KB,"node_id":node,"name":name});
    params
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/history.checkpoint",
        "params":params});
    dispatch_as(
        &env.store,
        &env.bc,
        None,
        Some(&fp(who)),
        msg,
        &mut env.docs,
    )
    .await
}

pub(super) fn error_kind(r: &JsonRpcResponse) -> String {
    let e = r.error.as_ref().expect("an error");
    e.data.as_deref().map_or(String::new(), |d| {
        d["kind"].as_str().unwrap_or("").to_string()
    })
}

/// A named version holds the node as it stands, is written even when the
/// content repeats the previous version, records who named it, and starts a
/// new session: the namer's next edit cuts nothing, the next handoff does.
#[tokio::test]
async fn a_named_version_is_cut_on_request_and_starts_a_session() {
    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    retitle(&mut env, "bob", "B").await;
    let r = checkpoint(&mut env, "bob", NODE, "release 1").await;
    let v = r.result.as_ref().unwrap_or_else(|| panic!("{:?}", r.error));
    assert_eq!(
        (v["kind"].as_str(), v["name"].as_str(), v["seq"].as_u64()),
        (Some("named"), Some("release 1"), Some(2))
    );
    let r = checkpoint(&mut env, "bob", NODE, "again").await;
    assert!(
        r.error.is_none(),
        "a second name on the same content is written: {:?}",
        r.error
    );
    retitle(&mut env, "bob", "B2").await;
    retitle(&mut env, "carol", "C").await;
    let h = history(&env).await;
    assert_eq!(titles(&h), ["A", "B", "B", "B2"]);
    assert_eq!(
        h[1].summary.as_deref(),
        Some(format!("named by {}", fp("bob")).as_str())
    );
    assert_eq!(
        editor_sets(&h)[1],
        vec![fp("bob")],
        "naming does not make one an editor"
    );
    assert!(
        editor_sets(&h)[2].is_empty(),
        "no one edited between the two names"
    );
    let last = h.last().unwrap();
    let key = env
        .store
        .history_key(KB)
        .await
        .unwrap()
        .expect("the KB's history key");
    assert!(verify_chain(KB, NODE, &h, Some((last.seq, last.entry_hash)), Some(&key)).is_ok());
}

/// `if_changed: true` names a version only when the content moved since the
/// latest one; otherwise it writes nothing and answers the latest version
/// with `cut: false`. Without it, a name is always written.
#[tokio::test]
async fn if_changed_names_a_version_only_when_the_content_moved() {
    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    retitle(&mut env, "bob", "B").await;
    let on = || serde_json::json!({"if_changed": true});
    let fields = |r: &JsonRpcResponse| {
        let v = r.result.clone().unwrap_or_else(|| panic!("{:?}", r.error));
        (
            v["cut"].as_bool(),
            v["seq"].as_u64(),
            v["name"].as_str().map(str::to_string),
        )
    };
    let r = checkpoint_with(&mut env, "bob", NODE, "r1", on()).await;
    assert_eq!(
        fields(&r),
        (Some(true), Some(2), Some("r1".into())),
        "B is new"
    );
    let r = checkpoint_with(&mut env, "bob", NODE, "r2", on()).await;
    assert_eq!(
        fields(&r),
        (Some(false), Some(2), Some("r1".into())),
        "unchanged: the latest version, as it stands"
    );
    assert_eq!(history(&env).await.len(), 2, "nothing was written");
    let bad = checkpoint_with(
        &mut env,
        "bob",
        NODE,
        "r2",
        serde_json::json!({"if_changed": "yes"}),
    )
    .await;
    assert_eq!(error_kind(&bad), "invalid_params");
    let r = checkpoint_with(
        &mut env,
        "bob",
        NODE,
        "r2",
        serde_json::json!({"if_changed": false}),
    )
    .await;
    assert_eq!(
        fields(&r),
        (Some(true), Some(3), Some("r2".into())),
        "without it, always"
    );
    retitle(&mut env, "bob", "B2").await;
    let r = checkpoint_with(&mut env, "bob", NODE, "r3", on()).await;
    assert_eq!(
        fields(&r),
        (Some(true), Some(4), Some("r3".into())),
        "B2 is new"
    );
    assert_eq!(titles(&history(&env).await), ["A", "B", "B", "B2"]);
}

/// Naming needs `Edit`: a non-member and a viewer are refused and write
/// nothing. A bad name, a missing node and an E2E KB are refused too.
#[tokio::test]
async fn a_named_version_is_refused_where_it_must_be() {
    let mut env = shared_kb().await;
    let (alice, vic) = (fp("alice"), fp("vic"));
    let add = kb_member_msg("kb/add_member", KB, &vic, Some("viewer"));
    let r = dispatch_as(
        &env.store,
        &env.bc,
        Some("alice"),
        Some(&alice),
        add,
        &mut env.docs,
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    retitle(&mut env, "alice", "A").await;
    for who in ["dave", "vic"] {
        assert!(
            checkpoint(&mut env, who, NODE, "n").await.error.is_some(),
            "{who}"
        );
    }
    for bad in ["", "   ", "a\nb", &"x".repeat(201)] {
        assert_eq!(
            error_kind(&checkpoint(&mut env, "alice", NODE, bad).await),
            "invalid_params",
            "{bad:?}"
        );
    }
    assert!(checkpoint(&mut env, "alice", NODE, &"x".repeat(200))
        .await
        .error
        .is_none());
    assert_eq!(
        error_kind(&checkpoint(&mut env, "alice", "missing", "n").await),
        "doc_not_found"
    );
    assert_eq!(
        history(&env).await.len(),
        1,
        "only the one valid name was written"
    );
    // An E2E KB: switched before it held any history, as a switch must be.
    let mut e2e = shared_kb().await;
    retitle(&mut e2e, "alice", "A").await;
    let kbc = format!("kbc:{KB}");
    let state = e2e.store.encode_state(&kbc).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let up = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    let by =
        crate::doc_editors::Attribution::Internal(crate::doc_editors::InternalWriter::Scheduler);
    e2e.store.apply_update(&kbc, &up, None, by).await.unwrap();
    assert_eq!(
        error_kind(&checkpoint(&mut e2e, "alice", NODE, "n").await),
        "e2e_unsupported"
    );
    assert!(history(&e2e).await.is_empty(), "nothing was written");
}

/// The owner's `kb/collection_op` with a collection update made by `edit`.
pub(super) async fn collection_op(
    env: &mut Env,
    edit: impl FnOnce(&mut KbCollectionDoc) -> Vec<u8>,
) -> JsonRpcResponse {
    let state = env.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let up = edit(&mut coll);
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/collection_op",
        "params":{"kb_id":KB,"update":update_to_base64(&up)}});
    let alice = fp("alice");
    dispatch_as(
        &env.store,
        &env.bc,
        Some("alice"),
        Some(&alice),
        msg,
        &mut env.docs,
    )
    .await
}

async fn is_e2e(env: &Env) -> bool {
    let state = env.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    matches!(
        KbCollectionDoc::from_bytes(&state).unwrap().encryption(),
        mae_sync::kb::Encryption::E2e
    )
}

/// ADR-116 Amendment 1 (interim): switching a KB to E2E is refused while its
/// history holds plaintext content, and the collection is left as it was. A
/// collection op that does not switch is not refused, and a KB with no
/// history switches. Kills a check that refuses every collection op, one that
/// never refuses, and one that applies the switch before refusing it.
#[tokio::test]
async fn switching_to_e2e_is_refused_while_history_holds_plaintext() {
    let mut fresh = shared_kb().await;
    let r = collection_op(&mut fresh, |c| {
        c.set_encryption(mae_sync::kb::Encryption::E2e)
    })
    .await;
    assert!(
        r.error.is_none(),
        "no history: the switch is allowed: {:?}",
        r.error
    );
    assert!(is_e2e(&fresh).await);

    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    retitle(&mut env, "bob", "B").await;
    assert_eq!(
        history(&env).await.len(),
        1,
        "precondition: history holds a version"
    );
    let r = collection_op(&mut env, |c| {
        c.set_encryption(mae_sync::kb::Encryption::E2e)
    })
    .await;
    assert_eq!(error_kind(&r), "history_holds_plaintext");
    assert!(!is_e2e(&env).await, "the refused switch was not applied");
    let r = collection_op(&mut env, |c| {
        c.upsert_member(&fp("erin"), "erin", SyncRole::Viewer)
    })
    .await;
    assert!(
        r.error.is_none(),
        "an op that does not switch is not refused: {:?}",
        r.error
    );
    // Already E2E: later collection ops are not switches, and are not refused.
    let r = collection_op(&mut fresh, |c| {
        c.upsert_member(&fp("finn"), "finn", SyncRole::Viewer)
    })
    .await;
    assert!(
        r.error.is_none(),
        "an already-E2E KB is not refused: {:?}",
        r.error
    );
}

/// The switch guard is in the write itself, so no path around
/// `kb/collection_op` reaches it: a peer's `apply_update`, a `share_doc` and a
/// `restore_doc` of the whole E2E collection are each refused over plaintext
/// history with the collection left as it was; an update that carries the
/// switch together with a member is refused whole, the member included; each
/// refusal is counted. Kills a guard on one method only, and one that applies
/// the rest of a mixed update.
#[tokio::test]
async fn every_write_path_refuses_a_switch_over_plaintext_whole() {
    let mut env = shared_kb().await;
    retitle(&mut env, "alice", "A").await;
    retitle(&mut env, "bob", "B").await;
    let kbc = format!("kbc:{KB}");
    let state = env.store.encode_state(&kbc).await.unwrap();
    let flipped = |extra: bool| {
        let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
        if extra {
            let _ = c.upsert_member(&fp("gus"), "gus", SyncRole::Viewer);
        }
        let _ = c.set_encryption(mae_sync::kb::Encryption::E2e);
        c.encode_state()
    };
    let peer = crate::doc_editors::Attribution::MeshPeer("peer");
    let by = crate::doc_editors::Attribution::Principal("alice");
    let results = [
        env.store
            .apply_update(&kbc, &flipped(true), None, peer)
            .await,
        env.store.share_doc(&kbc, &flipped(false), by).await,
        env.store.restore_doc(&kbc, &flipped(false), by).await,
    ];
    for (i, r) in results.into_iter().enumerate() {
        let e = r
            .err()
            .unwrap_or_else(|| panic!("path {i} applied the switch"));
        let kind = storage_error(e).data.unwrap()["kind"].clone();
        assert_eq!(kind, "history_holds_plaintext", "path {i}");
    }
    assert!(!is_e2e(&env).await);
    let now = KbCollectionDoc::from_bytes(&env.store.encode_state(&kbc).await.unwrap()).unwrap();
    assert!(now.role_of(&fp("gus")).is_none(), "half-applied");
    assert_eq!(env.store.e2e_switches_refused(), 3);
}

/// ADR-113 O17 (decided provisionally in PR-4): switching a KB to E2E is
/// refused while it holds any publication-review revision, even with no
/// history at all, and the collection is left as it was; a KB of the same
/// shape without one switches. A revision in any state counts: they are never
/// deleted (E7). Kills a switch guard that reads history alone.
#[tokio::test]
async fn switching_to_e2e_is_refused_while_the_kb_holds_review_revisions() {
    for state in ["in_review", "withdrawn"] {
        let mut env = shared_kb().await;
        let rev = crate::review::store::Revision {
            revision_id: "rv-1".into(),
            kb_id: KB.into(),
            node_id: NODE.into(),
            request_id: "rq-1".into(),
            doc_code: None,
            rev_no: None,
            source_sha256: "00".repeat(32),
            version: "00".repeat(16),
            cutoff_wal: 0,
            history_seq: 1,
            state: state.into(),
            doc_type: None,
            template_id: None,
            template_sha256: None,
            approval_record: "act".into(),
            replaces: None,
            created_by: fp("bob"),
            created_by_kind: "person".into(),
            created_at: 0,
            approved_at: None,
            in_force_since: None,
            ended_at: None,
        };
        env.store
            .review_write(move |c| crate::review::store::insert_revision(c, &rev))
            .await
            .unwrap();
        assert!(history(&env).await.is_empty(), "precondition: no history");
        let r = collection_op(&mut env, |c| {
            c.set_encryption(mae_sync::kb::Encryption::E2e)
        })
        .await;
        assert_eq!(error_kind(&r), "revisions_hold_plaintext", "{state}");
        assert!(!is_e2e(&env).await, "the refused switch was not applied");
    }
}
