//! The binding log (ADR-117 D7). Attacker model: someone who can reach the
//! bindings file (or the operator, later denying it) changes who is bound or
//! who counts as a person, and the record should say so. A change that
//! leaves no entry, an entry edited, removed or forged in the middle of the
//! chain, or a refused change that still logs, each must show.
//!
//! Not covered, by design (stated in the module): a writer who rewrites the
//! whole chain consistently. Only signing the head elsewhere catches that.

use super::super::{BindingStore, BoundBy, Selector};
use super::*;
use mae_mcp::identity::Identity;

const ISS: &str = "https://idp.example.com";

fn fp() -> String {
    Identity::generate("member").fingerprint()
}

fn cli(user: &str, command: &str) -> Actor {
    Actor::Cli {
        os_user: user.into(),
        command: command.into(),
    }
}

/// Bind, make a person, make an agent again, unbind: five entries (the
/// unbind revokes the key, ADR-098 Amendment 5), each with its actor, its
/// time and the kind before and after; the chain holds.
/// Kills: a change without its entry, `kind_before` lost.
#[test]
fn every_change_is_logged_with_who_when_and_the_kind_before_and_after() {
    let store = BindingStore::open_memory().unwrap();
    let a = fp();
    let sel = Selector::Fingerprint(a.clone());
    let proof = Actor::Proof {
        principal: a.clone(),
    };
    store
        .bind(ISS, "ana", &a, BoundBy::Proof, &proof, 100)
        .unwrap();
    let admin = cli("operadora", "binding set-kind --kind person");
    store
        .set_kind(&sel, PrincipalKind::Person, &admin, 200)
        .unwrap();
    let other = cli("otro", "binding set-kind --kind agent");
    store
        .set_kind(&sel, PrincipalKind::Agent, &other, 300)
        .unwrap();
    store
        .unbind(&sel, &cli("operadora", "binding unbind"), 400)
        .unwrap();

    let log = store.log().unwrap();
    let rows: Vec<_> = log
        .iter()
        .map(|e| {
            (
                e.action.as_str(),
                e.at,
                e.kind_before.as_deref(),
                e.kind_after.as_deref(),
                e.actor_kind.as_str(),
                e.actor.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("bind", 100, None, Some("agent"), "proof", a.as_str()),
            (
                "set_kind",
                200,
                Some("agent"),
                Some("person"),
                "cli",
                "operadora"
            ),
            (
                "set_kind",
                300,
                Some("person"),
                Some("agent"),
                "cli",
                "otro"
            ),
            ("unbind", 400, Some("agent"), None, "cli", "operadora"),
            ("revoke", 400, None, None, "cli", "operadora"),
        ]
    );
    for e in &log {
        assert_eq!((e.issuer.as_str(), e.subject.as_str()), (ISS, "ana"));
        assert_eq!(e.fingerprint, a);
    }
    assert_eq!(log[1].command, "binding set-kind --kind person");
    assert_eq!(verify(&log), Ok(5));
    assert_eq!(log[0].prev_hash, ZERO_HASH);
    assert_eq!(log[1].prev_hash, log[0].entry_hash);
}

/// A refused change writes no entry: the entry is in the change's own
/// transaction. Kills: logging before the refusal, or outside the
/// transaction.
#[test]
fn a_refused_change_logs_nothing() {
    let store = BindingStore::open_memory().unwrap();
    let (a, b) = (fp(), fp());
    let op = cli("o", "c");
    store.bind(ISS, "ana", &a, BoundBy::Admin, &op, 1).unwrap();
    let before = store.log().unwrap().len();
    let refused = [
        store.bind(ISS, "ana", &b, BoundBy::Admin, &op, 2).err(),
        store.bind(ISS, "otra", &a, BoundBy::Admin, &op, 2).err(),
        store
            .bind(ISS, "otra", "not-a-key", BoundBy::Admin, &op, 2)
            .err(),
        store
            .unbind(&Selector::Fingerprint(b.clone()), &op, 2)
            .err(),
        store
            .set_kind(&Selector::Fingerprint(b), PrincipalKind::Person, &op, 2)
            .err(),
    ];
    assert!(refused.iter().all(Option::is_some), "{refused:?}");
    assert_eq!(store.log().unwrap().len(), before);
    assert_eq!(verify(&store.log().unwrap()), Ok(before));
}

/// The table refuses UPDATE and DELETE; with its triggers dropped (whoever
/// holds the file can), an edited, a removed and a re-hashed entry each
/// break the chain at that entry. Kills: `verify` skipping a check.
#[test]
fn an_edit_in_the_middle_of_the_log_breaks_its_chain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    let store = BindingStore::open(&path).unwrap();
    let op = cli("o", "c");
    for (i, sub) in ["a", "b", "c", "d"].iter().enumerate() {
        store
            .bind(ISS, sub, &fp(), BoundBy::Admin, &op, i as i64)
            .unwrap();
    }
    assert_eq!(verify(&store.log().unwrap()), Ok(4));
    let raw = sqlite::Connection::open(&path).unwrap();
    for sql in [
        "UPDATE identity_binding_log SET actor = 'nadie' WHERE seq = 2",
        "DELETE FROM identity_binding_log WHERE seq = 2",
    ] {
        assert!(raw.execute(sql).is_err(), "the table allowed: {sql}");
    }
    raw.execute(
        "DROP TRIGGER identity_binding_log_no_update; DROP TRIGGER identity_binding_log_no_delete;",
    )
    .unwrap();
    let broken_at = |sql: &str| {
        raw.execute("SAVEPOINT t").unwrap();
        raw.execute(sql).unwrap();
        // Read on the editing connection: the edit is not committed.
        let r = verify(&entries(&raw).unwrap());
        raw.execute("ROLLBACK TO t; RELEASE t").unwrap();
        r.map_err(|b| b.seq)
    };
    // An actor rewritten: that entry no longer matches its hash.
    assert_eq!(
        broken_at("UPDATE identity_binding_log SET actor = 'nadie' WHERE seq = 2"),
        Err(2)
    );
    // An entry removed: the next one is out of sequence.
    assert_eq!(
        broken_at("DELETE FROM identity_binding_log WHERE seq = 2"),
        Err(3)
    );
    // An entry rewritten with a fresh, matching hash: the next entry's
    // `prev_hash` no longer names it.
    let mut e = store.log().unwrap()[1].clone();
    e.actor = "nadie".into();
    let forged = e.computed_hash();
    let sql = format!(
        "UPDATE identity_binding_log SET actor = 'nadie', entry_hash = '{forged}' WHERE seq = 2"
    );
    assert_eq!(broken_at(&sql), Err(3));
    // Untouched, it still holds.
    assert_eq!(verify(&store.log().unwrap()), Ok(4));
}

