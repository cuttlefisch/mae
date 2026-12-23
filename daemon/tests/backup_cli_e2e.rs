//! `mae-daemon backup …` through the real binary, as a restore rehearsal calls
//! it: separate processes for create, restore and verify, argv only, exit codes
//! and `key=number` stdout lines as the interface.
//!
//! Also guards the dispatch: an unrecognised subcommand falls through to
//! SERVING, so every form here must return on its own. A process still running
//! after the deadline is a failure, not a hang.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use mae_kb::{CozoKbStore, KbStore, Node, NodeKind};

/// Every path the daemon could touch, inside `dir`. TOML literal strings, so a
/// Windows path's backslashes need no escaping.
fn config(dir: &Path) -> PathBuf {
    let d = dir.display();
    let path = dir.join("daemon.toml");
    std::fs::write(
        &path,
        format!(
            "socket = '{d}/kb.sock'\ndata_dir = '{d}/data'\n\n[collab]\nenabled = false\n\n\
             [collab.storage]\ndata_dir = '{d}/collab'\n\n[collab.auth]\n\
             identity_dir = '{d}/identity'\nauthorized_keys = '{d}/identity/authorized_keys'\n\
             keystore = '{d}/identity/trusted_keys'\n"
        ),
    )
    .unwrap();
    path
}

