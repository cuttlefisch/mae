//! `kb/rename` and `mae-daemon kb rename` (#1118): only the KB's owner
//! renames it, `kb/query.my_kbs` lists the newest owner-signed name, and the
//! KB's id never changes. Attacker model: a member, a stranger, and a writer
//! of raw collection updates (a relay) each try to make another name listed.

use super::*;
use mae_mcp::identity::Identity;
use mae_sync::kb::KbNameRecord;

const KB: &str = "kb-rename";

struct Env {
    store: Arc<DocStore>,
    bc: SharedBroadcaster,
    docs: HashSet<String>,
    owner: Arc<Identity>,
    editor: Identity,
    viewer: Identity,
}

/// A KB this daemon owns, created with its id as its name, with an editor
/// and a viewer.
async fn env() -> Env {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let owner = Arc::new(Identity::generate("owner"));
    store.set_signer(Arc::clone(&owner));
    let ofp = owner.fingerprint();
    let r = kb_share_as(
        &store,
        &bc,
        Some("owner"),
        Some(&ofp),
        KB,
        "owner",
        &mut docs,
    )
    .await;
    assert!(r.error.is_none(), "share: {:?}", r.error);
    let (editor, viewer) = (Identity::generate("editor"), Identity::generate("viewer"));
    for (who, role) in [(&editor, "editor"), (&viewer, "viewer")] {
        let msg = kb_member_msg("kb/add_member", KB, &who.fingerprint(), Some(role));
        let r = dispatch_as(&store, &bc, Some("owner"), Some(&ofp), msg, &mut docs).await;
        assert!(r.error.is_none(), "add {role}: {:?}", r.error);
    }
    Env {
        store,
        bc,
        docs,
        owner,
        editor,
        viewer,
    }
}

fn rename_msg(title: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/rename",
        "params":{"kb_id": KB, "title": title}})
}

async fn rename_as(e: &mut Env, who: &str, title: &str) -> JsonRpcResponse {
    let msg = rename_msg(serde_json::json!(title));
    dispatch_as(&e.store, &e.bc, Some("x"), Some(who), msg, &mut e.docs).await
}

/// `(kb_id, title)` of this KB as `who` lists it.
async fn listed(e: &Env, who: &str) -> (String, Option<String>) {
    let v = crate::kb_query::dispatch(
        "kb/query.my_kbs",
        &serde_json::json!({}),
        &e.store,
        crate::collab_handler::Caller::keyed(Some(who)),
        crate::kb_query::KbQueryLimits::default(),
    )
    .await
    .unwrap_or_else(|err| panic!("my_kbs: {err:?}"));
    let kb = v["kbs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kb_id"] == KB)
        .unwrap_or_else(|| panic!("{KB} not listed for {who}: {v}"));
    (
        kb["kb_id"].as_str().unwrap().to_string(),
        kb["title"].as_str().map(str::to_string),
    )
}

/// Write `s` into the stored collection as a raw update, as a relay could.
async fn inject(e: &Env, s: &mae_sync::kb::SignedKbName) {
    let mut coll = load_coll(&e.store, KB).await;
    let update = coll.put_signed_name(s);
    e.store
        .apply_update(&format!("kbc:{KB}"), &update, None, TEST_BY)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_owner_renames_and_every_member_sees_it_under_the_same_id() {
    let mut e = env().await;
    let ofp = e.owner.fingerprint();
    assert_eq!(listed(&e, &ofp).await, (KB.into(), Some(KB.into())));

    let r = rename_as(&mut e, &ofp, "Mapa de red").await;
    assert!(r.error.is_none(), "rename: {:?}", r.error);
    for who in [ofp.clone(), e.editor.fingerprint(), e.viewer.fingerprint()] {
        assert_eq!(
            listed(&e, &who).await,
            (KB.into(), Some("Mapa de red".into()))
        );
    }
    // The name it was created with stays: an old peer shows that one.
    assert_eq!(load_coll(&e.store, KB).await.name(), KB);

    // Renamed again at once: the second wins, within the same millisecond too.
    for t in ["Segundo", "Tercero"] {
        assert!(rename_as(&mut e, &ofp, t).await.error.is_none());
    }
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("Tercero"));

    // An owner-signed name dated far ahead (a clock that was wrong): the
    // next rename still lands after it.
    let ahead = KbNameRecord {
        kb_id: KB.into(),
        name: "adelantado".into(),
        author: ofp.clone(),
        issued_at: u64::MAX / 2,
    }
    .sign(&e.owner.secret_bytes());
    inject(&e, &ahead).await;
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("adelantado"));
    assert!(rename_as(&mut e, &ofp, "Cuarto").await.error.is_none());
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("Cuarto"));
}

#[tokio::test]
async fn a_member_or_a_stranger_cannot_rename() {
    let mut e = env().await;
    let ofp = e.owner.fingerprint();
    assert!(rename_as(&mut e, &ofp, "Owner's").await.error.is_none());
    let stranger = Identity::generate("stranger").fingerprint();
    for who in [e.editor.fingerprint(), e.viewer.fingerprint(), stranger] {
        let r = rename_as(&mut e, &who, "Theirs").await;
        assert!(r.error.is_some(), "{who} renamed the KB");
    }
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("Owner's"));
}

