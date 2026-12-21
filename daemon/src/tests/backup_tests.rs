//! `mae-daemon backup create|restore|verify`.
//!
//! The oracle is always what the fixture INSERTED, never the manifest's own
//! numbers: a backup that faithfully records a wrong count must still fail
//! here. Every archive a test tampers with is one this code produced, so the
//! refusals are tested against the real format rather than a hand-built one.

use super::isolated;
use crate::backup::{self, check_archive_path, store_key, Manifest, MANIFEST_PATH};
use crate::config::DaemonConfig;
use mae_kb::federation::KbRegistry;
use mae_kb::{CozoKbStore, KbStore, Node, NodeKind};
use mae_mcp::identity::Identity;
use std::path::{Path, PathBuf};

/// Insert `n` distinct nodes into `store`, ids prefixed so stores never share.
fn fill(store: &CozoKbStore, prefix: &str, n: usize) {
    for i in 0..n {
        let id = format!("{prefix}:{i}");
        store
            .insert_node(&Node::new(
                &id,
                format!("{prefix} {i}"),
                NodeKind::Note,
                "body",
            ))
            .unwrap();
    }
}

pub(super) struct Fixture {
    pub(super) _tmp: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) config: DaemonConfig,
    /// (expected key, inserted node count)
    pub(super) expected: Vec<(String, u64)>,
}

/// A daemon instance with: an unnamed main store, two registered KBs of
/// different sizes (one named with spaces and non-ASCII, so its key is
/// sanitised), one registered KB whose store is missing, a collab store, an
/// identity and an authorized_keys file.
pub(super) fn fixture() -> Fixture {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().to_path_buf();
    let config = isolated(&root);
    let data_dir = config.effective_data_dir();
    std::fs::create_dir_all(&data_dir).unwrap();

    let main = CozoKbStore::open_with_engine(data_dir.join("daemon-kb.cozo"), "sqlite").unwrap();
    fill(&main, "main", 7);
    let mut registry = KbRegistry::default();
    let mut expected = vec![("kb.daemon".to_string(), 7)];
    for (name, n) in [("ops", 3usize), ("Notas técnicas", 11)] {
        let uuid = registry
            .register_native(name.into(), &data_dir, None)
            .unwrap();
        let db = registry
            .instances
            .iter()
            .find(|i| i.uuid == uuid)
            .unwrap()
            .db_path
            .clone();
        let store = CozoKbStore::open_with_engine(&db, "sqlite").unwrap();
        fill(&store, name, n);
        expected.push((store_key(name), n as u64));
    }
    registry
        .register_native("gone".into(), &data_dir, None)
        .unwrap();
    registry.save(&data_dir).unwrap();

    let collab = config.collab_data_dir();
    std::fs::create_dir_all(&collab).unwrap();
    mae_daemon::storage::SqliteBackend::open_with_pool_size(&collab.join("state.db"), 1).unwrap();
    mae_daemon::directory::GrantStore::open(&collab.join(mae_daemon::directory::GRANTS_FILE))
        .unwrap();
    let paths = config.instance_paths();
    Identity::generate("fixture")
        .save(paths.identity_dir.as_ref().unwrap())
        .unwrap();
    let peer = Identity::generate("peer").public().to_line();
    std::fs::write(paths.authorized_keys.unwrap(), format!("{peer}\n")).unwrap();
    Fixture {
        _tmp: tmp,
        root,
        config,
        expected,
    }
}

pub(super) fn lines(dir: &Path) -> Vec<String> {
    let report = crate::backup::verify_report(dir).unwrap();
    assert!(
        report.problems.is_empty(),
        "verify found problems: {:?}",
        report.problems
    );
    report.lines
}

#[test]
fn a_backup_round_trips_every_store_with_the_counts_that_were_inserted() {
    let f = fixture();
    let archive = f.root.join("out/backup.tar");
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("restored");
    backup::run_restore(&archive, &dir).unwrap();

    let got = lines(&dir);
    for (key, n) in &f.expected {
        assert!(
            got.contains(&format!("{key}={n}")),
            "{key}={n} missing from {got:?}"
        );
    }
    assert!(got.contains(&"identity=1".to_string()), "{got:?}");
    assert_eq!(
        got.iter().filter(|l| l.starts_with("kb.")).count(),
        f.expected.len(),
        "no store beyond the fixture's: {got:?}"
    );
    // The collab store is counted by table too, so its restore is checked by
    // more than its hash.
    assert!(
        got.iter().any(|l| l.starts_with("db.state=")),
        "the collab store's tables are counted: {got:?}"
    );
    assert!(
        got.iter().any(|l| l.starts_with("kb.Notas_t")),
        "the non-ASCII name is sanitised"
    );
    for side in [
        "kb-registry.toml",
        "collab/state.db",
        "collab/directory-grants.db",
        "identity/authorized_keys",
    ] {
        assert!(dir.join(side).is_file(), "{side} was not restored");
    }
}

/// The daemon is running while the sidecar backs it up: writes still sitting in
/// an open store's WAL must be in the archive.
#[test]
fn a_backup_of_a_store_held_open_with_unflushed_writes_includes_them() {
    let f = fixture();
    let live = CozoKbStore::open_with_engine(
        f.config.effective_data_dir().join("daemon-kb.cozo"),
        "sqlite",
    )
    .unwrap();
    fill(&live, "late", 5);
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    drop(live);
    let dir = f.root.join("r");
    backup::run_restore(&archive, &dir).unwrap();
    assert!(
        lines(&dir).contains(&"kb.daemon=12".to_string()),
        "7 + 5 unflushed"
    );
}

/// A restored store whose bytes changed must fail verification, and so must a
/// count that disagrees with the manifest even when every hash matches.
#[test]
fn verify_fails_on_a_changed_file_and_on_a_count_the_manifest_disagrees_with() {
    let f = fixture();
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();

    let dir = f.root.join("hash");
    backup::run_restore(&archive, &dir).unwrap();
    let m = read_manifest(&dir);
    let store = dir.join(&m.stores[1].file);
    let mut bytes = std::fs::read(&store).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&store, bytes).unwrap();
    assert_ne!(backup::run_verify(&dir), 0, "a flipped byte must fail");
    // And the corrupt store is reported, never opened: whether an open of it
    // would panic depends on which page the flipped byte lands in, so the
    // exit code alone cannot show that verify kept its hands off it.
    let report = crate::backup::verify_report(&dir).unwrap();
    let key = &m.stores[1].key;
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.starts_with(key.as_str()) && p.contains("not opened")),
        "{:?}",
        report.problems
    );
    assert!(
        !report
            .lines
            .iter()
            .any(|l| l.starts_with(&format!("{key}="))),
        "a store that failed its hash gets no count: {:?}",
        report.lines
    );

    let dir = f.root.join("count");
    backup::run_restore(&archive, &dir).unwrap();
    let mut m = read_manifest(&dir);
    m.stores[0].nodes += 1;
    std::fs::write(dir.join(MANIFEST_PATH), serde_json::to_vec(&m).unwrap()).unwrap();
    let report = crate::backup::verify_report(&dir).unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("when backed up")),
        "{:?}",
        report.problems
    );
}

