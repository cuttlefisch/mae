//! `mae-daemon kb member` (the operator's bridge until ADR-098): membership of
//! a KB this daemon owns, through the same write path as `kb/add_member`,
//! signed as the daemon. A real seeded KB; reads checked through `kb/query`,
//! the surface a member actually uses.

use mae_mcp::identity::Identity;
use mae_sync::kb::Role;
use serde_json::json;

use super::apply_tests::{fixture_files, fixture_repo, seeded, KB};
use crate::collab_handler::{operator_change_membership, operator_list_members, OperatorMemberOp};
use crate::doc_store::DocStore;
use crate::kb_query::{self, KbQueryLimits};

const NODE: &str = "0a000000-0000-4000-8000-000000000001";

async fn reads(store: &DocStore, who: &Identity) -> bool {
    let params = json!({"kb_id": KB, "node_id": NODE});
    let fp = who.fingerprint();
    kb_query::dispatch(
        "kb/query.get",
        &params,
        store,
        crate::collab_handler::Caller::keyed(Some(&fp)),
        KbQueryLimits::default(),
    )
    .await
    .is_ok()
}

/// Add as viewer, then remove: the member reads exactly while a member, the
/// change is in the signed op-log both times, and `list` shows it. Kills: a
/// change that never reaches the roles, or a removal that does not revoke.
#[tokio::test]
async fn a_member_reads_exactly_while_a_member() {
    let r = fixture_repo(&fixture_files());
    let (store, daemon, _) = seeded(&r).await;
    let editor_a = Identity::generate("editor-a");
    let fp = editor_a.fingerprint();
    assert!(!reads(&store, &editor_a).await, "not yet a member");

    let add = OperatorMemberOp::Add {
        member: &fp,
        role: Role::Viewer,
        label: "editor-a",
    };
    let out = operator_change_membership(&store, &daemon, KB, add)
        .await
        .unwrap();
    assert_eq!(out["signed_oplog"], true);
    assert_eq!(out["action"], "add", "{out}");
    assert_eq!(out["added"], true, "{out}");
    assert!(out.get("removed").is_none(), "{out}");
    assert!(reads(&store, &editor_a).await, "a viewer reads");
    let (owner, members) = operator_list_members(&store, KB).await.unwrap();
    assert_eq!(owner, daemon.fingerprint());
    assert!(
        members.contains(&(fp.clone(), "viewer".to_string())),
        "{members:?}"
    );

    let remove = || {
        operator_change_membership(
            &store,
            &daemon,
            KB,
            OperatorMemberOp::Remove { member: &fp },
        )
    };
    let out = remove().await.unwrap();
    assert_eq!(out["signed_oplog"], true);
    assert_eq!(out["action"], "remove", "{out}");
    assert_eq!(out["removed"], true, "{out}");
    assert!(!reads(&store, &editor_a).await, "removed, no longer reads");
    // The operator command refuses a second removal outright.
    let again = remove().await.unwrap_err();
    assert!(again.contains("is not a member"), "{again}");
}

/// An add with no label: the shape every refusal case uses.
fn add(member: &str, role: Role) -> OperatorMemberOp<'_> {
    OperatorMemberOp::Add {
        member,
        role,
        label: "",
    }
}

/// Every refusal writes nothing. Kills: acting on a KB another identity owns,
/// transferring or touching ownership, accepting a non-fingerprint member.
#[tokio::test]
async fn refusals_write_nothing() {
    let r = fixture_repo(&fixture_files());
    let (store, daemon, _) = seeded(&r).await;
    let before = operator_list_members(&store, KB).await.unwrap();
    let stranger = Identity::generate("not-the-owner");
    let member = Identity::generate("m").fingerprint();
    let owner_fp = daemon.fingerprint();
    let cases: Vec<(&Identity, OperatorMemberOp<'_>, &str)> = vec![
        (&stranger, add(&member, Role::Viewer), "owned by"),
        (&daemon, add(&member, Role::Owner), "viewer or editor"),
        (&daemon, add(&owner_fp, Role::Editor), "owner"),
        (
            &daemon,
            OperatorMemberOp::Remove { member: &owner_fp },
            "owner",
        ),
        (&daemon, add("alice", Role::Viewer), "fingerprint"),
        (&daemon, add("SHA256:", Role::Viewer), "fingerprint"),
        (&daemon, add("SHA256:abc def", Role::Viewer), "fingerprint"),
        (
            &daemon,
            OperatorMemberOp::Remove { member: &member },
            "not a member",
        ),
    ];
    for (op_id, op, want) in cases {
        let e = operator_change_membership(&store, op_id, KB, op)
            .await
            .unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
    }
    let e = operator_change_membership(&store, &daemon, "no-such-kb", add(&member, Role::Viewer))
        .await
        .unwrap_err();
    assert!(e.contains("no-such-kb"), "{e}");
    assert_eq!(operator_list_members(&store, KB).await.unwrap(), before);
}