/// Run `mae-daemon <args> --config <cfg>`, killing it if it has not exited in
/// time (which means it fell through to serving).
fn daemon(dir: &Path, cfg: &Path, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .args(args)
        .args(["--config", &cfg.display().to_string()])
        .env("HOME", dir)
        .env("XDG_RUNTIME_DIR", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("xdg-data"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!(
                "`mae-daemon {}` did not exit: it started serving",
                args.join(" ")
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

/// Two fresh post-quantum age identities written 0600 under `dir`: their
/// files and their public keys.
fn keys(dir: &Path) -> Vec<(PathBuf, String)> {
    use age::secrecy::ExposeSecret;
    use std::os::unix::fs::PermissionsExt;
    (0..2)
        .map(|i| {
            let id = age::pq::Identity::generate();
            let path = dir.join(format!("identity-{i}.txt"));
            std::fs::write(&path, format!("{}\n", id.to_string().expose_secret())).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            (path, id.to_public().to_string())
        })
        .collect()
}

/// `backup create <out>` sealed to `keys`.
fn create_args<'a>(keys: &'a [(PathBuf, String)], out: &'a str) -> Vec<&'a str> {
    let mut a = vec!["backup", "create"];
    for (_, r) in keys {
        a.extend(["--recipient", r.as_str()]);
    }
    a.push(out);
    a
}

/// A store under `dir`'s data directory holding `n` nodes of about 1 KiB.
fn store(dir: &Path, n: usize) -> CozoKbStore {
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let store = CozoKbStore::open_with_engine(dir.join("data/daemon-kb.cozo"), "sqlite").unwrap();
    for i in 0..n {
        let id = format!("e2e:{i}");
        store
            .insert_node(&Node::new(&id, &id, NodeKind::Note, "b".repeat(1024)))
            .unwrap();
    }
    store
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn create_restore_verify_through_the_binary_report_the_inserted_count() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path());
    let store = store(tmp.path(), 9);
    let keys = keys(tmp.path());

    // No recipient: still written, in clear, with a warning (warn-first).
    let plain = tmp.path().join("plain.tar");
    let unsealed = daemon(
        tmp.path(),
        &cfg,
        &["backup", "create", &plain.display().to_string()],
    );
    assert!(unsealed.status.success());
    let warned = String::from_utf8_lossy(&unsealed.stderr);
    assert!(warned.contains("WARNING: UNENCRYPTED BACKUP"), "{warned}");
    assert!(warned.contains("A later release refuses this"), "{warned}");

    let archive = tmp.path().join("copy.tar.age");
    let path = archive.display().to_string();
    let out = daemon(tmp.path(), &cfg, &create_args(&keys, &path));
    assert!(
        out.status.success(),
        "create: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    drop(store);

    let dir = tmp.path().join("ensayo");
    let out = daemon(
        tmp.path(),
        &cfg,
        &[
            "backup",
            "restore",
            "--identity",
            &keys[1].0.display().to_string(),
            &archive.display().to_string(),
            &dir.display().to_string(),
        ],
    );
    assert!(
        out.status.success(),
        "restore: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = daemon(
        tmp.path(),
        &cfg,
        &["backup", "verify", &dir.display().to_string()],
    );
    assert!(
        out.status.success(),
        "verify: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        ["kb.daemon=9", "db.state=0", "identity=0"],
        "no identity was configured"
    );

    installs_into_a_second_instance(&dir);
}

/// A create killed mid-write leaves only ciphertext on the output side, and
/// the plaintext it staged only in the data directory, where the next create
/// sweeps it.
#[test]
fn a_create_killed_mid_write_leaves_only_ciphertext_beside_the_output() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path());
    drop(store(tmp.path(), 300));
    let keys = keys(tmp.path());
    let outdir = tmp.path().join("media");
    std::fs::create_dir_all(&outdir).unwrap();
    let staging = tmp.path().join("data/.backup-staging");
    // Every entry but the staging root's own lock file.
    let entries = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .map(|r| {
                r.flatten()
                    .map(|e| e.path())
                    .filter(|p| !p.ends_with(".lock"))
                    .collect()
            })
            .unwrap_or_default()
    };
    for point in ["staged", "partial"] {
        let out = outdir.join(format!("{point}.age")).display().to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mae-daemon"));
        let crashed = cmd
            .args(create_args(&keys, &out))
            .args(["--config", &cfg.display().to_string()])
            .env("HOME", tmp.path())
            .env("MAE_DAEMON_TEST_CRASH_AT", point)
            .output()
            .unwrap();
        assert!(
            !crashed.status.success(),
            "{point}: the crash point was not reached"
        );
        let left = entries(&outdir);
        for f in &left {
            let bytes = std::fs::read(f).unwrap();
            assert!(f.to_string_lossy().ends_with(".parcial"), "{point}: {f:?}");
            assert!(
                bytes.starts_with(b"age-encryption.org/v1\n"),
                "{point}: {f:?}"
            );
            for marker in [
                &b"SQLite format 3"[..],
                b"manifest.json",
                b"bbbbbbbbbbbbbbbb",
            ] {
                assert!(
                    !bytes.windows(marker.len()).any(|w| w == marker),
                    "{point}: plaintext in {f:?}"
                );
            }
            if point == "partial" {
                assert!(bytes.len() > 65536, "{point}: a chunk was written");
            }
        }
        assert_eq!(
            left.len(),
            usize::from(point == "partial"),
            "{point}: {left:?}"
        );
        assert_eq!(entries(&staging).len(), 1, "{point}: its staging is left");
        // After a crash mid-write, a create to the SAME output succeeds: the
        // stopped run's partial file is replaced, and the operator is told.
        let next = match point {
            "partial" => out.clone(),
            _ => outdir
                .join(format!("{point}-next.age"))
                .display()
                .to_string(),
        };
        let ok = daemon(tmp.path(), &cfg, &create_args(&keys, &next));
        let err = String::from_utf8_lossy(&ok.stderr);
        assert!(ok.status.success(), "{err}");
        assert_eq!(
            err.contains("replacing an abandoned partial"),
            point == "partial",
            "{point}: {err}"
        );
        let done = std::fs::read(&next).unwrap();
        assert!(done.starts_with(b"age-encryption.org/v1\n"), "{point}");
        assert!(
            !Path::new(&format!("{next}.parcial")).exists(),
            "{point}: the partial file was renamed"
        );
        assert!(
            entries(&staging).is_empty(),
            "{point}: the next create swept it"
        );
        for f in entries(&outdir) {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[test]
fn every_malformed_backup_invocation_exits_without_serving() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path());
    for args in [
        vec!["backup"],
        vec!["backup", "create"],
        vec!["backup", "restore", "only-one-arg"],
        vec!["backup", "bogus", "x"],
    ] {
        let out = daemon(tmp.path(), &cfg, &args);
        assert_eq!(out.status.code(), Some(2), "{args:?} is a usage error");
    }
    let missing = tmp.path().join("nothing-here");
    let out = daemon(
        tmp.path(),
        &cfg,
        &["backup", "verify", &missing.display().to_string()],
    );
    assert_eq!(out.status.code(), Some(1), "verifying nothing fails");
    assert!(stdout(&out).is_empty(), "and prints no key=number line");
}

/// Install the verified restore `dir` into a second instance, as its operator
/// would after verify; then, as its daemon would on start, open its store.
fn installs_into_a_second_instance(dir: &Path) {
    let other = tempfile::tempdir().unwrap();
    let other_cfg = config(other.path());
    let out = daemon(
        other.path(),
        &other_cfg,
        &["backup", "install", &dir.display().to_string()],
    );
    assert!(
        out.status.success(),
        "install: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["kb.daemon=9", "db.state=0", "identity=0"],
        "the read-back from where it was installed"
    );
    let installed =
        CozoKbStore::open_with_engine(other.path().join("data/daemon-kb.cozo"), "sqlite").unwrap();
    assert_eq!(installed.list_ids(None).unwrap().len(), 9);
    drop(installed);

    // A second install refuses: its files are there now.
    let out = daemon(
        other.path(),
        &other_cfg,
        &["backup", "install", &dir.display().to_string()],
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "an install never overwrites without --replace"
    );
}

/// Every file under `dir`, relative, with its bytes, sorted.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let bytes = std::fs::read(&p).unwrap();
                out.push((p.strip_prefix(dir).unwrap().to_path_buf(), bytes));
            }
        }
    }
    out.sort();
    out
}

