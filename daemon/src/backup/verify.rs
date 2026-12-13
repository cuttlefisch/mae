//! `mae-daemon backup verify <dir>`: prove a restored backup is usable.
//!
//! Prints one `key=number` line per KB store (`kb.<name>=<nodes>`), one per
//! other database (`db.<file>=<rows in all its tables>`, every table compared
//! on its own) and
//! `identity=<0|1>`, the format a restore rehearsal reads. Exits non-zero if
//! anything disagrees with the manifest the archive carried. A count that
//! merely printed would let a truncated or corrupt store pass as long as it
//! was non-empty.
//!
//! Order matters: every file is hashed BEFORE any store is opened, because a
//! Cozo open rewrites the file header (it switches the database to WAL mode).
//! Nodes are counted on a scratch snapshot of each store for the same reason,
//! so `verify` leaves every file as it found it and can be run again, and
//! `install` (which verifies first) can follow it.

use std::collections::HashSet;
use std::path::Path;

use mae_mcp::identity::{Identity, PublicKey};

use super::create::count_nodes_unchanged;
use super::manifest::{self, Manifest, IDENTITY_DIR, MANIFEST_PATH};

/// What `verify` found: the lines to print and every disagreement.
#[derive(Debug, Default)]
pub(crate) struct Report {
    pub lines: Vec<String>,
    pub problems: Vec<String>,
}

pub(crate) fn verify(dir: &Path) -> Result<Report, String> {
    let bytes = std::fs::read(dir.join(MANIFEST_PATH)).map_err(|e| {
        format!(
            "{}: {e} (was this directory produced by `backup restore`?)",
            MANIFEST_PATH
        )
    })?;
    let m = Manifest::parse(&bytes)?;
    let mut report = Report::default();
    let mut bad = check_hashes(&m, dir, &mut report.problems);
    bad.extend(check_sqlite_integrity(&m, dir, &mut report.problems));
    for store in &m.stores {
        // A store that failed its hash or its integrity check is never opened:
        // its failure is already recorded, and opening a corrupt file proves
        // nothing and can abort the process (Cozo panics on some corrupt
        // pages, which a store's open-time schema checks can reach).
        if bad.contains(store.file.as_str()) {
            report.problems.push(format!(
                "{}: not opened (failed its hash or integrity check)",
                store.key
            ));
            continue;
        }
        match count_nodes_unchanged(&dir.join(&store.file)) {
            Ok(n) => {
                report.lines.push(format!("{}={n}", store.key));
                if n != store.nodes {
                    report.problems.push(format!(
                        "{}: {n} nodes restored, {} when backed up",
                        store.key, store.nodes
                    ));
                }
            }
            Err(e) => report.problems.push(format!("{}: {e}", store.key)),
        }
    }
    check_rows(&m, dir, &bad, &mut report);
    let identity = check_identity(&m, dir, &mut report.problems);
    report
        .lines
        .push(format!("identity={}", u8::from(identity)));
    Ok(report)
}

/// Every file's hash against the manifest; the paths that disagree.
fn check_hashes<'m>(m: &'m Manifest, dir: &Path, problems: &mut Vec<String>) -> HashSet<&'m str> {
    let mut bad = HashSet::new();
    for f in &m.files {
        match manifest::hash_file(&dir.join(&f.path)) {
            Ok((sha, bytes)) if sha == f.sha256 && bytes == f.bytes => continue,
            Ok(_) => problems.push(format!("{}: content differs from the manifest", f.path)),
            Err(e) => problems.push(format!("{}: {e}", f.path)),
        }
        bad.insert(f.path.as_str());
    }
    bad
}

