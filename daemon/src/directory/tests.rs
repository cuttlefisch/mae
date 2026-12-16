//! The directory sync's rules, against real files in a private temporary
//! directory and a real grants store. Attacker model: whoever can write the
//! file, or a directory above it, grants read access; an export that lost a
//! group, stopped, or was dated ahead must not leave readers it no longer
//! names; an identity that differs from a grant's by a slash or a letter's
//! case is another identity.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::source::{self, SourceError, FUTURE_MTIME_TOLERANCE_SECS};
use super::*;

const ISS: &str = "https://idp.example/";
const INTERVAL: u64 = 60;
const MAX_AGE: u64 = 3600;

/// A private directory whose own mode is 0700; its ancestors are the
/// environment's temporary directory, which must itself be trusted.
fn private_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn write(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn groups(g: &[(&str, &[&str])]) -> String {
    let groups: serde_json::Map<String, serde_json::Value> = g
        .iter()
        .map(|(name, subs)| {
            let subs: Vec<_> = subs
                .iter()
                .map(|s| serde_json::json!({"iss": ISS, "sub": s}))
                .collect();
            (name.to_string(), subs.into())
        })
        .collect();
    serde_json::json!({"schema": 1, "groups": groups}).to_string()
}

fn settings(file: &Path, kbs: &[(&str, &[&str])]) -> DirectorySettings {
    DirectorySettings {
        source: ReaderSource::File,
        file: Some(file.to_path_buf()),
        interval_secs: Some(INTERVAL),
        max_source_age_secs: Some(MAX_AGE),
        kbs: kbs
            .iter()
            .map(|(kb, g)| (kb.to_string(), g.iter().map(|s| s.to_string()).collect()))
            .collect::<BTreeMap<_, _>>(),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    file: PathBuf,
    store: GrantStore,
    settings: DirectorySettings,
}

fn fixture(body: &str, kbs: &[(&str, &[&str])]) -> Fixture {
    let dir = private_dir();
    let file = dir.path().join("groups.json");
    write(&file, body);
    let settings = settings(&file, kbs);
    Fixture {
        store: GrantStore::open_memory().unwrap(),
        _dir: dir,
        file,
        settings,
    }
}

impl Fixture {
    fn pass(&self) -> PassOutcome {
        run_pass(&self.store, &self.settings, unix_now()).unwrap()
    }
    fn reads(&self, kb: &str, sub: &str) -> bool {
        self.store.reads(kb, ISS, sub, unix_now())
    }
}

fn set_mtime(path: &Path, t: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

// --- The file ------------------------------------------------------------

#[test]
fn a_good_file_is_read_with_its_hash_and_mtime() {
    let f = fixture(&groups(&[("readers", &["alice"])]), &[]);
    let src = source::read(&f.file, unix_now(), MAX_AGE).unwrap_or_else(|e| {
        panic!("the temporary directory's ancestors must be trusted for these tests: {e}")
    });
    let bytes = std::fs::read(&f.file).unwrap();
    use sha2::Digest;
    assert_eq!(src.sha256, hex::encode(sha2::Sha256::digest(&bytes)));
    assert!(src.groups["readers"].contains(&(ISS.to_string(), "alice".to_string())));
}

#[test]
fn a_malformed_file_is_refused_whole() {
    let cases = [
        r#"{"schema": 2, "groups": {}}"#,
        r#"{"schema": 1, "groups": {}, "extra": 1}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "i", "sub": "s", "role": "editor"}]}}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "i", "sub": ""}]}}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "", "sub": "s"}]}}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "i", "sub": "a\u0000b"}]}}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "i"}]}}"#,
        r#"{"schema": 1, "groups": {"g": [], "g": []}}"#,
        r#"{"schema": 1, "groups": {"": []}}"#,
        r#"{"schema": 1, "groups": {"g": [{"iss": "i", "sub": 7}]}}"#,
        r#"{"schema": 1}"#,
        "not json",
    ];
    for body in cases {
        assert!(source::parse(body.as_bytes()).is_err(), "accepted: {body}");
    }
    // One bad subject among good ones refuses everything: nothing is applied.
    let f = fixture(
        r#"{"schema": 1, "groups": {"readers": [{"iss": "https://idp.example/", "sub": "alice"},
           {"iss": "https://idp.example/", "sub": ""}]}}"#,
        &[("kb-a", &["readers"])],
    );
    let out = f.pass();
    assert_eq!(out.error.as_ref().map(SourceError::kind), Some("malformed"));
    assert!(out.changes.is_empty());
    assert!(!f.reads("kb-a", "alice"));
}