#[test]
fn an_identity_whose_public_key_belongs_to_someone_else_is_not_counted() {
    let f = fixture();
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("r");
    backup::run_restore(&archive, &dir).unwrap();
    let other = Identity::generate("other").public().to_line();
    std::fs::write(dir.join("identity/id_ed25519.pub"), format!("{other}\n")).unwrap();
    // Re-bless the hash so ONLY the key mismatch can fail this.
    rebless(&dir, "identity/id_ed25519.pub");
    let report = crate::backup::verify_report(&dir).unwrap();
    assert!(
        report.lines.contains(&"identity=0".to_string()),
        "{:?}",
        report.lines
    );
    assert!(!report.problems.is_empty());
}

#[test]
fn restore_refuses_a_directory_that_is_not_empty_and_leaves_it_untouched() {
    let f = fixture();
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("occupied");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("keep.txt"), "mine").unwrap();
    assert!(backup::run_restore(&archive, &dir).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.join("keep.txt")).unwrap(),
        "mine"
    );
}

#[test]
fn create_refuses_to_overwrite_and_leaves_nothing_behind_when_there_is_nothing_to_back_up() {
    let f = fixture();
    let archive = f.root.join("b.tar");
    std::fs::write(&archive, "an older backup").unwrap();
    assert!(backup::run_create(&f.config, &archive).is_err());
    assert_eq!(
        std::fs::read_to_string(&archive).unwrap(),
        "an older backup"
    );

    let empty = tempfile::TempDir::new().unwrap();
    let config = isolated(empty.path());
    let out = empty.path().join("none.tar");
    let err = backup::run_create(&config, &out).unwrap_err();
    assert!(err.contains("nothing"), "{err}");
    let left: Vec<_> = std::fs::read_dir(empty.path()).unwrap().collect();
    assert!(
        left.is_empty(),
        "no archive, .parcial or staging dir may remain: {left:?}"
    );
}

#[test]
fn archive_paths_that_could_escape_or_shadow_are_rejected() {
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "a/../../x",
        "..",
        "a\\b",
        "./a",
        MANIFEST_PATH,
    ] {
        assert!(check_archive_path(bad).is_err(), "{bad:?} must be rejected");
    }
    for good in [
        "stores/daemon-kb.cozo",
        "identity/id_ed25519",
        "kb-registry.toml",
    ] {
        assert!(check_archive_path(good).is_ok(), "{good:?} is a valid path");
    }
}

/// Tampered archives, each built by taking a REAL archive's entries and
/// changing one thing.
#[test]
fn restore_refuses_archives_that_are_not_exactly_what_their_manifest_lists() {
    let f = fixture();
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let entries = read_entries(&archive);

    let mut extra = entries.clone();
    extra.push(("stores/daemon-kb.cozo-wal".into(), b"stale wal".to_vec()));
    let mut missing = entries.clone();
    missing.pop();
    let mut twice = entries.clone();
    twice.push(entries[1].clone());
    let mut reordered = entries.clone();
    reordered.swap(0, 1);
    let mut traversal = entries.clone();
    traversal.push(("../outside".into(), b"x".to_vec()));
    let cases = [
        ("an unlisted -wal file", extra),
        ("a listed file missing", missing),
        ("a listed file twice", twice),
        ("the manifest not first", reordered),
        ("a path outside the directory", traversal),
    ];
    for (i, (what, list)) in cases.into_iter().enumerate() {
        let tar = f.root.join(format!("bad-{i}.tar"));
        write_raw(&tar, &list);
        let dir = f.root.join(format!("bad-{i}"));
        assert!(
            backup::run_restore(&tar, &dir).is_err(),
            "{what} must be refused"
        );
        assert!(
            !f.root.join("outside").exists(),
            "{what}: wrote outside the target"
        );
    }
    let tar = f.root.join("symlink.tar");
    write_with_symlink(&tar, &entries);
    let result = backup::run_restore(&tar, &f.root.join("sym"));
    assert!(result.is_err(), "a symlink must be refused: {result:?}");
}

#[cfg(unix)]
#[test]
fn the_archive_and_the_restored_private_key_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("r");
    backup::run_restore(&archive, &dir).unwrap();
    for p in [archive, dir.join("identity/id_ed25519")] {
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{} is {mode:o}", p.display());
    }
}

// --- helpers ------------------------------------------------------------------

fn read_manifest(dir: &Path) -> Manifest {
    Manifest::parse(&std::fs::read(dir.join(MANIFEST_PATH)).unwrap()).unwrap()
}

fn rebless(dir: &Path, path: &str) {
    let mut m = read_manifest(dir);
    let (sha, bytes) = crate::backup::hash_file(&dir.join(path)).unwrap();
    let f = m.files.iter_mut().find(|f| f.path == path).unwrap();
    f.sha256 = sha;
    f.bytes = bytes;
    std::fs::write(dir.join(MANIFEST_PATH), serde_json::to_vec(&m).unwrap()).unwrap();
}

fn read_entries(archive: &Path) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    let mut tar = tar::Archive::new(std::fs::File::open(archive).unwrap());
    tar.entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let path = String::from_utf8(e.path_bytes().to_vec()).unwrap();
            let mut buf = Vec::new();
            e.read_to_end(&mut buf).unwrap();
            (path, buf)
        })
        .collect()
}

/// Write entries with raw header names, so a `..` path is written as given
/// rather than refused by the tar crate's own path setter.
fn write_raw(path: &Path, entries: &[(String, Vec<u8>)]) {
    let mut b = tar::Builder::new(std::fs::File::create(path).unwrap());
    for (name, data) in entries {
        let mut h = tar::Header::new_old();
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        b.append(&h, data.as_slice()).unwrap();
    }
    b.finish().unwrap();
}

