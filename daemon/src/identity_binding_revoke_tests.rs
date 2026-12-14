//! Revoked keys (ADR-098 Amendment 5). Attacker model: a person's key, or the
//! agent holding the same key, keeps acting after the binding is removed, by
//! binding the key again, by a cache that never notices another process's
//! change, or by a log that no longer says who revoked what.

use super::super::log::{self, Actor};
use super::super::{BindingError, BindingStore, BoundBy, Selector};
use mae_mcp::identity::Identity;

const ISS: &str = "https://idp.example.com";

fn op() -> Actor {
    Actor::Cli {
        os_user: "test".into(),
        command: "test".into(),
    }
}

fn fp() -> String {
    Identity::generate("member").fingerprint()
}

fn consistent(store: &BindingStore) {
    let entries = store.log().unwrap();
    log::verify(&entries).unwrap();
    log::check_table(&entries, &store.list().unwrap()).unwrap();
    let revoked: Vec<String> = store
        .revoked()
        .unwrap()
        .into_iter()
        .map(|r| r.fingerprint)
        .collect();
    log::check_revoked(&entries, &revoked).unwrap();
}

/// Unbinding revokes the key: nothing binds it again, to the same subject or
/// another, until `unrevoke`; the subject itself may bind a new key. Every
/// step leaves the log, the table and the revoked set agreeing. Kills: unbind
/// not revoking, bind not checking, unrevoke not lifting, a missing entry.
#[test]
fn unbinding_revokes_and_only_unrevoke_lifts_it() {
    let store = BindingStore::open_memory().unwrap();
    let (key, other) = (fp(), fp());
    store
        .bind(ISS, "alice", &key, BoundBy::Proof, &op(), 1)
        .unwrap();
    assert!(!store.is_revoked(&key).unwrap());
    let sel = Selector::Fingerprint(key.clone());
    store.unbind(&sel, &op(), 2).unwrap();
    assert!(
        store.is_revoked(&key).unwrap(),
        "this connection's own write"
    );
    assert!(!store.is_revoked(&other).unwrap());
    for subject in ["alice", "bob"] {
        let again = store.bind(ISS, subject, &key, BoundBy::Admin, &op(), 3);
        assert!(matches!(again, Err(BindingError::KeyRevoked)), "{subject}");
    }
    store
        .bind(ISS, "alice", &other, BoundBy::Proof, &op(), 4)
        .unwrap();
    consistent(&store);
    let r = store.unrevoke(&key, &op(), 5).unwrap();
    assert_eq!((r.subject.as_str(), r.revoked_at), ("alice", 2));
    assert!(!store.is_revoked(&key).unwrap());
    assert!(matches!(
        store.unrevoke(&key, &op(), 6),
        Err(BindingError::NotFound)
    ));
    store
        .bind(ISS, "bob", &key, BoundBy::Admin, &op(), 7)
        .unwrap();
    consistent(&store);
    let actions: Vec<String> = store.log().unwrap().into_iter().map(|e| e.action).collect();
    assert_eq!(
        actions,
        ["bind", "unbind", "revoke", "bind", "unrevoke", "bind"]
    );
}

/// The CLI is another process with its own connection: its unbind and
/// unrevoke reach the serving daemon's next check, cached or not. Kills: a
/// cache that is never re-read.
#[test]
fn another_connections_change_reaches_the_next_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    let (daemon, cli) = (
        BindingStore::open(&path).unwrap(),
        BindingStore::open(&path).unwrap(),
    );
    let key = fp();
    cli.bind(ISS, "alice", &key, BoundBy::Proof, &op(), 1)
        .unwrap();
    assert!(
        !daemon.is_revoked(&key).unwrap(),
        "the cache is filled here"
    );
    cli.unbind(&Selector::Fingerprint(key.clone()), &op(), 2)
        .unwrap();
    assert!(daemon.is_revoked(&key).unwrap());
    cli.unrevoke(&key, &op(), 3).unwrap();
    assert!(!daemon.is_revoked(&key).unwrap());
}