/// Every table of every database the manifest counted, against its count.
/// A database that failed its hash or integrity check is not counted: its
/// failure is already recorded.
fn check_rows(m: &Manifest, dir: &Path, bad: &HashSet<&str>, report: &mut Report) {
    for db in &m.databases {
        if bad.contains(db.file.as_str()) {
            report.problems.push(format!(
                "{}: not counted (failed its hash or integrity check)",
                db.file
            ));
            continue;
        }
        let got = match super::rows::count_rows(&dir.join(&db.file)) {
            Ok(got) => got,
            Err(e) => {
                report.problems.push(format!("{}: {e}", db.file));
                continue;
            }
        };
        let total: u64 = got.values().sum();
        report
            .lines
            .push(format!("{}={total}", super::rows::db_key(&db.file)));
        for (table, rows) in &got {
            match db.tables.get(table) {
                Some(want) if want == rows => {}
                Some(want) => report.problems.push(format!(
                    "{} {table}: {rows} rows restored, {want} when backed up",
                    db.file
                )),
                None => report.problems.push(format!(
                    "{} {table}: a table the backup did not have",
                    db.file
                )),
            }
        }
        for table in db.tables.keys().filter(|t| !got.contains_key(*t)) {
            report.problems.push(format!(
                "{} {table}: in the backup, missing from the restore",
                db.file
            ));
        }
    }
}

/// `PRAGMA integrity_check` on every SQLite file, read-only; the paths that
/// fail it. The databases come from the manifest; the fixed paths after them
/// cover archives made before the manifest listed its databases.
fn check_sqlite_integrity<'m>(
    m: &'m Manifest,
    dir: &Path,
    problems: &mut Vec<String>,
) -> HashSet<&'m str> {
    let mut bad = HashSet::new();
    let mut sqlite_files: Vec<&str> = m
        .stores
        .iter()
        .map(|s| s.file.as_str())
        .chain(m.databases.iter().map(|d| d.file.as_str()))
        .chain(m.file("collab/state.db").map(|f| f.path.as_str()))
        .chain(
            m.file(&format!(
                "collab/{}",
                mae_daemon::identity_binding::BINDINGS_FILE
            ))
            .map(|f| f.path.as_str()),
        )
        .chain(
            m.file(&format!("collab/{}", mae_daemon::activity::DB_FILE))
                .map(|f| f.path.as_str()),
        )
        .chain(
            m.file(&format!("collab/{}", mae_daemon::directory::GRANTS_FILE))
                .map(|f| f.path.as_str()),
        )
        .chain(
            m.file(&super::blobs::db_archive_path())
                .map(|f| f.path.as_str()),
        )
        .collect();
    let mut once = HashSet::new();
    sqlite_files.retain(|p| once.insert(*p));
    for path in sqlite_files {
        if let Err(e) = integrity_ok(&dir.join(path)) {
            problems.push(format!("{path}: {e}"));
            bad.insert(path);
        }
    }
    bad
}

fn integrity_ok(path: &Path) -> Result<(), String> {
    let flags = sqlite::OpenFlags::new().with_read_only();
    let conn = sqlite::Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("PRAGMA integrity_check")
        .map_err(|e| e.to_string())?;
    let mut verdict = Vec::new();
    while let Ok(sqlite::State::Row) = stmt.next() {
        verdict.push(stmt.read::<String, _>(0).map_err(|e| e.to_string())?);
    }
    match verdict.as_slice() {
        [ok] if ok == "ok" => Ok(()),
        _ => Err(format!("integrity check failed: {}", verdict.join("; "))),
    }
}

/// The identity is present when the private key loads and, if the public key
/// file came along, the two belong together.
fn check_identity(m: &Manifest, dir: &Path, problems: &mut Vec<String>) -> bool {
    if !m.identity {
        return false;
    }
    let id_dir = dir.join(IDENTITY_DIR);
    let Some(id) = Identity::load_secret(&id_dir, "backup-verify") else {
        problems.push("identity: the private key does not load".into());
        return false;
    };
    let Ok(pub_line) = std::fs::read_to_string(id_dir.join("id_ed25519.pub")) else {
        return true;
    };
    match PublicKey::from_line(pub_line.trim()) {
        Some(pk) if pk.fingerprint() == id.fingerprint() => true,
        _ => {
            problems.push("identity: id_ed25519.pub does not match the private key".into());
            false
        }
    }
}