#[test]
fn a_symlink_is_not_followed() {
    let f = fixture(&groups(&[("readers", &["alice"])]), &[]);
    let link = f.file.with_file_name("link.json");
    std::os::unix::fs::symlink(&f.file, &link).unwrap();
    let r = source::read(&link, unix_now(), MAX_AGE);
    assert!(matches!(r, Err(SourceError::Unreadable(_))), "{r:?}");
}

#[test]
fn a_file_others_can_write_is_refused() {
    let f = fixture(&groups(&[("readers", &["alice"])]), &[]);
    for mode in [0o620, 0o602, 0o666] {
        std::fs::set_permissions(&f.file, std::fs::Permissions::from_mode(mode)).unwrap();
        let r = source::read(&f.file, unix_now(), MAX_AGE);
        assert!(
            matches!(r, Err(SourceError::Writable { .. })),
            "{mode:o}: {r:?}"
        );
    }
    std::fs::set_permissions(&f.file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(source::read(&f.file, unix_now(), MAX_AGE).is_ok());
}

/// Every directory above the file counts, not only its own: whoever can
/// write the grandparent can rename the parent and put another file in its
/// place.
#[test]
fn a_group_writable_grandparent_is_refused() {
    let top = private_dir();
    let grand = top.path().join("grand");
    let parent = grand.join("parent");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = parent.join("groups.json");
    write(&file, &groups(&[("readers", &["alice"])]));

    std::fs::set_permissions(&grand, std::fs::Permissions::from_mode(0o770)).unwrap();
    let r = source::read(&file, unix_now(), MAX_AGE);
    match r {
        Err(SourceError::Writable { path, .. }) => assert_eq!(path, grand.canonicalize().unwrap()),
        other => panic!("a group-writable grandparent was trusted: {other:?}"),
    }
    // Sticky, as /tmp is: whoever writes it cannot rename what others own.
    std::fs::set_permissions(&grand, std::fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(source::read(&file, unix_now(), MAX_AGE).is_ok());
    std::fs::set_permissions(&grand, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(source::read(&file, unix_now(), MAX_AGE).is_ok());
}

/// The owner rule, decided on the uid: neither this process's user nor root
/// is refused, for the file and for a directory alike.
#[test]
fn an_owner_other_than_the_daemon_or_root_is_refused() {
    let me = unsafe { libc::geteuid() };
    let stranger = if me == 4242 { 4243 } else { 4242 };
    let p = Path::new("/x");
    assert!(source::trusted_file(p, stranger, 0o600).is_err());
    assert!(source::trusted_dir(p, stranger, 0o700).is_err());
    for uid in [me, 0] {
        assert!(source::trusted_file(p, uid, 0o600).is_ok());
        assert!(source::trusted_dir(p, uid, 0o755).is_ok());
    }
}

#[test]
fn a_file_dated_a_year_ahead_grants_nothing() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    set_mtime(
        &f.file,
        SystemTime::now() + Duration::from_secs(365 * 86400),
    );
    let out = f.pass();
    assert_eq!(
        out.error.as_ref().map(SourceError::kind),
        Some("future_mtime")
    );
    assert!(!f.reads("kb-a", "alice"));
    assert!(f.store.grants().unwrap().is_empty());
}

#[test]
fn the_future_tolerance_is_a_bound_and_not_a_window_of_trust() {
    let now = 1_000_000;
    let tol = FUTURE_MTIME_TOLERANCE_SECS;
    assert!(source::fresh(now + tol, now, MAX_AGE).is_ok());
    assert!(source::fresh(now + tol + 1, now, MAX_AGE).is_err());
    assert!(source::fresh(now - MAX_AGE as i64, now, MAX_AGE).is_ok());
    assert!(source::fresh(now - MAX_AGE as i64 - 1, now, MAX_AGE).is_err());
}

#[test]
fn a_stale_file_is_refused_not_warned_about() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    set_mtime(
        &f.file,
        SystemTime::now() - Duration::from_secs(MAX_AGE + 60),
    );
    let out = f.pass();
    assert_eq!(out.error.as_ref().map(SourceError::kind), Some("stale"));
    assert!(!f.reads("kb-a", "alice"));
}

// --- A pass ---------------------------------------------------------------

#[test]
fn a_member_removed_from_the_file_is_refused_after_the_next_pass() {
    let f = fixture(
        &groups(&[("readers", &["alice", "bob"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    assert!(f.reads("kb-a", "alice") && f.reads("kb-a", "bob"));
    assert!(!f.reads("kb-b", "alice"), "a grant reaches only its KB");
    write(&f.file, &groups(&[("readers", &["bob"])]));
    let out = f.pass();
    assert!(!f.reads("kb-a", "alice"));
    assert!(f.reads("kb-a", "bob"));
    assert_eq!(out.changes.len(), 1);
    assert_eq!(out.changes[0].action, "revoke");
}

/// A mapped group the file does not contain applies nothing: an export that
/// lost one group must not read as that group emptied.
#[test]
fn an_absent_group_changes_nothing() {
    let f = fixture(
        &groups(&[("readers", &["alice"]), ("staff", &["carol"])]),
        &[("kb-a", &["readers", "staff"])],
    );
    f.pass();
    write(&f.file, &groups(&[("staff", &["carol"])]));
    let out = f.pass();
    assert_eq!(out.error, None);
    assert_eq!(out.absent_groups, vec!["readers".to_string()]);
    assert!(out.changes.is_empty(), "{:?}", out.changes);
    assert!(
        f.reads("kb-a", "alice"),
        "the absent group's reader was removed"
    );
}

/// A group present with no subject removes its readers.
#[test]
fn an_empty_group_removes_its_readers() {
    let f = fixture(
        &groups(&[("readers", &["alice"]), ("staff", &["carol"])]),
        &[("kb-a", &["readers", "staff"])],
    );
    f.pass();
    write(&f.file, &groups(&[("readers", &[]), ("staff", &["carol"])]));
    let out = f.pass();
    assert!(out.absent_groups.is_empty());
    assert!(!f.reads("kb-a", "alice"));
    assert!(f.reads("kb-a", "carol"));
}

#[test]
fn a_grant_the_mapping_no_longer_names_is_revoked() {
    let mut f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    f.settings = settings(&f.file, &[("kb-b", &["readers"])]);
    f.pass();
    assert!(!f.reads("kb-a", "alice"));
    assert!(f.reads("kb-b", "alice"));
}

/// A pass that cannot read the file ends every grant at once, keeps the rows
/// (it is not an empty directory), and the next good pass restores them
/// without a revocation in between.
#[test]
fn a_missing_file_stops_every_grant_and_keeps_the_rows() {
    let f = fixture(
        &groups(&[("readers", &["alice", "bob"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    let before = f.store.grants().unwrap();
    std::fs::remove_file(&f.file).unwrap();
    let out = f.pass();
    assert_eq!(
        out.error.as_ref().map(SourceError::kind),
        Some("unreadable")
    );
    assert!(!f.reads("kb-a", "alice"));
    assert!(f.store.kbs_for(ISS, "alice", unix_now()).is_empty());
    assert_eq!(
        f.store.grants().unwrap(),
        before,
        "a failed pass changed the rows"
    );
    assert!(!f.store.health(unix_now()).unwrap().healthy);

    write(&f.file, &groups(&[("readers", &["alice", "bob"])]));
    let out = f.pass();
    assert!(out.changes.is_empty());
    assert!(f.reads("kb-a", "alice"));
    let revoked = f
        .store
        .log()
        .unwrap()
        .iter()
        .filter(|e| e.action == "revoke")
        .count();
    assert_eq!(revoked, 0);
}

/// The access check reads the pass's record, never the file: a file left to
/// age past its bound ends the grants with no pass in between.
#[test]
fn grants_end_when_the_file_ages_past_its_bound() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    let later = unix_now() + MAX_AGE as i64 + 1;
    assert!(f.reads("kb-a", "alice"));
    assert!(!f.store.reads("kb-a", ISS, "alice", later));
    assert!(f.store.kbs_for(ISS, "alice", later).is_empty());
}

#[test]
fn no_pass_yet_grants_nothing() {
    let store = GrantStore::open_memory().unwrap();
    assert!(!store.health(unix_now()).unwrap().healthy);
    assert!(!store.reads("kb-a", ISS, "alice", unix_now()));
}

/// `iss` and `sub` are compared byte for byte: a trailing slash or a letter's
/// case names another identity.
#[test]
fn iss_and_sub_match_exactly() {
    let f = fixture(
        &groups(&[("readers", &["Alice"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    let now = unix_now();
    assert!(f.store.reads("kb-a", "https://idp.example/", "Alice", now));
    for (iss, sub) in [
        ("https://idp.example", "Alice"),
        ("https://IDP.example/", "Alice"),
        ("https://idp.example//", "Alice"),
        ("https://idp.example/", "alice"),
        ("https://idp.example/", "Alice "),
    ] {
        assert!(!f.store.reads("kb-a", iss, sub, now), "{iss} {sub}");
    }
}

// --- The record -----------------------------------------------------------

#[test]
fn every_grant_and_revocation_is_logged_with_its_run_and_source() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    let first = f.pass();
    write(&f.file, &groups(&[("readers", &["bob"])]));
    let second = f.pass();
    let log = f.store.log().unwrap();
    let summary: Vec<_> = log
        .iter()
        .map(|e| {
            (
                e.action.as_str(),
                e.grant.subject.as_str(),
                e.run_id.clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("grant", "alice", first.run_id.clone()),
            ("grant", "bob", second.run_id.clone()),
            ("revoke", "alice", second.run_id.clone()),
        ]
    );
    assert_eq!(log[0].source_sha256, first.source_sha256.clone().unwrap());
    assert_eq!(log[2].source_sha256, second.source_sha256.clone().unwrap());
    assert_eq!(f.store.check(), Ok(3));
}

#[test]
fn the_log_refuses_edits_and_a_row_it_does_not_record_is_found() {
    let dir = private_dir();
    let db = dir.path().join(GRANTS_FILE);
    let file = dir.path().join("groups.json");
    write(&file, &groups(&[("readers", &["alice"])]));
    let store = GrantStore::open(&db).unwrap();
    run_pass(
        &store,
        &settings(&file, &[("kb-a", &["readers"])]),
        unix_now(),
    )
    .unwrap();

    let raw = sqlite::Connection::open(&db).unwrap();
    for sql in [
        "UPDATE directory_grant_log SET subject = 'mallory'",
        "DELETE FROM directory_grant_log",
        "UPDATE directory_passes SET ok = 1",
        "DELETE FROM directory_passes",
    ] {
        assert!(raw.execute(sql).is_err(), "allowed: {sql}");
    }
    raw.execute(
        "INSERT INTO directory_readers VALUES ('kb-a', 'https://idp.example/', 'mallory', \
         'readers', 'forged', 0)",
    )
    .unwrap();
    assert!(
        store.check().is_err(),
        "a row with no log entry went unnoticed"
    );
}

// --- Configuration, principal, eligibility --------------------------------

#[test]
fn the_configuration_has_no_defaults() {
    assert!(
        DirectorySettings::default().issues().is_empty(),
        "off is valid"
    );
    let file = PathBuf::from("/etc/mae/groups.json");
    let full = settings(&file, &[("kb-a", &["readers"])]);
    assert!(full.issues().is_empty(), "{:?}", full.issues());
    let broken = [
        DirectorySettings {
            interval_secs: None,
            ..full.clone()
        },
        DirectorySettings {
            max_source_age_secs: None,
            ..full.clone()
        },
        DirectorySettings {
            max_source_age_secs: Some(INTERVAL - 1),
            ..full.clone()
        },
        DirectorySettings {
            interval_secs: Some(1),
            max_source_age_secs: Some(1),
            ..full.clone()
        },
        DirectorySettings {
            file: None,
            ..full.clone()
        },
        DirectorySettings {
            file: Some("groups.json".into()),
            ..full.clone()
        },
        DirectorySettings {
            kbs: BTreeMap::new(),
            ..full.clone()
        },
        settings(&file, &[("kb-a", &[])]),
    ];
    for s in broken {
        assert!(!s.issues().is_empty(), "accepted: {s:?}");
    }
    let unknown =
        "file = \"/x\"\ninterval_secs = 60\nmax_source_age_secs = 60\nrole = \"editor\"\n";
    assert!(toml::from_str::<DirectorySettings>(unknown).is_err());
}

#[test]
fn a_directory_principal_round_trips_and_nothing_else_parses_as_one() {
    let p = principal("https://idp.example/", "a\"b");
    assert_eq!(
        parse_principal(&p),
        Some(("https://idp.example/".into(), "a\"b".into()))
    );
    for other in [
        "SHA256:abc",
        "idp-unbound:[\"i\",\"s\"]",
        "directory:[\"i\"]",
        "directory:[\"i\",\"s\",\"t\"]",
        "directory: [\"i\",\"s\"]",
        "directory:[\"i\", \"s\"]",
    ] {
        assert_eq!(parse_principal(other), None, "{other}");
    }
}

fn vp(credential: Credential, kind: PrincipalKind, iss: &str, sub: &str) -> ValidatedPrincipal {
    ValidatedPrincipal {
        principal: "p".into(),
        audience: vec![],
        expires_at: 0,
        issuer: iss.into(),
        subject: sub.into(),
        credential,
        kind,
        sign_in: None,
    }
}

use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};

/// Only an identity-provider sign-in reads through a grant, bound to a key
/// or not, whatever the binding's kind; never a daemon-issued token.
#[test]
fn only_a_sign_in_is_eligible() {
    use Credential::*;
    use PrincipalKind::*;
    for (c, k) in [(IdpUnbound, Agent), (IdpBound, Person), (IdpBound, Agent)] {
        assert!(
            reader::eligible(&vp(c, k, ISS, "a")).is_some(),
            "{c:?} {k:?}"
        );
    }
    for (c, k) in [
        (SelfIssued, Person),
        (SelfIssued, Agent),
        (Directory, Agent),
    ] {
        assert!(
            reader::eligible(&vp(c, k, ISS, "a")).is_none(),
            "{c:?} {k:?}"
        );
    }
    assert!(reader::eligible(&vp(IdpUnbound, Agent, "", "a")).is_none());
    assert!(reader::eligible(&vp(IdpUnbound, Agent, ISS, "")).is_none());
    let r = reader::as_reader(&vp(IdpBound, Person, ISS, "a")).unwrap();
    assert_eq!(
        (r.credential, r.kind, r.sign_in.is_none()),
        (Directory, Agent, true)
    );
    assert_eq!(r.principal, principal(ISS, "a"));
}

/// Every `kb/query.*` method is classed for directory readers on purpose: a
/// new one is answered under a grant only once it is added to
/// `READ_METHODS`, and this test names the two that never are.
#[test]
fn every_kb_query_method_is_classed_for_directory_readers() {
    let never = ["kb/query.my_kbs", "kb/query.my_wrapped_key"];
    for m in crate::kb_query::METHODS {
        assert!(
            reader::READ_METHODS.contains(m) ^ never.contains(m),
            "{m} is neither a directory read nor excluded on purpose"
        );
    }
    for m in reader::READ_METHODS {
        assert!(
            crate::kb_query::METHODS.contains(m),
            "{m} is not a kb/query method"
        );
    }
}

/// After a restart, the grants the previous process left count only once a
/// pass of this one confirms them: the file may have changed, or been made
/// untrusted, while the daemon was down.
#[test]
fn after_a_restart_nothing_counts_until_a_pass() {
    let dir = private_dir();
    let db = dir.path().join(GRANTS_FILE);
    let file = dir.path().join("groups.json");
    write(&file, &groups(&[("readers", &["alice"])]));
    let s = settings(&file, &[("kb-a", &["readers"])]);
    let before = GrantStore::open(&db).unwrap();
    run_pass(&before, &s, unix_now()).unwrap();
    assert!(before.reads("kb-a", ISS, "alice", unix_now()));
    drop(before);

    let after = GrantStore::open(&db).unwrap();
    assert!(
        after.health(unix_now()).unwrap().healthy,
        "the record is good"
    );
    assert!(!after.reads("kb-a", ISS, "alice", unix_now()));
    assert!(after.kbs_for(ISS, "alice", unix_now()).is_empty());
    write(&file, &groups(&[("readers", &[])]));
    run_pass(&after, &s, unix_now()).unwrap();
    assert!(!after.reads("kb-a", ISS, "alice", unix_now()));
}

/// A failed pass ends the grants even when its failure cannot be written
/// down, so the record's latest pass is still the good one.
#[test]
fn a_failure_that_cannot_be_recorded_still_ends_the_grants() {
    let dir = private_dir();
    let db = dir.path().join(GRANTS_FILE);
    let file = dir.path().join("groups.json");
    write(&file, &groups(&[("readers", &["alice"])]));
    let s = settings(&file, &[("kb-a", &["readers"])]);
    let store = GrantStore::open(&db).unwrap();
    run_pass(&store, &s, unix_now()).unwrap();
    assert!(store.reads("kb-a", ISS, "alice", unix_now()));

    let raw = sqlite::Connection::open(&db).unwrap();
    raw.execute(
        "CREATE TRIGGER full_disk BEFORE INSERT ON directory_passes \
         BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(
        run_pass(&store, &s, unix_now()).is_err(),
        "the failure was recorded"
    );
    assert!(
        store.health(unix_now()).unwrap().healthy,
        "the record still reads good"
    );
    assert!(!store.reads("kb-a", ISS, "alice", unix_now()));
    assert!(!store.serving(unix_now()));
}

/// An export gone wrong is refused before it is read, not after. The bound
/// is the decision: no file over 8 MiB is read whatever the constant says,
/// and the sizes below are literals so that a looser constant fails here
/// rather than reading a file the size it allows.
#[test]
fn a_file_over_the_cap_is_refused_before_it_is_read() {
    const EIGHT_MIB: u64 = 8 * 1024 * 1024;
    assert!(
        // A runtime check, not a const one: a looser cap must fail this
        // test, not stop the build.
        std::hint::black_box(source::MAX_SOURCE_BYTES) <= EIGHT_MIB,
        "the cap was raised past 8 MiB"
    );
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    let sized = |len: u64| {
        let file = std::fs::File::options().write(true).open(&f.file).unwrap();
        file.set_len(len).unwrap();
    };
    sized(EIGHT_MIB + 1);
    let out = f.pass();
    assert_eq!(out.error.as_ref().map(SourceError::kind), Some("too_large"));
    assert!(!f.reads("kb-a", "alice"));
    sized(EIGHT_MIB);
    let at_cap = source::read(&f.file, unix_now(), MAX_AGE);
    assert_eq!(
        at_cap.err().map(|e| e.kind()),
        Some("malformed"),
        "the cap itself is read"
    );
}

/// A pass that fails before it can apply (here, the table cannot be read)
/// ends the grants, though no failure is recorded at all.
#[test]
fn a_pass_that_errors_before_applying_ends_the_grants() {
    let dir = private_dir();
    let db = dir.path().join(GRANTS_FILE);
    let file = dir.path().join("groups.json");
    write(&file, &groups(&[("readers", &["alice"])]));
    let s = settings(&file, &[("kb-a", &["readers"])]);
    let store = GrantStore::open(&db).unwrap();
    run_pass(&store, &s, unix_now()).unwrap();
    assert!(store.reads("kb-a", ISS, "alice", unix_now()));

    let raw = sqlite::Connection::open(&db).unwrap();
    raw.execute("ALTER TABLE directory_readers RENAME TO gone")
        .unwrap();
    assert!(
        run_pass(&store, &s, unix_now()).is_err(),
        "the pass read the table"
    );
    assert!(!store.reads("kb-a", ISS, "alice", unix_now()));
    assert!(!store.serving(unix_now()));
}

/// Recording a failure ends the grants itself, before anything is written:
/// the store's own contract, whoever calls it.
#[test]
fn recording_a_failure_ends_the_grants() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    f.pass();
    assert!(f.reads("kb-a", "alice"));
    f.store
        .record_failure("r", unix_now(), MAX_AGE, &SourceError::NotRegular)
        .unwrap();
    assert!(!f.reads("kb-a", "alice"));
    assert!(!f.store.serving(unix_now()));
}

/// A pass that panicked inside a transaction leaves the store usable: the
/// next good pass applies and the grants count again.
#[test]
fn a_panic_inside_a_transaction_does_not_end_the_grants_for_good() {
    let f = fixture(
        &groups(&[("readers", &["alice"])]),
        &[("kb-a", &["readers"])],
    );
    let store = std::sync::Arc::new(f.store);
    let s = std::sync::Arc::clone(&store);
    let panicked = std::thread::spawn(move || s.poison_inside_a_transaction()).join();
    assert!(panicked.is_err(), "the holder panicked");
    run_pass(&store, &f.settings, unix_now()).unwrap();
    assert!(store.reads("kb-a", ISS, "alice", unix_now()));
}