/// The recovery the error message promises: re-running an add or a remove
/// completes it (signed op-log included) and changes nothing else. Kills a
/// re-run that fails, demotes, or leaves the member's access wrong.
#[tokio::test]
async fn a_rerun_completes_and_changes_nothing_else() {
    let r = fixture_repo(&fixture_files());
    let (store, daemon, _) = seeded(&r).await;
    let editor_a = Identity::generate("editor-a");
    let fp = editor_a.fingerprint();
    for _ in 0..2 {
        let add = OperatorMemberOp::Add {
            member: &fp,
            role: Role::Editor,
            label: "a",
        };
        let out = operator_change_membership(&store, &daemon, KB, add)
            .await
            .unwrap();
        assert_eq!(out["signed_oplog"], true);
    }
    let (_, members) = operator_list_members(&store, KB).await.unwrap();
    let mine: Vec<_> = members.iter().filter(|(m, _)| m == &fp).collect();
    assert_eq!(
        mine,
        vec![&(fp.clone(), "editor".to_string())],
        "once, as editor"
    );
    assert!(reads(&store, &editor_a).await);
    operator_change_membership(
        &store,
        &daemon,
        KB,
        OperatorMemberOp::Remove { member: &fp },
    )
    .await
    .unwrap();
    let e = operator_change_membership(
        &store,
        &daemon,
        KB,
        OperatorMemberOp::Remove { member: &fp },
    )
    .await
    .unwrap_err();
    assert!(
        e.contains("not a member"),
        "a second remove is refused, not re-signed: {e}"
    );
    assert!(!reads(&store, &editor_a).await);
}

/// Every real fingerprint is accepted, so the shape check never refuses a
/// genuine member (64 generated keys); near-misses are refused.
#[tokio::test]
async fn the_fingerprint_shape_accepts_every_real_key() {
    let r = fixture_repo(&fixture_files());
    let (store, daemon, _) = seeded(&r).await;
    for i in 0..64 {
        let fp = Identity::generate(&format!("k{i}")).fingerprint();
        let add = OperatorMemberOp::Add {
            member: &fp,
            role: Role::Viewer,
            label: "",
        };
        operator_change_membership(&store, &daemon, KB, add)
            .await
            .unwrap_or_else(|e| panic!("{fp}: {e}"));
    }
    let real = Identity::generate("x").fingerprint();
    for bad in [
        format!("{real}A"),
        real[..real.len() - 1].to_string(),
        real.replace('S', "s"),
    ] {
        let add = OperatorMemberOp::Add {
            member: &bad,
            role: Role::Viewer,
            label: "",
        };
        assert!(
            operator_change_membership(&store, &daemon, KB, add)
                .await
                .is_err(),
            "{bad}"
        );
    }
}