/// The real entries, with the second one replaced by a symlink of the same name.
fn write_with_symlink(path: &Path, entries: &[(String, Vec<u8>)]) {
    let mut b = tar::Builder::new(std::fs::File::create(path).unwrap());
    for (i, (name, data)) in entries.iter().enumerate() {
        let mut h = tar::Header::new_gnu();
        if i == 1 {
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            b.append_link(&mut h, name, "/etc/passwd").unwrap();
            continue;
        }
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, name, data.as_slice()).unwrap();
    }
    b.finish().unwrap();
}

/// ADR-115 D1: the attachment store is in the backup, its database snapshotted
/// and exactly the blob files that snapshot's rows name. A file no row names
/// (a crash between rename and row) and an upload in progress are not.
#[test]
fn a_backup_carries_every_rowed_blob_and_nothing_else_of_the_blob_store() {
    use mae_daemon::blob_store::{list_rows, BlobStore, MediaType, DB_FILE, DIR, TMP_DIR};
    let f = fixture();
    let root = f.config.instance_paths().collab_data_dir.join(DIR);
    let store = BlobStore::open(&root).unwrap();
    let put = |kb: &str, bytes: &[u8]| {
        let staged = store.stage(bytes).unwrap();
        store
            .commit(kb, staged, (MediaType::Other, None, None), None)
            .unwrap()
            .sha256
    };
    let blobs = [
        ("kb-a", put("kb-a", b"alpha bytes"), &b"alpha bytes"[..]),
        ("kb-b", put("kb-b", b"alpha bytes"), &b"alpha bytes"[..]),
        ("kb-a", put("kb-a", b"gamma bytes"), &b"gamma bytes"[..]),
    ];
    let orphan = store.blob_path("kb-a", &"ab".repeat(32));
    std::fs::create_dir_all(orphan.parent().unwrap()).unwrap();
    std::fs::write(&orphan, b"no row names me").unwrap();
    std::fs::write(root.join(TMP_DIR).join("in-progress"), b"partial").unwrap();

    // Taken with the store open, as from a running daemon.
    let archive = f.root.join("out/backup.tar");
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("restored");
    backup::run_restore(&archive, &dir).unwrap();
    lines(&dir);

    let restored = dir.join("collab").join(DIR);
    assert_eq!(list_rows(&restored.join(DB_FILE)).unwrap().len(), 3);
    for (kb, sha, bytes) in &blobs {
        let p = restored.join(kb).join(&sha[..2]).join(sha);
        assert_eq!(std::fs::read(&p).unwrap(), *bytes, "{kb}/{sha}");
    }
    let m = read_manifest(&dir);
    let blob_files: Vec<_> = m
        .files
        .iter()
        .filter(|e| e.path.starts_with("collab/blobs/") && !e.path.ends_with(DB_FILE))
        .collect();
    assert_eq!(blob_files.len(), 3, "rowed files only: {blob_files:?}");
    assert!(!restored.join(TMP_DIR).exists());
}

/// ADR-115 D1: a node names an attachment only after the attachment's row is
/// committed, so the blob database is snapshotted AFTER every database that
/// can name a blob (the collab store holds the node documents and their
/// attachment maps). Then every name in the archive's collab store has its
/// blob in the archive. Reordered, a node written between the two snapshots
/// would restore naming a blob the archive lacks, and nothing else would say
/// so: the manifest lists files in the order they were staged.
#[test]
fn the_blob_database_is_snapshotted_after_every_store_that_can_name_a_blob() {
    use mae_daemon::blob_store::{BlobStore, DB_FILE, DIR};
    let f = fixture();
    BlobStore::open(&f.config.instance_paths().collab_data_dir.join(DIR)).unwrap();
    let archive = f.root.join("out/backup.tar");
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("restored");
    backup::run_restore(&archive, &dir).unwrap();

    let m = read_manifest(&dir);
    let at = |path: &str| m.files.iter().position(|e| e.path == path);
    // The controls: each file the order is about is in the backup.
    let blobs = at(&format!("collab/{DIR}/{DB_FILE}")).expect("the blob database");
    let collab = at("collab/state.db").expect("the collab store");
    let stores: Vec<usize> = (0..m.files.len())
        .filter(|&i| m.files[i].path.starts_with("stores/"))
        .collect();
    assert_eq!(stores.len(), 3, "{:?}", m.files);
    assert!(
        collab < blobs,
        "collab store at {collab}, blob database at {blobs}"
    );
    assert!(
        stores.iter().all(|&i| i < blobs),
        "{stores:?} before {blobs}"
    );
}

/// A writer committing one row per transaction to `path` until told to stop,
/// with automatic checkpoints off: every commit stays in the WAL, as every
/// commit since the last automatic checkpoint does on a running daemon. The
/// last committed sequence number is published after each commit.
fn writer(
    path: PathBuf,
    committed: std::sync::Arc<std::sync::atomic::AtomicU64>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || {
        let conn = sqlite::Connection::open(&path).unwrap();
        conn.execute(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; \
             CREATE TABLE ev (seq INTEGER PRIMARY KEY, body TEXT NOT NULL)",
        )
        .unwrap();
        let mut seq = 0u64;
        while !stop.load(Ordering::SeqCst) {
            seq += 1;
            conn.execute(format!("INSERT INTO ev VALUES ({seq}, 'event {seq}')"))
                .unwrap();
            committed.store(seq, Ordering::SeqCst);
        }
    })
}

/// `(rows, max seq)` of the writer's table in the database at `path`.
fn ev_rows(path: &Path) -> (u64, u64) {
    let flags = sqlite::OpenFlags::new().with_read_only();
    let conn = sqlite::Connection::open_with_flags(path, flags).unwrap();
    let mut stmt = conn
        .prepare("SELECT count(*), coalesce(max(seq), 0) FROM ev")
        .unwrap();
    assert_eq!(stmt.next().unwrap(), sqlite::State::Row);
    (
        stmt.read::<i64, _>(0).unwrap() as u64,
        stmt.read::<i64, _>(1).unwrap() as u64,
    )
}

/// A backup taken while a writer is committing to the activity record keeps
/// every write committed before the backup began, as one consistent state
/// (rows 1..n, none missing), and `verify` reports that count. A plain file
/// copy fails this: the writes are in the WAL, which a copy of the database
/// file does not carry.
#[test]
fn a_backup_taken_during_writes_keeps_every_write_committed_before_it() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    let f = fixture();
    let path = f
        .config
        .collab_data_dir()
        .join(mae_daemon::activity::DB_FILE);
    let committed = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let w = writer(path.clone(), Arc::clone(&committed), Arc::clone(&stop));
    while committed.load(Ordering::SeqCst) < 500 {
        std::thread::yield_now();
    }
    let before = committed.load(Ordering::SeqCst);
    let archive = f.root.join("during.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let after = committed.load(Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    w.join().unwrap();
    assert!(
        after > before,
        "the writer was committing while the backup ran ({before} then {after})"
    );

    let dir = f.root.join("during");
    backup::run_restore(&archive, &dir).unwrap();
    let got = lines(&dir);
    let (rows, max) = ev_rows(&dir.join(format!("collab/{}", mae_daemon::activity::DB_FILE)));
    assert!(
        rows >= before,
        "every write committed before the backup began is restored: {rows} < {before}"
    );
    assert!(
        rows <= after,
        "nothing the writer never committed: {rows} > {after}"
    );
    assert_eq!(
        rows, max,
        "one consistent state: rows 1..{max}, none missing"
    );
    assert!(
        got.contains(&format!("db.activity={rows}")),
        "verify reports the restored count: {got:?}"
    );
}