/// A file from a version without the log: the first open writes one
/// `baseline` entry per binding then present, by the daemon, and a second
/// open (or a second process) writes none. Kills: baseline on every open,
/// and no baseline at all.
#[test]
fn the_first_open_marks_where_the_log_starts_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    let (a, b) = (fp(), fp());
    {
        let old = sqlite::Connection::open(&path).unwrap();
        old.execute(
            "CREATE TABLE identity_bindings (issuer TEXT NOT NULL, subject TEXT NOT NULL,
                 fingerprint TEXT NOT NULL UNIQUE, kind TEXT NOT NULL DEFAULT 'agent',
                 bound_by TEXT NOT NULL, bound_at INTEGER NOT NULL,
                 PRIMARY KEY (issuer, subject));",
        )
        .unwrap();
        old.execute(format!(
            "INSERT INTO identity_bindings VALUES ('{ISS}', 'ana', '{a}', 'person', 'admin', 5),
                 ('{ISS}', 'bea', '{b}', 'agent', 'proof', 6);"
        ))
        .unwrap();
    }
    let first = BindingStore::open(&path).unwrap();
    let second = BindingStore::open(&path).unwrap();
    let log = second.log().unwrap();
    let rows: Vec<_> = log
        .iter()
        .map(|e| {
            (
                e.action.as_str(),
                e.subject.as_str(),
                e.kind_after.as_deref(),
                e.actor_kind.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("baseline", "ana", Some("person"), "daemon"),
            ("baseline", "bea", Some("agent"), "daemon"),
        ]
    );
    first
        .set_kind(
            &Selector::Fingerprint(b),
            PrincipalKind::Person,
            &cli("o", "c"),
            9,
        )
        .unwrap();
    drop((first, second));
    let again = BindingStore::open(&path).unwrap();
    assert_eq!(verify(&again.log().unwrap()), Ok(3));
}