/// A revoked key the log never recorded shows. Kills: `check_revoked`
/// accepting any set.
#[test]
fn a_revocation_the_log_never_recorded_shows() {
    let store = BindingStore::open_memory().unwrap();
    let key = fp();
    store
        .bind(ISS, "alice", &key, BoundBy::Proof, &op(), 1)
        .unwrap();
    consistent(&store);
    store
        .lock()
        .execute(format!(
            "INSERT INTO revoked_keys VALUES ('{key}', '{ISS}', 'alice', 'proof', 2)"
        ))
        .unwrap();
    let entries = store.log().unwrap();
    assert_eq!(
        log::check_revoked(&entries, std::slice::from_ref(&key)),
        Err(key)
    );
}

/// The table and log as they were before revocation (2026-12-14).
const OLD_SCHEMA: &str = "CREATE TABLE identity_bindings (
         issuer TEXT NOT NULL, subject TEXT NOT NULL, fingerprint TEXT NOT NULL UNIQUE,
         kind TEXT NOT NULL DEFAULT 'agent' CHECK (kind IN ('person', 'agent')),
         bound_by TEXT NOT NULL CHECK (bound_by IN ('proof', 'admin')),
         bound_at INTEGER NOT NULL, PRIMARY KEY (issuer, subject));
     CREATE TABLE identity_binding_log (
         seq INTEGER PRIMARY KEY, at INTEGER NOT NULL,
         action TEXT NOT NULL CHECK (action IN ('baseline', 'bind', 'unbind', 'set_kind')),
         issuer TEXT NOT NULL, subject TEXT NOT NULL, fingerprint TEXT NOT NULL,
         kind_before TEXT, kind_after TEXT, bound_by TEXT,
         actor_kind TEXT NOT NULL CHECK (actor_kind IN ('cli', 'proof', 'daemon')),
         actor TEXT NOT NULL, command TEXT NOT NULL,
         prev_hash TEXT NOT NULL, entry_hash TEXT NOT NULL);
     CREATE TRIGGER identity_binding_log_no_update BEFORE UPDATE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;
     CREATE TRIGGER identity_binding_log_no_delete BEFORE DELETE ON identity_binding_log
         BEGIN SELECT RAISE(ABORT, 'the binding log is append-only'); END;";

/// A file written before revocation opens with every entry, field and hash
/// as it was, the chain intact, the append-only triggers in force, and room
/// for the new entries; opening it again changes nothing. Kills: a copy that
/// drops or alters rows, triggers not recreated, no migration at all (the
/// first unbind then fails on the old CHECK).
#[test]
fn an_older_log_is_widened_without_touching_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    let keys = [fp(), fp(), fp()];
    {
        let conn = sqlite::Connection::open(&path).unwrap();
        conn.execute(OLD_SCHEMA).unwrap();
        for (i, (who, key)) in ["alice", "bob", "carol"].iter().zip(&keys).enumerate() {
            conn.execute(format!(
                "INSERT INTO identity_bindings VALUES ('{ISS}', '{who}', '{key}', 'agent', 'proof', {i})"
            ))
            .unwrap();
            let b = super::super::Binding {
                issuer: ISS.into(),
                subject: who.to_string(),
                fingerprint: key.clone(),
                kind: crate::oauth_self_issue::PrincipalKind::Agent,
                bound_by: BoundBy::Proof,
                bound_at: i as i64,
            };
            let change = log::Change {
                action: "bind",
                binding: &b,
                kind_before: None,
                kind_after: Some(b.kind),
                actor: &op(),
                at: i as i64,
            };
            log::append(&conn, &change).unwrap();
        }
    }
    let before = log::entries(&sqlite::Connection::open(&path).unwrap()).unwrap();
    assert_eq!(before.len(), 3);

    let store = BindingStore::open(&path).unwrap();
    assert_eq!(store.log().unwrap(), before, "every entry as it was");
    consistent(&store);
    let refused = store
        .lock()
        .execute("UPDATE identity_binding_log SET actor = 'x'");
    assert!(refused.is_err(), "the append-only triggers are back");
    let refused = store.lock().execute("DELETE FROM identity_binding_log");
    assert!(refused.is_err());

    store
        .unbind(&Selector::Fingerprint(keys[1].clone()), &op(), 9)
        .unwrap();
    consistent(&store);
    drop(store);
    let again = BindingStore::open(&path).unwrap();
    assert_eq!(again.log().unwrap().len(), 5);
    assert_eq!(&again.log().unwrap()[..3], &before[..]);
}