/// A restored database whose rows changed fails verification even when its
/// hash is re-blessed, and so does one whose table count disagrees with the
/// manifest.
#[test]
fn verify_fails_on_a_row_count_the_manifest_disagrees_with() {
    let f = fixture();
    let path = f
        .config
        .collab_data_dir()
        .join(mae_daemon::activity::DB_FILE);
    let conn = sqlite::Connection::open(&path).unwrap();
    conn.execute("CREATE TABLE ev (seq INTEGER PRIMARY KEY); INSERT INTO ev VALUES (1), (2), (3)")
        .unwrap();
    drop(conn);
    let archive = f.root.join("b.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let file = format!("collab/{}", mae_daemon::activity::DB_FILE);

    let dir = f.root.join("rows");
    backup::run_restore(&archive, &dir).unwrap();
    assert!(lines(&dir).contains(&"db.activity=3".to_string()));
    let conn = sqlite::Connection::open(dir.join(&file)).unwrap();
    conn.execute("PRAGMA journal_mode=DELETE; DELETE FROM ev WHERE seq = 2")
        .unwrap();
    drop(conn);
    rebless(&dir, &file);
    let report = crate::backup::verify_report(&dir).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.contains("ev: 2 rows restored, 3 when backed up")),
        "{:?}",
        report.problems
    );
    assert_ne!(backup::run_verify(&dir), 0);

    let dir = f.root.join("manifest");
    backup::run_restore(&archive, &dir).unwrap();
    let mut m = read_manifest(&dir);
    let db = m.databases.iter_mut().find(|d| d.file == file).unwrap();
    db.tables.insert("gone".into(), 1);
    std::fs::write(dir.join(MANIFEST_PATH), serde_json::to_vec(&m).unwrap()).unwrap();
    let report = crate::backup::verify_report(&dir).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.contains("gone: in the backup, missing from the restore")),
        "{:?}",
        report.problems
    );
}

// ---- `backup install`: a verified restore put back where a config says ----

/// A fixture backed up and restored, and a second, empty instance (its own
/// root, so every path differs from the one backed up) to install into.
struct Install {
    f: Fixture,
    restored: PathBuf,
    target: DaemonConfig,
    _target_tmp: tempfile::TempDir,
}

fn install_fixture() -> Install {
    let f = fixture();
    let archive = f.root.join("i.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let restored = f.root.join("restored");
    backup::run_restore(&archive, &restored).unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    let target = isolated(tmp.path());
    Install {
        f,
        restored,
        target,
        _target_tmp: tmp,
    }
}

/// Every file under `dir`, relative, sorted: what an install left behind.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    out.sort();
    out
}

/// Files an install may leave in a target that refused: the store lock only.
fn written(config: &DaemonConfig) -> Vec<String> {
    let root = config.effective_data_dir();
    let mut all = tree(&root);
    let collab = config.collab_data_dir();
    if !collab.starts_with(&root) {
        all.extend(tree(&collab));
    }
    all.retain(|p| !p.ends_with(".lock"));
    all
}

#[test]
fn an_install_into_a_fresh_instance_brings_back_every_store_database_and_the_key() {
    let i = install_fixture();
    let done = backup::run_install(&i.target, &i.restored, false).unwrap();
    for (key, n) in &i.f.expected {
        assert!(
            done.lines.contains(&format!("{key}={n}")),
            "{key}={n} read back: {:?}",
            done.lines
        );
    }
    assert!(done.lines.contains(&"identity=1".to_string()));
    assert!(done.set_aside.is_empty());
    // Through the target's own registry, every KB opens at its new path with
    // the count that was inserted: what the daemon would open on start.
    let data_dir = i.target.effective_data_dir();
    let reg = KbRegistry::load(&data_dir);
    for (name, n) in [("ops", 3u64), ("Notas técnicas", 11)] {
        let row = reg.instances.iter().find(|r| r.name == name).unwrap();
        assert!(row.db_path.starts_with(&data_dir), "{:?}", row.db_path);
        assert_eq!(crate::backup::count_nodes_for_test(&row.db_path), n);
    }
    // The same identity, owner-only.
    let ids = |c: &DaemonConfig| c.instance_paths().identity_dir.unwrap();
    let before = Identity::load_secret(&ids(&i.f.config), "t").unwrap();
    let after = Identity::load_secret(&ids(&i.target), "t").unwrap();
    assert_eq!(before.fingerprint(), after.fingerprint());
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(ids(&i.target).join("id_ed25519"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "the key is owner-only: {mode:o}");
    assert!(i.target.collab_data_dir().join("state.db").is_file());
}

#[test]
fn an_install_refuses_while_the_store_is_locked_and_writes_nothing() {
    let i = install_fixture();
    let collab = i.target.collab_data_dir();
    std::fs::create_dir_all(&collab).unwrap();
    let held = mae_daemon::store_lock::StoreLock::acquire(&collab).unwrap();
    assert!(backup::run_install(&i.target, &i.restored, true).is_err());
    drop(held);
    assert_eq!(written(&i.target), Vec::<String>::new());
}

#[test]
fn an_install_refuses_a_restore_that_does_not_verify_and_writes_nothing() {
    let i = install_fixture();
    let m = read_manifest(&i.restored);
    let store = i.restored.join(&m.stores[0].file);
    let mut bytes = std::fs::read(&store).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&store, bytes).unwrap();
    let e = backup::run_install(&i.target, &i.restored, true).unwrap_err();
    assert!(e.contains("does not verify"), "{e}");
    assert_eq!(written(&i.target), Vec::<String>::new());
}

