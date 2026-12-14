//! `backup create|restore` sealed with age.
//!
//! What must hold: a sealed backup restores byte-for-byte for every recipient;
//! a wrong identity, a truncated file or a flipped byte is refused and leaves
//! nothing behind; no key is echoed; the output never holds plaintext; and
//! the recipient rules (two or more of one class, `--single-recipient`
//! recorded) are kept. Each holds for both classes, post-quantum and X25519.

use super::backup_tests::{fixture, lines, Fixture};
use crate::backup::{self, Class, Seal, AGE_MAGIC, MANIFEST_PATH};
use age::secrecy::ExposeSecret;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A fresh age identity of `class`: its secret and public key, as text.
fn keypair(class: Class) -> (String, String) {
    match class {
        Class::Pq => {
            let id = age::pq::Identity::generate();
            let secret = id.to_string().expose_secret().to_string();
            (secret, id.to_public().to_string())
        }
        #[allow(deprecated)] // the classic class is what is under test here
        Class::X25519 => {
            let id = age::x25519::Identity::generate();
            let secret = id.to_string().expose_secret().to_string();
            (secret, id.to_public().to_string())
        }
    }
}

/// A fresh identity of `class` written 0600 under `dir`; its public key, as
/// the recipient `create` parses, and its text; and its secret.
fn identity_of(
    dir: &Path,
    name: &str,
    class: Class,
) -> (PathBuf, backup::Recipient, String, String) {
    let (secret, public) = keypair(class);
    let path = dir.join(name);
    std::fs::write(&path, format!("# test identity\n{secret}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = backup::parse_recipient(&public, "test").unwrap();
    assert_eq!(r.class(), class);
    (path, r, public, secret)
}

/// An X25519 identity (the smaller keys), as most tests need one.
fn identity(dir: &Path, name: &str) -> (PathBuf, backup::Recipient, String) {
    let (path, r, _, secret) = identity_of(dir, name, Class::X25519);
    (path, r, secret)
}

const CLASSES: [Class; 2] = [Class::Pq, Class::X25519];

struct Sealed {
    f: Fixture,
    archive: PathBuf,
    ids: Vec<(PathBuf, String)>,
}

/// The fixture backed up, sealed to two fresh X25519 recipients.
fn sealed() -> Sealed {
    sealed_to(Class::X25519)
}

/// The fixture backed up, sealed to two fresh recipients of `class`.
fn sealed_to(class: Class) -> Sealed {
    let f = fixture();
    let keys = f.root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let (a, ra, _, sa) = identity_of(&keys, "a.txt", class);
    let (b, rb, _, sb) = identity_of(&keys, "b.txt", class);
    let out = f.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let archive = out.join("backup.tar.age");
    let seal = Seal::To {
        recipients: vec![ra, rb],
        single: false,
    };
    backup::run_create_sealed(&f.config, &archive, &seal).unwrap();
    Sealed {
        f,
        archive,
        ids: vec![(a, sa), (b, sb)],
    }
}

fn holds(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The names in `dir`, sorted; empty for a missing directory.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn a_sealed_backup_restores_byte_for_byte_with_either_identity_of_either_class() {
    for class in CLASSES {
        restores_with_either_identity(class);
    }
}

fn restores_with_either_identity(class: Class) {
    let s = sealed_to(class);
    let mut plain = None;
    for (i, (id, _)) in s.ids.iter().enumerate() {
        let dir = s.f.root.join(format!("restored-{i}"));
        backup::run_restore_with(&s.archive, &dir, Some(id)).unwrap();
        // `verify` checks every file's sha256 against the manifest.
        let got = lines(&dir);
        for (key, n) in &s.f.expected {
            assert!(got.contains(&format!("{key}={n}")), "{key}={n} in {got:?}");
        }
        let m = std::fs::read(dir.join(MANIFEST_PATH)).unwrap();
        assert!(!holds(&m, b"single_recipient"), "two recipients");
        let recorded = format!("\"recipient_class\": \"{}\"", class.name());
        assert!(holds(&m, recorded.as_bytes()), "{class:?} recorded");
        match &plain {
            None => plain = Some(m),
            Some(p) => assert_eq!(p, &m, "both identities restore the same backup"),
        }
    }
}

#[test]
fn the_output_holds_no_plaintext_and_staging_stays_in_the_data_dir() {
    let s = sealed();
    let bytes = std::fs::read(&s.archive).unwrap();
    assert!(bytes.starts_with(AGE_MAGIC));
    let identity_dir = s.f.config.instance_paths().identity_dir.unwrap();
    let key = std::fs::read(identity_dir.join("id_ed25519")).unwrap();
    for line in key.split(|b| *b == b'\n').filter(|l| l.len() >= 16) {
        assert!(
            !holds(&bytes, line),
            "a line of the private key is in the output"
        );
    }
    for marker in [
        &b"SQLite format 3"[..],
        MANIFEST_PATH.as_bytes(),
        b"mae-daemon-backup",
        b"main 3",
    ] {
        assert!(
            !holds(&bytes, marker),
            "{}",
            String::from_utf8_lossy(marker)
        );
    }
    assert_eq!(names(s.archive.parent().unwrap()), ["backup.tar.age"]);
    let staging = backup::staging_root(&s.f.config);
    assert!(staging.starts_with(s.f.config.effective_data_dir()));
    assert_eq!(names(&staging), [".lock"], "staging removed after create");
    assert_eq!(
        std::fs::metadata(&staging).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

/// Every way to open it wrongly is refused, before or during extraction, and
/// the target is left as it was: missing stays missing, empty stays empty.
#[test]
fn a_wrong_identity_a_truncation_or_a_flipped_byte_restores_nothing() {
    let s = sealed();
    let keys = s.f.root.join("keys");
    let (stranger, _, _) = identity(&keys, "stranger.txt");
    let bytes = std::fs::read(&s.archive).unwrap();
    let header = bytes
        .windows(4)
        .position(|w| w == b"\n---")
        .expect("age header end");
    let mut bad: Vec<(String, Vec<u8>, &Path)> = Vec::new();
    bad.push(("wrong identity".into(), bytes.clone(), &stranger));
    // Cut in the header, just after it, in the first chunk, at the first
    // chunk boundary (64 KiB plus its 16-byte tag), and the last byte off.
    let body = header + 4 + 16 + 44;
    for cut in [
        header / 2,
        body,
        body + 1000,
        body + 65536 + 16,
        bytes.len() - 1,
    ] {
        if cut < bytes.len() {
            bad.push((format!("cut at {cut}"), bytes[..cut].to_vec(), &s.ids[0].0));
        }
    }
    for at in [10, header + 20, body + 5, bytes.len() / 2, bytes.len() - 3] {
        let mut flipped = bytes.clone();
        flipped[at] ^= 0x01;
        bad.push((format!("bit flipped at {at}"), flipped, &s.ids[0].0));
    }
    let target_empty = s.f.root.join("empty");
    for (i, (what, archive, id)) in bad.iter().enumerate() {
        let path = s.f.root.join(format!("bad-{i}.age"));
        std::fs::write(&path, archive).unwrap();
        let missing = s.f.root.join(format!("missing-{i}"));
        std::fs::create_dir_all(&target_empty).unwrap();
        for dir in [&missing, &target_empty] {
            let err = backup::run_restore_with(&path, dir, Some(id));
            assert!(err.is_err(), "{what}: restored");
            assert!(names(dir).is_empty(), "{what}: left {:?}", names(dir));
        }
        assert!(!missing.exists(), "{what}: created the target");
    }
}

#[test]
fn a_sealed_archive_needs_an_identity_and_an_identity_needs_a_sealed_archive() {
    let s = sealed();
    let dir = s.f.root.join("r");
    let err = backup::run_restore_with(&s.archive, &dir, None).unwrap_err();
    assert!(err.contains("--identity"), "{err}");
    assert!(!dir.exists());
    let plain = s.f.root.join("out/plain.tar");
    backup::run_create(&s.f.config, &plain).unwrap();
    let err = backup::run_restore_with(&plain, &dir, Some(&s.ids[0].0)).unwrap_err();
    assert!(err.contains("not encrypted"), "{err}");
    assert!(!dir.exists());
}

/// Keys are never echoed: a secret where a recipient belongs, a malformed
/// identity file, a shared identity file.
#[test]
fn no_key_is_echoed_and_a_shared_identity_file_is_refused() {
    let tmp = tempfile::TempDir::new().unwrap();
    let (id, _, secret) = identity(tmp.path(), "id.txt");
    let none = backup::BackupSettings::default();
    let err = match backup::seal_from(&["--recipient", &secret, "out"], &none) {
        Err(e) => e,
        Ok(_) => panic!("a secret key accepted as a recipient"),
    };
    assert!(
        err.contains("SECRET") && !err.contains(&secret[16..]),
        "{err}"
    );
    let file = tmp.path().join("recipients.txt");
    std::fs::write(&file, format!("# ops\n{secret}\n")).unwrap();
    let err = match backup::seal_from(&["--recipients-file", file.to_str().unwrap(), "o"], &none) {
        Err(e) => e,
        Ok(_) => panic!("a secret key accepted from a recipients file"),
    };
    assert!(
        err.contains("line 2") && !err.contains(&secret[16..]),
        "{err}"
    );

    let garbled = tmp.path().join("garbled.txt");
    std::fs::write(&garbled, format!("{}X\n", &secret[..40])).unwrap();
    std::fs::set_permissions(&garbled, std::fs::Permissions::from_mode(0o600)).unwrap();
    let err = backup::load_identities(&garbled)
        .err()
        .expect("garbled refused");
    assert!(!err.contains(&secret[16..40]), "{err}");

    std::fs::set_permissions(&id, std::fs::Permissions::from_mode(0o640)).unwrap();
    let err = backup::load_identities(&id).err().expect("0640 refused");
    assert!(
        err.contains("0600") && !err.contains(&secret[16..]),
        "{err}"
    );
}

#[test]
fn recipients_are_two_or_more_unless_single_is_chosen_and_recorded() {
    let tmp = tempfile::TempDir::new().unwrap();
    let r: Vec<String> = (0..3)
        .map(|i| identity(tmp.path(), &format!("{i}")).1.to_string())
        .collect();
    let none = backup::BackupSettings::default();
    let count = |args: &[&str], s: &backup::BackupSettings| match backup::seal_from(args, s) {
        Ok(Seal::To { recipients, single }) => Ok((recipients.len(), single)),
        Ok(Seal::Unencrypted { chosen }) => Ok((0, chosen)),
        Err(e) => Err(e),
    };
    // No recipient: plaintext, warned (§16 warn-first), not refused.
    assert_eq!(count(&["o"], &none), Ok((0, false)));
    assert!(count(&["--single-recipient", "o"], &none).is_err());
    assert!(count(&["--recipient", &r[0], "o"], &none)
        .unwrap_err()
        .contains("only one"));
    assert_eq!(
        count(&["--recipient", &r[0], "--single-recipient", "o"], &none),
        Ok((1, true))
    );
    assert!(count(
        &[
            "--recipient",
            &r[0],
            "--recipient",
            &r[1],
            "--single-recipient",
            "o"
        ],
        &none
    )
    .is_err());
    assert!(count(&["--recipient", &r[0], "--unencrypted", "o"], &none).is_err());
    assert_eq!(count(&["--unencrypted", "o"], &none), Ok((0, true)));
    // Config and command line are joined, a repeat counted once.
    let cfg = backup::BackupSettings {
        recipients: vec![r[1].clone(), r[2].clone()],
    };
    assert_eq!(
        count(&["--recipient", &r[0], "--recipient", &r[1], "o"], &cfg),
        Ok((3, false))
    );
    assert!(
        count(&["--unencrypted", "o"], &cfg).is_err(),
        "config names recipients"
    );

    // A single-recipient backup says so in its manifest.
    let f = fixture();
    let (id, rec, _) = identity(&f.root, "only.txt");
    let out = f.root.join("one.age");
    let seal = Seal::To {
        recipients: vec![rec],
        single: true,
    };
    backup::run_create_sealed(&f.config, &out, &seal).unwrap();
    let dir = f.root.join("r");
    backup::run_restore_with(&out, &dir, Some(&id)).unwrap();
    let m = std::fs::read_to_string(dir.join(MANIFEST_PATH)).unwrap();
    assert!(m.contains("\"single_recipient\": true"), "{m}");
    assert!(!m.contains("unencrypted"), "{m}");

    // An unsealed one says why, chosen or not.
    for (chosen, why) in [(false, "no-recipients"), (true, "chosen")] {
        let out = f.root.join(format!("plain-{chosen}.tar"));
        backup::run_create_sealed(&f.config, &out, &Seal::Unencrypted { chosen }).unwrap();
        let dir = f.root.join(format!("p-{chosen}"));
        backup::run_restore(&out, &dir).unwrap();
        let m = std::fs::read_to_string(dir.join(MANIFEST_PATH)).unwrap();
        assert!(m.contains(&format!("\"unencrypted\": \"{why}\"")), "{m}");
    }
}

/// A staging directory a crash left is swept; one a live run holds is not.
#[test]
fn staging_a_crash_left_is_swept_and_a_live_one_is_kept() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join(".backup-staging");
    for name in ["dead-no-lock", "dead-unlocked", "live"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("store"), b"SQLite format 3").unwrap();
    }
    std::fs::write(root.join("dead-unlocked/.lock"), b"").unwrap();
    let live = std::fs::File::create(root.join("live/.lock")).unwrap();
    live.lock().unwrap();
    assert_eq!(backup::sweep(&root), 2);
    assert_eq!(names(&root), [".lock", "live"], "the root's own lock stays");
    drop(live);
    assert_eq!(backup::sweep(&root), 1);
    assert_eq!(names(&root), [".lock"]);
}

/// A run makes and locks its directory under the root lock. A sweep that
/// finds that lock held removes nothing, so it never takes a run directory
/// between its creation and its lock.
#[test]
fn a_sweep_never_takes_a_run_directory_before_its_lock() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join(".backup-staging");
    std::fs::create_dir_all(root.join("making")).unwrap();
    let making = std::fs::File::create(root.join(".lock")).unwrap();
    making.lock().unwrap();
    // A directory with no lock yet: a run between `create_dir` and its lock.
    assert_eq!(backup::sweep(&root), 0);
    assert_eq!(names(&root), [".lock", "making"]);
    drop(making);
    // Released with no run holding it: what a stopped run left.
    assert_eq!(backup::sweep(&root), 1);
    assert_eq!(names(&root), [".lock"]);
}

/// Restore reads its input to the end, past tar's end marker: an error there
/// (a sealed file's missing or forged last chunk, which tar never asks for
/// when the archive ends on a chunk boundary) fails the restore.
#[test]
fn an_error_after_the_tar_end_marker_fails_the_restore() {
    struct FailsAtEnd(std::io::Cursor<Vec<u8>>);
    impl std::io::Read for FailsAtEnd {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(buf)? {
                0 => Err(std::io::Error::other("last chunk failed authentication")),
                n => Ok(n),
            }
        }
    }
    let f = fixture();
    let plain = f.root.join("plain.tar");
    backup::run_create(&f.config, &plain).unwrap();
    let mut bytes = std::fs::read(&plain).unwrap();
    // Padding after the end marker, as a reader past it would see.
    bytes.extend_from_slice(&[0u8; 1024]);
    let dir = f.root.join("r");
    std::fs::create_dir_all(&dir).unwrap();
    let err = backup::extract_from(FailsAtEnd(std::io::Cursor::new(bytes)), &dir).unwrap_err();
    assert!(err.contains("last chunk"), "{err}");
}

/// One backup, one class: a mixed set is refused before anything is written,
/// and the two-recipient rule holds within a class.
#[test]
fn a_mixed_set_is_refused_before_anything_is_written() {
    let f = fixture();
    let (_, _, pq, _) = identity_of(&f.root, "pq.txt", Class::Pq);
    let (_, _, pq2, _) = identity_of(&f.root, "pq2.txt", Class::Pq);
    let (_, _, x, _) = identity_of(&f.root, "x.txt", Class::X25519);
    let none = backup::BackupSettings::default();
    for args in [
        vec!["--recipient", &pq, "--recipient", &x, "o"],
        vec![
            "--recipient",
            &x,
            "--recipient",
            &pq,
            "--recipient",
            &pq2,
            "o",
        ],
    ] {
        let err = backup::seal_from(&args, &none)
            .err()
            .expect("mixed refused");
        assert!(err.contains("one class"), "{err}");
    }
    let cfg = backup::BackupSettings {
        recipients: vec![x.clone()],
    };
    assert!(backup::seal_from(&["--recipient", &pq, "--recipient", &pq2, "o"], &cfg).is_err());
    // Through the command, with a real instance: nothing written anywhere.
    let out = f.root.join("mixed.age");
    let rest: Vec<String> = ["create", "--recipient", &pq, "--recipient", &x]
        .iter()
        .map(|s| s.to_string())
        .chain([out.display().to_string()])
        .collect();
    assert_eq!(backup::run(&f.config, &rest), 1);
    assert!(!out.exists());
    assert!(!backup::staging_root(&f.config).exists(), "no staging made");
    // Within one class: one alone needs --single-recipient; two are enough.
    let err = backup::seal_from(&["--recipient", &pq, "o"], &none)
        .err()
        .unwrap();
    assert!(err.contains("only one"), "{err}");
    match backup::seal_from(&["--recipient", &pq, "--recipient", &pq2, "o"], &none) {
        Ok(Seal::To { recipients, .. }) => assert_eq!(recipients.len(), 2),
        _ => panic!("two post-quantum recipients refused"),
    }
}

/// A key in the wrong case is refused with our message, never a panic, and
/// its text is not printed.
#[test]
fn a_recipient_in_the_wrong_case_gets_our_message() {
    for class in CLASSES {
        let (secret, public) = keypair(class);
        for (bad, must) in [
            (public.to_uppercase(), "lower case"),
            (secret.to_lowercase(), "SECRET"),
            (format!("{}x", public), "not an age recipient"),
        ] {
            let err = backup::parse_recipient(&bad, "--recipient #1")
                .err()
                .expect("refused");
            assert!(err.contains(must), "{class:?}: {err}");
            assert!(!err.to_lowercase().contains(&public[10..30]), "{err}");
        }
    }
}

/// `<out>.parcial` that a live run holds is refused and left as it is; one
/// no run holds (a stopped run's) is replaced, so one crash never stops a
/// scheduled backup; a link planted there is never written through.
#[test]
fn a_partial_a_live_run_holds_is_refused_and_an_abandoned_one_replaced() {
    let f = fixture();
    let keys = f.root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let (_, ra, _) = identity(&keys, "a.txt");
    let (_, rb, _) = identity(&keys, "b.txt");
    let seal = Seal::To {
        recipients: vec![ra, rb],
        single: false,
    };
    let out = f.root.join("busy.tar.age");
    let partial = f.root.join("busy.tar.age.parcial");
    std::fs::write(&partial, b"another run's bytes").unwrap();
    // A live writer: another run holds the lock on its partial file.
    let live = std::fs::File::open(&partial).unwrap();
    live.lock().unwrap();
    let err = backup::run_create_sealed(&f.config, &out, &seal).unwrap_err();
    assert!(err.contains("being written by another"), "{err}");
    assert_eq!(std::fs::read(&partial).unwrap(), b"another run's bytes");
    assert!(!out.exists());
    assert_eq!(
        names(&backup::staging_root(&f.config)),
        [".lock"],
        "staging removed"
    );
    // The writer stopped (its lock went with it): the next create replaces it.
    drop(live);
    backup::run_create_sealed(&f.config, &out, &seal).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(AGE_MAGIC));
    assert!(!partial.exists());
    // A link planted as the partial file: refused, its target untouched.
    let out2 = f.root.join("linked.tar.age");
    let target = f.root.join("elsewhere.txt");
    std::fs::write(&target, b"not ours").unwrap();
    std::os::unix::fs::symlink(&target, f.root.join("linked.tar.age.parcial")).unwrap();
    assert!(backup::run_create_sealed(&f.config, &out2, &seal).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"not ours");
    assert!(!out2.exists());
    // A hard link planted as the partial file: refused, the file untouched.
    let out3 = f.root.join("hard.tar.age");
    std::fs::hard_link(&target, f.root.join("hard.tar.age.parcial")).unwrap();
    let err = backup::run_create_sealed(&f.config, &out3, &seal).unwrap_err();
    assert!(err.contains("other links"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), b"not ours");
    assert!(!out3.exists());
}

/// `--check-config` refuses configured recipients that mix classes, which
/// no `create` could seal to.
#[test]
fn check_config_refuses_configured_recipients_of_two_classes() {
    let (_, pq) = keypair(Class::Pq);
    let (_, x) = keypair(Class::X25519);
    let (_, x2) = keypair(Class::X25519);
    let mixed = backup::BackupSettings {
        recipients: vec![x.clone(), pq],
    };
    let problems = mixed.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("one class"), "{problems:?}");
    let one_class = backup::BackupSettings {
        recipients: vec![x, x2],
    };
    assert!(one_class.problems().is_empty());
}