#[tokio::test]
async fn a_name_written_around_the_rpc_is_never_listed_unless_the_owner_signed_it() {
    let e = env().await;
    let ofp = e.owner.fingerprint();
    let record = |author: &Identity, claimed: &str, name: &str| {
        KbNameRecord {
            kb_id: KB.into(),
            name: name.into(),
            author: claimed.into(),
            issued_at: u64::MAX / 2,
        }
        .sign(&author.secret_bytes())
    };
    // A member's own validly signed record, far in the future.
    inject(&e, &record(&e.editor, &e.editor.fingerprint(), "editor's")).await;
    // A stranger's record claiming the owner, with the owner's public key.
    let stranger = Identity::generate("stranger");
    let mut forged = record(&stranger, &ofp, "forged");
    forged.author_pubkey = e.owner.public().to_bytes();
    inject(&e, &forged).await;
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some(KB));
    // The owner's own record, written the same way, is listed.
    inject(&e, &record(&e.owner, &ofp, "owner-signed")).await;
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("owner-signed"));
}

#[tokio::test]
async fn a_bad_title_is_refused_and_changes_nothing() {
    let mut e = env().await;
    let ofp = e.owner.fingerprint();
    for title in [
        serde_json::json!(""),
        serde_json::json!("  "),
        serde_json::json!("a\nb"),
        serde_json::json!("x".repeat(201)),
        serde_json::json!(7),
        serde_json::Value::Null,
    ] {
        let msg = rename_msg(title.clone());
        let r = dispatch_as(&e.store, &e.bc, Some("o"), Some(&ofp), msg, &mut e.docs).await;
        assert!(r.error.is_some(), "accepted title {title}");
    }
    assert!(load_coll(&e.store, KB).await.signed_names().is_empty());
}

#[tokio::test]
async fn the_operator_renames_only_a_kb_this_daemon_owns() {
    let e = env().await;
    let r = operator_rename(&e.store, &e.owner, KB, "Por el operador").await;
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        listed(&e, &e.owner.fingerprint()).await.1.as_deref(),
        Some("Por el operador")
    );
    // Another identity is not this KB's owner.
    let other = Identity::generate("other");
    assert!(operator_rename(&e.store, &other, KB, "x").await.is_err());
    assert!(operator_rename(&e.store, &e.owner, KB, "\u{7}")
        .await
        .is_err());
    assert!(operator_rename(&e.store, &e.owner, "no-such-kb", "x")
        .await
        .is_err());
}

/// A rename that reports success is one the listing shows. A daemon named
/// the KB's owner (a re-share under its key, `set_owner`) whose membership
/// log is anchored at another key's genesis, with no cross-signed rotation:
/// its name would never count, so the rename is refused and nothing written.
#[tokio::test]
async fn a_rename_no_peer_would_list_is_refused_not_reported_done() {
    use mae_sync::kb::{KbCollectionDoc, Role};
    use mae_sync::membership::MembershipAction;
    let store = test_doc_store();
    let daemon = Arc::new(Identity::generate("daemon"));
    store.set_signer(Arc::clone(&daemon));
    let first = Identity::generate("first-owner");
    let ffp = first.fingerprint();
    let mut coll = KbCollectionDoc::new_owned(KB, &ffp, "first");
    let g = coll.build_membership_op(
        KB,
        MembershipAction::Admit,
        &ffp,
        Some(Role::Owner),
        true,
        &ffp,
        1,
        None,
        0,
    );
    let sig = g.sign(&first.secret_bytes());
    let _ = coll.append_signed_op(&g, &sig, &first.public().to_bytes());
    let _ = coll.set_owner(&daemon.fingerprint(), "daemon");
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();

    let r = operator_rename(&store, &daemon, KB, "Nunca visto").await;
    let err = r.expect_err("reported a rename no one lists");
    assert!(err.contains("nothing was written"), "{err}");
    assert!(load_coll(&store, KB).await.signed_names().is_empty());
}

/// A log a member rooted (only its self-`Rebind`) has no genesis: the rename
/// writes the owner's and its name is listed.
#[tokio::test]
async fn a_rename_on_a_member_rooted_log_seeds_the_genesis_and_is_listed() {
    use mae_sync::kb::KbCollectionDoc;
    let store = test_doc_store();
    let daemon = Arc::new(Identity::generate("daemon"));
    store.set_signer(Arc::clone(&daemon));
    let mut coll = KbCollectionDoc::new_owned(KB, &daemon.fingerprint(), "daemon");
    let (m, m2) = (rotor_keys(71), rotor_keys(72));
    let _ = coll.author_rebind(KB, &m.2, &m2.2, &m2.1, &m2.3, &m.0, &m.1, 1);
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();

    operator_rename(&store, &daemon, KB, "Listado")
        .await
        .expect("renamed");
    let ops = load_coll(&store, KB).await.oplog_ops(KB);
    assert!(mae_sync::membership::has_anchored_genesis(
        &ops,
        &daemon.public().to_bytes()
    ));
    let coll = load_coll(&store, KB).await;
    assert_eq!(
        coll.owner_signed_name(KB, &daemon.public().to_bytes())
            .as_deref(),
        Some("Listado")
    );
}

/// The owner's newest name dated at the last representable time: no later
/// record exists, so a rename says so instead of writing one that may lose.
#[tokio::test]
async fn a_rename_after_a_name_at_the_end_of_time_is_refused() {
    let mut e = env().await;
    let ofp = e.owner.fingerprint();
    let last = KbNameRecord {
        kb_id: KB.into(),
        name: "final".into(),
        author: ofp.clone(),
        issued_at: u64::MAX,
    }
    .sign(&e.owner.secret_bytes());
    inject(&e, &last).await;
    let r = rename_as(&mut e, &ofp, "Después").await;
    // The reason, not only an error: a record also at u64::MAX could win or
    // lose on its key, so only this refusal is deterministic.
    let err = r.error.expect("renamed past u64::MAX");
    assert!(err.message.contains("latest possible time"), "{err:?}");
    assert_eq!(load_coll(&e.store, KB).await.signed_names().len(), 1);
    assert_eq!(listed(&e, &ofp).await.1.as_deref(), Some("final"));
}