/// A file already at a target refuses the install; `--replace` moves it and
/// any WAL beside it aside, so a stale WAL is never replayed over the restore.
#[test]
fn existing_files_refuse_an_install_and_replace_sets_them_and_their_wal_aside() {
    let i = install_fixture();
    let data_dir = i.target.effective_data_dir();
    std::fs::create_dir_all(&data_dir).unwrap();
    let main = data_dir.join("daemon-kb.cozo");
    let wal = data_dir.join("daemon-kb.cozo-wal");
    std::fs::write(&main, b"the old store").unwrap();
    std::fs::write(&wal, b"a stale wal").unwrap();

    let e = backup::run_install(&i.target, &i.restored, false).unwrap_err();
    assert!(e.contains("daemon-kb.cozo-wal"), "both are named: {e}");
    assert_eq!(std::fs::read(&main).unwrap(), b"the old store");
    assert_eq!(written(&i.target).len(), 2, "nothing else was written");

    let done = backup::run_install(&i.target, &i.restored, true).unwrap();
    assert!(
        done.lines.contains(&"kb.daemon=7".to_string()),
        "{:?}",
        done.lines
    );
    assert!(!wal.exists(), "no stale WAL beside the restored store");
    let aside: Vec<Vec<u8>> = done
        .set_aside
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    assert!(
        aside.contains(&b"the old store".to_vec()),
        "{:?}",
        done.set_aside
    );
    assert!(
        aside.contains(&b"a stale wal".to_vec()),
        "{:?}",
        done.set_aside
    );
}

/// A failure part way undoes everything: files installed are removed and
/// files set aside are moved back.
#[test]
fn a_failed_install_undoes_every_file_it_wrote_and_moved() {
    let mut i = install_fixture();
    // An identity directory of its own (the test config shares the collab
    // directory), so blocking it fails the install after the stores, the
    // registry and the collab databases are in place.
    let ids = i.target.effective_data_dir().parent().unwrap().join("ids");
    i.target.collab.auth.identity_dir = Some(ids.to_string_lossy().into_owned());
    let data_dir = i.target.effective_data_dir();
    std::fs::create_dir_all(&data_dir).unwrap();
    let main = data_dir.join("daemon-kb.cozo");
    std::fs::write(&main, b"the old store").unwrap();
    // The identity files come after the stores and the registry: a file where
    // their directory must be makes the install fail part way.
    let id_dir = i.target.instance_paths().identity_dir.unwrap();
    std::fs::create_dir_all(id_dir.parent().unwrap()).unwrap();
    std::fs::write(&id_dir, b"not a directory").unwrap();
    let before = written(&i.target);

    let e = backup::run_install(&i.target, &i.restored, true).unwrap_err();
    assert!(e.contains("every change was undone"), "{e}");
    assert!(!e.contains("except"), "{e}");
    assert_eq!(std::fs::read(&main).unwrap(), b"the old store");
    assert_eq!(written(&i.target), before, "nothing installed is left");
}

/// `verify` leaves the directory it checks byte for byte as it was, so it
/// can be run again, and `install` (which verifies first) can follow it.
#[test]
fn verify_leaves_every_file_it_checks_unchanged() {
    let f = fixture();
    let archive = f.root.join("v.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let dir = f.root.join("v");
    backup::run_restore(&archive, &dir).unwrap();
    let hashes = |dir: &Path| -> Vec<(String, String)> {
        tree(dir)
            .into_iter()
            .map(|p| {
                let (sha, _) = crate::backup::hash_file(&dir.join(&p)).unwrap();
                (p, sha)
            })
            .collect()
    };
    let before = hashes(&dir);
    let first = lines(&dir);
    assert_eq!(hashes(&dir), before, "the first verify changed nothing");
    assert_eq!(lines(&dir), first, "and a second one passes the same");
}

/// Every registry row is placed in this instance's data directory, including
/// a KB whose store the backup did not have: a row left pointing at the
/// backed-up host's path would have this daemon open that host's store.
#[test]
fn an_install_points_every_registry_row_into_its_own_data_dir() {
    let i = install_fixture();
    let data_dir = i.target.effective_data_dir();
    // A stale store where the storeless KB's row will point: refused, then
    // set aside, never opened under the restored registry.
    std::fs::create_dir_all(&data_dir).unwrap();
    let archived = KbRegistry::load(&i.f.config.effective_data_dir());
    let gone = archived
        .instances
        .iter()
        .find(|r| r.name == "gone")
        .unwrap();
    let stale = data_dir.join(gone.db_path.file_name().unwrap());
    std::fs::write(&stale, b"some other store").unwrap();
    let e = backup::run_install(&i.target, &i.restored, false).unwrap_err();
    assert!(e.contains(&stale.display().to_string()), "{e}");

    let done = backup::run_install(&i.target, &i.restored, true).unwrap();
    assert!(!stale.exists(), "the stale store was set aside");
    assert_eq!(done.set_aside.len(), 1, "{:?}", done.set_aside);
    let reg = KbRegistry::load(&data_dir);
    assert_eq!(reg.instances.len(), archived.instances.len());
    for row in &reg.instances {
        assert_eq!(
            row.db_path.parent(),
            Some(data_dir.as_path()),
            "{}",
            row.name
        );
    }
}

/// A second `--replace` never renames over the first one's set-aside files,
/// which hold the originals.
#[test]
fn a_second_replace_keeps_the_first_ones_originals() {
    let i = install_fixture();
    let data_dir = i.target.effective_data_dir();
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("daemon-kb.cozo"), b"the old store").unwrap();
    let first = backup::run_install(&i.target, &i.restored, true).unwrap();
    let second = backup::run_install(&i.target, &i.restored, true).unwrap();
    let mut all: Vec<&PathBuf> = first.set_aside.iter().chain(&second.set_aside).collect();
    let n = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), n, "every set-aside name is its own");
    assert!(
        all.iter()
            .any(|p| std::fs::read(p).ok().as_deref() == Some(b"the old store".as_slice())),
        "the original is still kept: {all:?}"
    );
}

/// Only "no socket" and "nobody listening" mean no daemon. A listener, or a
/// socket this user cannot open, refuses the install.
#[test]
fn an_install_refuses_when_it_cannot_rule_out_a_daemon_on_the_socket() {
    use std::os::unix::fs::PermissionsExt;
    let i = install_fixture();
    let socket = i.target.instance_paths().socket;
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let e = backup::run_install(&i.target, &i.restored, true).unwrap_err();
    assert!(e.contains("a daemon is answering"), "{e}");
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).unwrap();
    let e = backup::run_install(&i.target, &i.restored, true).unwrap_err();
    assert!(e.contains("cannot tell whether a daemon"), "{e}");
    drop(listener);
    assert_eq!(written(&i.target), Vec::<String>::new());
}