/// The same command against a RUNNING daemon, through its operator socket:
/// the change applies without stopping the store, reaches a session
/// subscribed to the KB's collection, and the socket is owner-only. Kills: a
/// live change that is not broadcast, a socket other accounts can open, and a
/// socket that serves anything but the membership commands.
#[cfg(unix)]
#[tokio::test]
async fn a_running_daemon_takes_membership_changes_on_its_operator_socket() {
    use std::os::unix::fs::PermissionsExt;
    let r = fixture_repo(&fixture_files());
    let (store, _daemon, _) = seeded(&r).await;
    let dir = tempfile::tempdir().unwrap();
    let path = crate::operator_socket::path(dir.path());
    let listener = crate::operator_socket::bind(&path).await.unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "owner-only");
    let dir_mode = std::fs::metadata(path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "in a private directory");
    let bc: mae_mcp::broadcast::SharedBroadcaster = Default::default();
    let mut watcher = {
        let mut b = bc.lock().unwrap();
        let rx = b.subscribe(5, vec!["sync_update".into()]);
        b.subscribe_doc(5, &format!("kbc:{KB}"));
        rx
    };
    let server = tokio::spawn(crate::operator_socket::serve(
        listener,
        std::sync::Arc::clone(&store),
        bc.clone(),
        None,
    ));

    let editor_a = Identity::generate("editor-a");
    let fp = editor_a.fingerprint();
    let add = json!({"kb_id": KB, "member": fp, "role": "viewer", "label": "editor-a"});
    let out = crate::operator_socket::request(&path, "member.add", add)
        .await
        .unwrap()
        .expect("a daemon answers");
    assert_eq!(out["signed_oplog"], true);
    assert!(reads(&store, &editor_a).await, "the live store changed");
    assert!(watcher.try_recv().is_ok(), "a connected session saw it");

    let list = crate::operator_socket::request(&path, "member.list", json!({"kb_id": KB}))
        .await
        .unwrap()
        .unwrap();
    assert!(list["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["member"] == json!(fp) && m["role"] == "viewer"));

    let rm = json!({"kb_id": KB, "member": fp});
    let out = crate::operator_socket::request(&path, "member.remove", rm)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out["removed"], true, "{out}");
    assert!(!reads(&store, &editor_a).await, "removed at once");

    for method in ["kb/query.get", "member.grant_owner", ""] {
        let e = crate::operator_socket::request(&path, method, json!({"kb_id": KB}))
            .await
            .unwrap_err();
        assert!(e.contains("unknown operator method"), "{method}: {e}");
    }
    // A live socket is never taken over by a second daemon.
    assert!(crate::operator_socket::bind(&path).await.is_err());
    server.abort();
    // With no daemon answering, the command falls back to the stopped store.
    let _ = server.await;
    drop(watcher);
}

/// With nothing listening, `request` says so (`None`), so the command uses
/// the stopped store; a stale socket file is replaced on the next start.
#[cfg(unix)]
#[tokio::test]
async fn no_daemon_means_the_offline_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = crate::operator_socket::path(dir.path());
    let none = crate::operator_socket::request(&path, "member.list", json!({"kb_id": KB})).await;
    assert_eq!(none, Ok(None));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"stale").unwrap();
    assert!(
        crate::operator_socket::bind(&path).await.is_ok(),
        "a stale file is replaced"
    );
}

/// The socket's directory must be a real directory: a symlink in its place
/// (one another account could aim elsewhere) is refused, not followed.
#[cfg(unix)]
#[tokio::test]
async fn the_socket_directory_is_never_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(
        elsewhere.path(),
        dir.path().join(crate::operator_socket::DIR_NAME),
    )
    .unwrap();
    let path = crate::operator_socket::path(dir.path());
    assert!(crate::operator_socket::bind(&path).await.is_err());
    assert!(
        std::fs::read_dir(elsewhere.path())
            .unwrap()
            .next()
            .is_none(),
        "nothing created there"
    );
}

/// `kb/remove_member` succeeds for a key that is not on the member list, and
/// says it removed nobody (#1086). Kills an answer that reports every removal
/// as one that removed somebody.
#[tokio::test]
async fn a_removal_over_rpc_says_whether_anyone_was_removed() {
    use crate::collab_handler::tests::{dispatch_as, kb_member_msg, test_broadcaster};
    let r = fixture_repo(&fixture_files());
    let (store, daemon, _) = seeded(&r).await;
    let bc = test_broadcaster();
    let mut docs = std::collections::HashSet::new();
    let owner = daemon.fingerprint();
    let member = Identity::generate("viewer").fingerprint();
    for (method, removed) in [
        ("kb/remove_member", Some(false)),
        ("kb/add_member", None),
        ("kb/remove_member", Some(true)),
        ("kb/remove_member", Some(false)),
    ] {
        let msg = kb_member_msg(method, KB, &member, Some("viewer"));
        let resp = dispatch_as(&store, &bc, Some("daemon"), Some(&owner), msg, &mut docs).await;
        let out = resp.result.expect("the owner manages members");
        assert_eq!(
            out.get("removed"),
            removed.map(|b| json!(b)).as_ref(),
            "{out}"
        );
        let action = if removed.is_some() { "remove" } else { "add" };
        assert_eq!(out["action"], action, "{out}");
    }
}