/// While a `backup install`'s marker is in the collab directory, every
/// subcommand that opens the collab store to write it exits 65, as serving
/// does, names the marker and changes nothing; `backup install` itself,
/// `doctor` (read-only) and `--check-config` are not refused by it. With the
/// marker gone, the same `restore` goes through.
#[test]
fn an_unfinished_install_refuses_every_subcommand_that_writes_the_store() {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    let tmp = tempfile::TempDir::new().unwrap();
    let dir = tmp.path();
    let cfg = config(dir);
    let collab = dir.join("collab");
    std::fs::create_dir_all(&collab).unwrap();
    let artifact = dir.join("kb-e.ckpt");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let backend = SqliteBackend::open(&collab.join("state.db")).unwrap();
        let store = DocStore::new(std::sync::Arc::new(backend), 500);
        let coll = mae_sync::kb::KbCollectionDoc::new("kb-e", "owner");
        let by = mae_daemon::doc_editors::Attribution::Principal("t");
        store
            .share_doc("kbc:kb-e", &coll.encode_state(), by)
            .await
            .unwrap();
        let bytes = mae_daemon::checkpoint::export_kb(&store, "kb-e")
            .await
            .unwrap();
        std::fs::write(&artifact, bytes).unwrap();
    });
    let marker = collab.join("backup-install-incomplete");
    std::fs::write(&marker, b"an earlier install\n").unwrap();
    let before = snapshot(&collab);
    let keys = keys(dir);
    let backup_out = dir.join("b.tar").display().to_string();
    let art = artifact.display().to_string();
    let ckpt = dir.join("out.ckpt").display().to_string();
    let export = dir.join("export").display().to_string();
    let refused: Vec<Vec<&str>> = vec![
        vec!["restore", &art],
        vec!["checkpoint", "kb-e", &ckpt],
        vec!["kb", "export", "--kb-id", "kb-e", "--out", &export],
        create_args(&keys, &backup_out),
    ];
    for args in &refused {
        let out = daemon(dir, &cfg, args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(65), "{args:?}: {stderr}");
        assert!(
            stderr.contains("backup-install-incomplete"),
            "{args:?}: {stderr}"
        );
        assert_eq!(
            snapshot(&collab),
            before,
            "{args:?} changed the collab directory"
        );
    }
    for path in [&ckpt, &export, &backup_out] {
        assert!(!Path::new(path).exists(), "{path} was written");
    }
    let nowhere = dir.join("nowhere").display().to_string();
    let allowed: [&[&str]; 3] = [
        &["backup", "install", &nowhere],
        &["doctor"],
        &["--check-config"],
    ];
    for args in allowed {
        let out = daemon(dir, &cfg, args);
        assert_ne!(
            out.status.code(),
            Some(65),
            "{args:?} is not refused by the marker"
        );
    }

    std::fs::remove_file(&marker).unwrap();
    let out = daemon(dir, &cfg, &["restore", &art]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