/// A file a killed install left half written is its own and is replaced.
#[test]
fn an_install_replaces_a_restoring_file_a_killed_one_left() {
    let i = install_fixture();
    let data_dir = i.target.effective_data_dir();
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("daemon-kb.cozo.restoring"), b"half").unwrap();
    let done = backup::run_install(&i.target, &i.restored, false).unwrap();
    assert!(
        done.lines.contains(&"kb.daemon=7".to_string()),
        "{:?}",
        done.lines
    );
    assert!(!data_dir.join("daemon-kb.cozo.restoring").exists());
}

/// Shapes `create` never writes, refused before anything is written: a
/// sidecar or temporary name, two files at one target, two stores for one KB,
/// a database outside collab/.
#[test]
fn an_install_plan_refuses_archive_shapes_create_never_writes() {
    let i = install_fixture();
    let base = read_manifest(&i.restored);
    let refused = |edit: &dyn Fn(&mut crate::backup::Manifest), want: &str| {
        let mut m = base.clone();
        edit(&mut m);
        let e = crate::backup::install_plan(&i.target, &i.restored, &m)
            .err()
            .unwrap_or_else(|| panic!("planned, wanted a refusal naming {want}"));
        assert!(e.contains(want), "{e}");
    };
    let file = |m: &crate::backup::Manifest, p: &str| {
        let mut f = m.files[0].clone();
        f.path = p.into();
        f
    };
    for name in [
        "collab/state.db-wal",
        "collab/x.restoring",
        "collab/y.pre-restore-1",
    ] {
        refused(&|m| m.files.push(file(m, name)), name);
    }
    refused(
        &|m| {
            let mut s = m.stores[1].clone();
            s.file = format!("stores/other/{}", s.file.trim_start_matches("stores/"));
            m.files.push(file(m, &s.file));
            s.uuid = None;
            m.stores.push(s);
        },
        "two files would be installed",
    );
    refused(
        &|m| {
            let mut s = m.stores.iter().find(|s| s.uuid.is_some()).unwrap().clone();
            s.file = "stores/again.sqlite".into();
            m.files.push(file(m, &s.file));
            m.stores.push(s);
        },
        "two stores name KB",
    );
    refused(
        &|m| {
            let mut d = m.databases[0].clone();
            d.file = "kb-registry.toml".into();
            m.databases.push(d);
        },
        "a database outside collab/",
    );
}

/// The set-aside name is never one that exists, whatever the clock says: two
/// `--replace` runs in one second must not rename over the first one's
/// originals. Decided here at a fixed stamp, never by how fast a run was.
#[test]
fn a_set_aside_name_is_never_one_that_exists() {
    let tmp = tempfile::TempDir::new().unwrap();
    let file = tmp.path().join("daemon-kb.cozo");
    let first = crate::backup::install_aside_name(&file, 1_700_000_000);
    std::fs::write(&first, b"the originals").unwrap();
    let second = crate::backup::install_aside_name(&file, 1_700_000_000);
    assert_ne!(second, first);
    std::fs::write(&second, b"the first install").unwrap();
    let third = crate::backup::install_aside_name(&file, 1_700_000_000);
    assert!(third != first && third != second, "{third:?}");
    assert!(third.symlink_metadata().is_err(), "a free name");
}