/// The baseline itself checks the log under the write lock, so two
/// processes opening an old file at once write it once. Kills: the baseline
/// written whenever it is asked.
#[test]
fn the_baseline_is_written_once_even_if_asked_twice() {
    let store = BindingStore::open_memory().unwrap();
    store
        .bind(ISS, "ana", &fp(), BoundBy::Admin, &cli("o", "c"), 1)
        .unwrap();
    let all = store.list().unwrap();
    baseline(&store.lock(), &all, 2).unwrap();
    assert_eq!(
        store.log().unwrap().len(),
        1,
        "a second baseline was written"
    );
}

/// Once the log has started, opening the store only reads, so it neither
/// waits on nor blocks the other writer (the serving daemon or the CLI).
/// Kills: every open taking the write lock.
#[test]
fn an_open_does_not_wait_for_a_writer_once_the_log_has_started() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    BindingStore::open(&path)
        .unwrap()
        .bind(ISS, "ana", &fp(), BoundBy::Admin, &cli("o", "c"), 1)
        .unwrap();
    let writer = sqlite::Connection::open(&path).unwrap();
    writer.execute("BEGIN IMMEDIATE").unwrap();
    let opened = BindingStore::open(&path);
    writer.execute("ROLLBACK").unwrap();
    assert!(
        opened.is_ok(),
        "the open waited on a writer: {:?}",
        opened.err()
    );
}

/// Replaying the log gives the table; a binding changed in the table with
/// no entry (whoever holds the file can, and so could a writer that
/// predates the log) shows, whichever way it was changed. Kills: the replay
/// ignoring `set_kind` or `unbind`, and the comparison skipping the kind.
#[test]
fn a_table_edit_with_no_entry_shows_against_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b.db");
    let store = BindingStore::open(&path).unwrap();
    let op = cli("o", "c");
    let (a, b, c) = (fp(), fp(), fp());
    store.bind(ISS, "ana", &a, BoundBy::Proof, &op, 1).unwrap();
    store.bind(ISS, "bea", &b, BoundBy::Admin, &op, 2).unwrap();
    store.bind(ISS, "cai", &c, BoundBy::Admin, &op, 3).unwrap();
    let ana = Selector::Fingerprint(a.clone());
    store.set_kind(&ana, PrincipalKind::Person, &op, 4).unwrap();
    store.unbind(&Selector::Fingerprint(b), &op, 5).unwrap();
    let log = store.log().unwrap();
    assert_eq!(check_table(&log, &store.list().unwrap()), Ok(()));

    let raw = sqlite::Connection::open(&path).unwrap();
    let mismatch = |sql: &str| {
        raw.execute("SAVEPOINT t").unwrap();
        raw.execute(sql).unwrap();
        let table = super::super::select(&raw, None).unwrap();
        raw.execute("ROLLBACK TO t; RELEASE t").unwrap();
        check_table(&log, &table).map_err(|m| (m.subject, m.reason))
    };
    let made_person =
        mismatch("UPDATE identity_bindings SET kind = 'person' WHERE subject = 'cai'");
    assert_eq!(
        made_person,
        Err(("cai".into(), "the table's binding differs from the log's"))
    );
    let rebound = mismatch(&format!(
        "UPDATE identity_bindings SET fingerprint = '{}' WHERE subject = 'cai'",
        fp()
    ));
    assert_eq!(
        rebound,
        Err(("cai".into(), "the table's binding differs from the log's"))
    );
    let added = mismatch(&format!(
        "INSERT INTO identity_bindings VALUES ('{ISS}', 'bea', '{}', 'agent', 'admin', 9)",
        fp()
    ));
    assert_eq!(
        added,
        Err((
            "bea".into(),
            "the table holds a binding the log never recorded"
        ))
    );
    let removed = mismatch("DELETE FROM identity_bindings WHERE subject = 'ana'");
    assert_eq!(
        removed,
        Err(("ana".into(), "the log holds a binding the table does not"))
    );
}