/// `backup install` gives every KB in the installed collab store a new
/// incarnation: one that had none gets a non-zero one, one that had one gets
/// a different one, each logged as the install's, read back through the
/// store as a daemon starting on it would.
#[test]
fn an_install_gives_every_kb_in_the_collab_store_a_new_incarnation() {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    use std::sync::Arc;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let open = |db: &Path| DocStore::new(Arc::new(SqliteBackend::open(db).unwrap()), 500);
    let f = fixture();
    let kbs = ["kb-x", "kb-y", "kb-z"];
    let before_y = rt.block_on(async {
        let store = open(&f.config.collab_data_dir().join("state.db"));
        for kb in kbs {
            let coll = mae_sync::kb::KbCollectionDoc::new(kb, "owner");
            let by = mae_daemon::doc_editors::Attribution::Principal("t");
            store
                .share_doc(&format!("kbc:{kb}"), &coll.encode_state(), by)
                .await
                .unwrap();
        }
        store
            .rotate_kb_incarnation("kb-y", "t", "earlier")
            .await
            .unwrap()
    });
    let archive = f.root.join("inc.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let restored = f.root.join("inc-restored");
    backup::run_restore(&archive, &restored).unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    let target = isolated(tmp.path());
    backup::run_install(&target, &restored, false).unwrap();

    rt.block_on(async {
        let store = open(&target.collab_data_dir().join("state.db"));
        for kb in kbs {
            let now = store.kb_incarnation(kb).await.unwrap();
            assert_ne!(now, 0, "{kb}");
            let log = store.kb_incarnation_log(kb).await.unwrap();
            let last = log.last().unwrap();
            assert_eq!(
                (last.incarnation, last.reason.as_str()),
                (now, "backup install")
            );
        }
        assert_ne!(store.kb_incarnation("kb-y").await.unwrap(), before_y);
    });
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Share each KB in `config`'s collab store, over its transport policy.
fn share_in_collab(config: &DaemonConfig, kbs: &[(&str, mae_sync::kb::TransportPolicy)]) {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    let db = config.collab_data_dir().join("state.db");
    runtime().block_on(async {
        let store = DocStore::new(std::sync::Arc::new(SqliteBackend::open(&db).unwrap()), 500);
        for (kb, policy) in kbs {
            let mut coll = mae_sync::kb::KbCollectionDoc::new(kb, "owner");
            coll.set_transport_policy(*policy);
            let by = mae_daemon::doc_editors::Attribution::Principal("t");
            store
                .share_doc(&format!("kbc:{kb}"), &coll.encode_state(), by)
                .await
                .unwrap();
        }
    });
}

fn incarnation(config: &DaemonConfig, kb: &str) -> u64 {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    let db = config.collab_data_dir().join("state.db");
    runtime().block_on(async {
        let store = DocStore::new(std::sync::Arc::new(SqliteBackend::open(&db).unwrap()), 500);
        store.kb_incarnation(kb).await.unwrap()
    })
}

/// A backup holding a KB that its transport policy exposes over the P2P
/// mesh installs only with `--accept-mesh-split`: without it the refusal
/// names that KB (and not the hub-only one) and the flag, and nothing is
/// written. With it the install completes and every KB, that one included,
/// has a new incarnation.
#[test]
fn a_backup_holding_a_mesh_shared_kb_installs_only_with_accept_mesh_split() {
    use mae_sync::kb::TransportPolicy;
    for policy in [TransportPolicy::P2p, TransportPolicy::Both] {
        let f = fixture();
        share_in_collab(
            &f.config,
            &[("kb-hub", TransportPolicy::Hub), ("kb-mesh", policy)],
        );
        let archive = f.root.join("mesh.tar");
        backup::run_create(&f.config, &archive).unwrap();
        let restored = f.root.join("mesh-restored");
        backup::run_restore(&archive, &restored).unwrap();
        let tmp = tempfile::TempDir::new().unwrap();
        let target = isolated(tmp.path());

        let e = backup::run_install(&target, &restored, false).unwrap_err();
        assert!(
            e.contains("kb-mesh") && e.contains("--accept-mesh-split"),
            "{e}"
        );
        assert!(!e.contains("kb-hub"), "{e}");
        assert_eq!(
            written(&target),
            Vec::<String>::new(),
            "{}",
            policy.as_str()
        );

        let opts = backup::InstallOptions {
            accept_mesh_split: true,
            ..Default::default()
        };
        backup::run_install_with(&target, &restored, opts).unwrap();
        for kb in ["kb-hub", "kb-mesh"] {
            assert_ne!(incarnation(&target, kb), 0, "{kb}");
        }
    }
}

/// An install keeps its marker beside `state.db` until every KB has its new
/// incarnation. Stopped after the files are installed (as a crash would),
/// the marker stays and the daemon refuses to start, saying to run the
/// install again; run again, the install completes, removes the marker, and
/// the daemon may start.
#[test]
fn an_install_stopped_after_the_files_leaves_its_marker_and_the_daemon_refuses_to_start() {
    let i = install_fixture();
    let marker = i.target.collab_data_dir().join(backup::INSTALL_MARKER);
    let opts = backup::InstallOptions {
        stop_after_files: true,
        ..Default::default()
    };
    let e = backup::run_install_with(&i.target, &i.restored, opts).unwrap_err();
    assert!(marker.is_file(), "the marker stays: {e}");
    let refused = backup::refuse_start_after_incomplete_install(&i.target).unwrap_err();
    assert!(
        refused.contains("backup install") && refused.contains("--replace"),
        "{refused}"
    );

    backup::run_install(&i.target, &i.restored, true).unwrap();
    assert!(!marker.exists(), "a completed install removes it");
    backup::refuse_start_after_incomplete_install(&i.target).unwrap();
}

/// A completed install leaves no marker, and the daemon may start on it.
#[test]
fn a_completed_install_leaves_no_marker() {
    let i = install_fixture();
    backup::refuse_start_after_incomplete_install(&i.target).unwrap();
    backup::run_install(&i.target, &i.restored, false).unwrap();
    let marker = i.target.collab_data_dir().join(backup::INSTALL_MARKER);
    assert!(!marker.exists());
    backup::refuse_start_after_incomplete_install(&i.target).unwrap();
}

/// A marker in the collab directory refuses startup, whatever it holds, and
/// the refusal names it.
#[test]
fn a_marker_in_the_collab_directory_refuses_startup() {
    let tmp = tempfile::TempDir::new().unwrap();
    let config = isolated(tmp.path());
    let collab = config.collab_data_dir();
    std::fs::create_dir_all(&collab).unwrap();
    backup::refuse_start_after_incomplete_install(&config).unwrap();
    let marker = collab.join(backup::INSTALL_MARKER);
    std::fs::write(&marker, b"").unwrap();
    let e = backup::refuse_start_after_incomplete_install(&config).unwrap_err();
    assert!(e.contains(&marker.display().to_string()), "{e}");
}

/// An install that finds the marker of an earlier one that did not finish
/// keeps it unless it completes itself. The earlier install stopped after
/// its files; a second, with `--replace`, fails during its copy and undoes
/// everything, which puts the earlier one's files back. Those KBs still lack
/// their new incarnation, so the marker stays and the daemon refuses to
/// start. A third install that completes removes it.
#[test]
fn a_failed_install_over_an_unfinished_one_keeps_the_marker() {
    let i = install_fixture();
    let marker = i.target.collab_data_dir().join(backup::INSTALL_MARKER);
    let stop = backup::InstallOptions {
        stop_after_files: true,
        ..Default::default()
    };
    backup::run_install_with(&i.target, &i.restored, stop).unwrap_err();
    assert!(marker.is_file(), "precondition: the first install left it");

    let fail = backup::InstallOptions {
        replace: true,
        fail_in_apply: true,
        ..Default::default()
    };
    let e = backup::run_install_with(&i.target, &i.restored, fail).unwrap_err();
    assert!(e.contains("every change was undone"), "{e}");
    assert!(!e.contains("except"), "a complete undo: {e}");
    assert!(marker.is_file(), "the earlier install's marker stays: {e}");
    let refused = backup::refuse_start_after_incomplete_install(&i.target).unwrap_err();
    assert!(refused.contains("--replace"), "{refused}");

    backup::run_install(&i.target, &i.restored, true).unwrap();
    assert!(!marker.exists(), "a completed install removes it");
    backup::refuse_start_after_incomplete_install(&i.target).unwrap();
}

/// The checkpoint of `kb` in `config`'s collab store, written to a file.
fn checkpoint_file(config: &DaemonConfig, kb: &str, out: &Path) {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    let db = config.collab_data_dir().join("state.db");
    let bytes = runtime().block_on(async {
        let store = DocStore::new(std::sync::Arc::new(SqliteBackend::open(&db).unwrap()), 500);
        mae_daemon::checkpoint::export_kb(&store, kb).await.unwrap()
    });
    std::fs::write(out, bytes).unwrap();
}

/// Every file under `dir` with its bytes.
fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
    tree(dir)
        .into_iter()
        .map(|p| {
            let bytes = std::fs::read(dir.join(&p)).unwrap();
            (p, bytes)
        })
        .collect()
}

/// While an install's marker is in the collab directory, `restore` (the
/// function its dispatch calls) refuses before it opens the store, saying
/// why, and changes nothing: no file in the collab directory, and not the
/// KB's incarnation. Without the marker the same restore goes through.
#[test]
fn restore_refuses_while_an_install_is_unfinished_and_changes_nothing() {
    use mae_sync::kb::TransportPolicy;
    let tmp = tempfile::TempDir::new().unwrap();
    let config = isolated(tmp.path());
    std::fs::create_dir_all(config.collab_data_dir()).unwrap();
    share_in_collab(&config, &[("kb-r", TransportPolicy::Hub)]);
    let artifact = tmp.path().join("kb-r.ckpt");
    checkpoint_file(&config, "kb-r", &artifact);
    let collab = config.collab_data_dir();
    let marker = collab.join(backup::INSTALL_MARKER);
    std::fs::write(&marker, b"an earlier install").unwrap();
    let before = contents(&collab);

    let args = [artifact.display().to_string()];
    let code = runtime().block_on(crate::checkpoint_cli::run_restore(&config, &args));
    assert_ne!(code, 0);
    assert_eq!(contents(&collab), before, "nothing changed");
    assert_eq!(incarnation(&config, "kb-r"), 0);

    std::fs::remove_file(&marker).unwrap();
    let code = runtime().block_on(crate::checkpoint_cli::run_restore(&config, &args));
    assert_eq!(code, 0, "the same restore, with no marker");
    assert_ne!(incarnation(&config, "kb-r"), 0);
}

/// Store `value` as `kb`'s transport policy, whatever it is, as a newer or
/// damaged writer might have.
fn set_raw_policy(config: &DaemonConfig, kb: &str, value: &str) {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    use mae_sync::yrs::{Map, ReadTxn, Transact};
    let db = config.collab_data_dir().join("state.db");
    runtime().block_on(async {
        let store = DocStore::new(std::sync::Arc::new(SqliteBackend::open(&db).unwrap()), 500);
        let name = format!("kbc:{kb}");
        let state = store.encode_state(&name).await.unwrap();
        let coll = mae_sync::kb::KbCollectionDoc::from_bytes(&state).unwrap();
        let sv = coll.doc().transact().state_vector();
        let map = coll.doc().get_or_insert_map("collection");
        map.insert(&mut coll.doc().transact_mut(), "transport_policy", value);
        let update = coll.doc().transact().encode_diff_v1(&sv);
        let by = mae_daemon::doc_editors::Attribution::Principal("t");
        store.apply_update(&name, &update, None, by).await.unwrap();
    });
}

/// Compact `kb`'s collection into a snapshot, which trims its WAL, then
/// change the snapshot's recorded hash so it no longer matches its bytes.
fn unverifiable_collection(config: &DaemonConfig, kb: &str) {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::{SqliteBackend, StorageBackend};
    let db = config.collab_data_dir().join("state.db");
    let name = format!("kbc:{kb}");
    runtime().block_on(async {
        let backend = std::sync::Arc::new(SqliteBackend::open(&db).unwrap());
        let store = DocStore::new(backend.clone(), 500);
        let state = store.encode_state(&name).await.unwrap();
        let upto = backend.wal_high_water(&name).await.unwrap();
        backend.compact(&name, &state, upto).await.unwrap();
    });
    let conn = sqlite::open(&db).unwrap();
    let mut stmt = conn
        .prepare("UPDATE snapshots SET hash = ?1 WHERE doc_name = ?2")
        .unwrap();
    stmt.bind((1, "00".repeat(32).as_str())).unwrap();
    stmt.bind((2, name.as_str())).unwrap();
    while stmt.next().unwrap() != sqlite::State::Done {}
    let mut left = conn
        .prepare("SELECT count(*) FROM wal WHERE doc_name = ?1")
        .unwrap();
    left.bind((1, name.as_str())).unwrap();
    left.next().unwrap();
    assert_eq!(
        left.read::<i64, _>(0).unwrap(),
        0,
        "precondition: no WAL left"
    );
}

/// Install a backup whose collab store holds `kb-hub` (hub only) and
/// `kb-odd` (p2p, then `damage`d): refused, naming `kb-odd` and not
/// `kb-hub`, with nothing written; with `--accept-mesh-split`, installed.
fn refused_unless_split_accepted(damage: fn(&DaemonConfig, &str)) {
    use mae_sync::kb::TransportPolicy;
    let f = fixture();
    share_in_collab(
        &f.config,
        &[
            ("kb-hub", TransportPolicy::Hub),
            ("kb-odd", TransportPolicy::P2p),
        ],
    );
    damage(&f.config, "kb-odd");
    let archive = f.root.join("odd.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let restored = f.root.join("odd-restored");
    backup::run_restore(&archive, &restored).unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    let target = isolated(tmp.path());

    let e = backup::run_install(&target, &restored, false).unwrap_err();
    assert!(
        e.contains("kb-odd") && e.contains("--accept-mesh-split"),
        "{e}"
    );
    assert!(!e.contains("kb-hub"), "{e}");
    assert_eq!(written(&target), Vec::<String>::new());

    let opts = backup::InstallOptions {
        accept_mesh_split: true,
        ..Default::default()
    };
    backup::run_install_with(&target, &restored, opts).unwrap();
    assert_ne!(incarnation(&target, "kb-hub"), 0);
}

/// A transport policy no version of this daemon writes may expose the KB
/// over the mesh: the install refuses it as it refuses a mesh-shared KB.
#[test]
fn a_backup_with_an_unknown_transport_policy_installs_only_with_accept_mesh_split() {
    refused_unless_split_accepted(|c, kb| set_raw_policy(c, kb, "mesh-v2"));
}

/// A collection whose only snapshot does not match its recorded hash, with
/// no WAL after it, cannot be shown off the mesh: refused the same way.
#[test]
fn a_backup_with_an_unverifiable_collection_installs_only_with_accept_mesh_split() {
    refused_unless_split_accepted(unverifiable_collection);
}

/// A collection that never states a transport policy is exposed over the hub
/// only (`TransportPolicy`'s documented default), so its backup installs.
#[test]
fn a_backup_whose_kb_states_no_policy_installs_as_hub_only() {
    use mae_daemon::doc_store::DocStore;
    use mae_daemon::storage::SqliteBackend;
    let f = fixture();
    let db = f.config.collab_data_dir().join("state.db");
    runtime().block_on(async {
        let store = DocStore::new(std::sync::Arc::new(SqliteBackend::open(&db).unwrap()), 500);
        let coll = mae_sync::kb::KbCollectionDoc::new("kb-plain", "owner");
        assert_eq!(coll.transport_policy_raw(), None, "precondition");
        let by = mae_daemon::doc_editors::Attribution::Principal("t");
        store
            .share_doc("kbc:kb-plain", &coll.encode_state(), by)
            .await
            .unwrap();
    });
    let archive = f.root.join("plain.tar");
    backup::run_create(&f.config, &archive).unwrap();
    let restored = f.root.join("plain-restored");
    backup::run_restore(&archive, &restored).unwrap();
    let tmp = tempfile::TempDir::new().unwrap();
    let target = isolated(tmp.path());
    backup::run_install(&target, &restored, false).unwrap();
    assert_ne!(incarnation(&target, "kb-plain"), 0);
}
