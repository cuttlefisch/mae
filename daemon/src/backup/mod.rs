//! `mae-daemon backup create|restore|verify`: whole-instance backup.
//!
//! One archive holds every KB store, the collab store, the KB registry and the
//! identity, plus a manifest with each file's hash and each store's node count.
//! `restore` extracts it into an empty directory; `verify` proves what was
//! restored matches the manifest and prints `key=number` lines.
//!
//! Distinct from `checkpoint`/`restore` (ADR-032), which export and replay ONE
//! KB's CRDT documents, and from `mae_kb::backup`'s per-KB slug layout. This
//! reuses that module's WAL-safe `snapshot` rather than adding a third way to
//! copy a store.
//!
//! Encryption (age): `create` seals the archive to the age X25519 recipients
//! named by `--recipient`, `--recipients-file` and `[backup] recipients`, at
//! least two unless `--single-recipient`. With none named it still writes a
//! plaintext archive, as before, warning on every run and recording it in the
//! manifest (docs/DECISIONS_FOR_REVIEW.md §16: warn first; when it starts to
//! refuse is open). `--unencrypted` makes plaintext a stated choice.
//! `restore` opens a sealed archive with `--identity <file>` (or `-` for
//! stdin). See `crypt.rs`.
//!
//! @ai-caution: [secrets] The archive contains the daemon's private identity
//! key and every store. Plaintext never leaves the data directory: staging is
//! a 0700 directory under it, on the stores' own filesystem and owner, and
//! the output (`<out>.parcial`, renamed when complete) is age ciphertext from
//! its first byte. Staging is removed on every exit path, and a staging
//! directory a crash left behind is swept by the next `create` and at daemon
//! start. Do not stage beside the output: that is the backup's medium, often
//! removable or off-host.

mod archive;
mod blobs;
mod create;
mod crypt;
mod install;
mod manifest;
mod rows;
mod verify;

#[cfg(test)]
pub(crate) use archive::extract_from;
#[cfg(test)]
pub(crate) use crypt::{load_identities, parse_recipient, Class, Recipient, AGE_MAGIC};
#[cfg(test)]
pub(crate) use manifest::{check_archive_path, hash_file, store_key, Manifest, MANIFEST_PATH};

/// The verification result itself, for tests that assert on its parts.
#[cfg(test)]
pub(crate) fn verify_report(dir: &Path) -> Result<verify::Report, String> {
    verify::verify(dir)
}

use std::path::{Path, PathBuf};

use crate::config::DaemonConfig;

const USAGE: &str = "Usage:\n  \
    mae-daemon backup create [--recipient <age1…>]... [--recipients-file <file>]... \
    [--single-recipient] [--unencrypted] <out>\n  \
    mae-daemon backup restore [--identity <file>|-] <archive> <empty-dir>\n  \
    mae-daemon backup verify <restored-dir>\n  \
    mae-daemon backup install <restored-dir> [--replace] [--accept-mesh-split]";

/// `install`'s flags, each at most once, in any order.
fn parse_install(flags: &[&str]) -> Option<install::InstallOptions> {
    let mut opts = install::InstallOptions::default();
    for flag in flags {
        let seen = match *flag {
            "--replace" => std::mem::replace(&mut opts.replace, true),
            "--accept-mesh-split" => std::mem::replace(&mut opts.accept_mesh_split, true),
            _ => return None,
        };
        if seen {
            return None;
        }
    }
    Some(opts)
}

/// `[backup]` in `daemon.toml`: the recipients every backup is sealed to, in
/// addition to any given on the command line. Public keys only.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupSettings {
    pub recipients: Vec<String>,
}

impl BackupSettings {
    /// What `--check-config` reports: each recipient that is not one, and a
    /// set that mixes classes (no backup can be sealed to it). How many are
    /// named is not checked here: `--recipient` may add to them.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut parsed = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        for (i, r) in self.recipients.iter().enumerate() {
            match crypt::parse_recipient(r, &format!("[backup] recipients #{}", i + 1)) {
                Ok(r) => parsed.push(r),
                Err(e) => problems.push(e),
            }
        }
        if let Some(first) = parsed.first() {
            if parsed.iter().any(|r| r.class() != first.class()) {
                problems.push(format!("[backup] recipients: {}", crypt::MIXED));
            }
        }
        problems
    }
}

/// How `create` writes the archive.
pub(crate) enum Seal {
    /// Sealed to these recipients; `single` when the operator chose one.
    To {
        recipients: Vec<crypt::Recipient>,
        single: bool,
    },
    /// Plaintext: `chosen` by `--unencrypted`, or because no recipient was
    /// named (warned; a later release refuses that).
    Unencrypted { chosen: bool },
}

struct CreateArgs {
    recipients: Vec<String>,
    files: Vec<PathBuf>,
    single: bool,
    unencrypted: bool,
    out: PathBuf,
}

fn parse_create(args: &[&str]) -> Option<CreateArgs> {
    let mut a = CreateArgs {
        recipients: Vec::new(),
        files: Vec::new(),
        single: false,
        unencrypted: false,
        out: PathBuf::new(),
    };
    let mut out = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match *arg {
            "--recipient" => a.recipients.push(it.next()?.to_string()),
            "--recipients-file" => a.files.push(PathBuf::from(it.next()?)),
            "--single-recipient" if !a.single => a.single = true,
            "--unencrypted" if !a.unencrypted => a.unencrypted = true,
            flag if flag.starts_with("--") => return None,
            path if out.is_none() => out = Some(PathBuf::from(path)),
            _ => return None,
        }
    }
    a.out = out?;
    Some(a)
}

/// The seal `create` uses, from its arguments and `[backup]`. Refused: no
/// recipient without `--unencrypted`; recipients with it; one recipient
/// without `--single-recipient`; `--single-recipient` with more than one.
fn seal_for(a: &CreateArgs, settings: &BackupSettings) -> Result<Seal, String> {
    let recipients = crypt::collect_recipients(&a.recipients, &a.files, &settings.recipients)?;
    if a.unencrypted {
        if !recipients.is_empty() || a.single {
            return Err(
                "--unencrypted, but recipients are named (on the command line, in a \
                        file or in [backup] recipients): refusing to guess which is meant"
                    .into(),
            );
        }
        return Ok(Seal::Unencrypted { chosen: true });
    }
    match (recipients.len(), a.single) {
        (0, true) => Err("--single-recipient, but no recipient is named".into()),
        (0, false) => Ok(Seal::Unencrypted { chosen: false }),
        (1, false) => Err(
            "only one recipient: a lost identity would lose the backup. Name a \
                           second, or pass --single-recipient to accept that"
                .into(),
        ),
        (1, true) => Ok(Seal::To {
            recipients,
            single: true,
        }),
        (n, true) => Err(format!("--single-recipient, but {n} recipients are named")),
        (_, false) => Ok(Seal::To {
            recipients,
            single: false,
        }),
    }
}

/// The seal `create` would use for `args` (its flags, then the output path).
#[cfg(test)]
pub(crate) fn seal_from(args: &[&str], settings: &BackupSettings) -> Result<Seal, String> {
    parse_create(args)
        .ok_or_else(|| "usage".to_string())
        .and_then(|a| seal_for(&a, settings))
}

/// Dispatch `mae-daemon backup <sub> …`. Returns the process exit code:
/// 0 ok, 1 failure, 2 usage.
pub(crate) fn run(config: &DaemonConfig, rest: &[String]) -> i32 {
    let args: Vec<&str> = rest.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["create", tail @ ..] => match parse_create(tail) {
            Some(a) => seal_for(&a, &config.backup)
                .and_then(|seal| run_create_sealed(config, &a.out, &seal)),
            None => return usage(),
        },
        ["restore", "--identity", id, archive, dir] => {
            run_restore_with(Path::new(archive), Path::new(dir), Some(Path::new(id)))
        }
        ["restore", archive, dir] => run_restore(Path::new(archive), Path::new(dir)),
        ["verify", dir] => return run_verify(Path::new(dir)),
        ["install", dir, flags @ ..] => match parse_install(flags) {
            Some(opts) => return install_cli(config, Path::new(dir), opts),
            None => return usage(),
        },
        _ => return usage(),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

fn usage() -> i32 {
    eprintln!("{USAGE}");
    2
}

/// Where `create` stages: under the data directory, beside the stores.
pub(crate) fn staging_root(config: &DaemonConfig) -> PathBuf {
    config.effective_data_dir().join(".backup-staging")
}

/// One run's staging directory: removed however `create` ends, and locked
/// while it runs so a sweep never takes a live run's files.
struct Staging {
    dir: PathBuf,
    _lock: std::fs::File,
}

impl Staging {
    /// A run directory, made and locked while the root lock is held, so a
    /// sweep never sees it between its creation and its lock.
    fn new(root: &Path) -> Result<Self, String> {
        private_dir(root)?;
        let root_lock = open_root_lock(root)
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|e| format!("{}: {e}", root.display()))?;
        sweep_held(root);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = root.join(format!("{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let lock = std::fs::File::create(dir.join(LOCK))
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|e| format!("{}: {e}", dir.display()));
        drop(root_lock);
        match lock {
            Ok(lock) => Ok(Staging { dir, _lock: lock }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const LOCK: &str = ".lock";

/// `dir`, created if missing, readable by its owner only.
fn private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// The lock over the staging root itself (`<root>/.lock`, a file): held by
/// a run while it makes and locks its directory, and by a sweep.
fn open_root_lock(root: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(LOCK))
}

/// Remove every run directory under `root` that no live run holds: what a
/// crash left behind. Returns how many were removed. When a run is making
/// its directory (the root lock is held), it removes nothing: a stopped
/// run's leftovers wait for the next sweep.
pub(crate) fn sweep(root: &Path) -> usize {
    if !root.is_dir() {
        return 0;
    }
    let Ok(lock) = open_root_lock(root) else {
        return 0;
    };
    match lock.try_lock() {
        Ok(()) => sweep_held(root),
        Err(_) => 0,
    }
}

/// [`sweep`], with the root lock already held by the caller.
fn sweep_held(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() || dir.is_symlink() {
            continue; // the root's own lock, or nothing a run made
        }
        let held = std::fs::File::open(dir.join(LOCK))
            .map(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
            .unwrap_or(false);
        if !held && std::fs::remove_dir_all(&dir).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// What a crash left in staging, swept at daemon start.
pub(crate) fn sweep_at_start(config: &DaemonConfig) {
    let n = sweep(&staging_root(config));
    if n > 0 {
        tracing::warn!(
            removed = n,
            "backup: removed staging a crashed `backup create` left"
        );
    }
}

/// Test-only crash points (debug builds): `MAE_DAEMON_TEST_CRASH_AT=<name>`
/// aborts the process there, as a kill would, leaving whatever is on disk.
pub(crate) fn crash_point(name: &str) {
    #[cfg(debug_assertions)]
    if std::env::var("MAE_DAEMON_TEST_CRASH_AT").as_deref() == Ok(name) {
        std::process::abort();
    }
    let _ = name;
}

/// An unencrypted backup, for tests of the archive itself.
#[cfg(test)]
pub(crate) fn run_create(config: &DaemonConfig, out: &Path) -> Result<(), String> {
    run_create_sealed(config, out, &Seal::Unencrypted { chosen: true })
}

pub(crate) fn run_create_sealed(
    config: &DaemonConfig,
    out: &Path,
    seal: &Seal,
) -> Result<(), String> {
    if out.exists() {
        return Err(format!(
            "{} already exists; refusing to overwrite a backup",
            out.display()
        ));
    }
    if let Seal::Unencrypted { chosen } = seal {
        eprintln!("{}", unencrypted_warning(*chosen));
    }
    let sources = create::sources(config);
    if !create::any_store(&sources) {
        return Err(create::NOTHING.into());
    }
    let staging = Staging::new(&staging_root(config))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut m = create::stage_all(&sources, &staging.dir, now)?;
    crash_point("staged");
    let recipients = match seal {
        Seal::To { recipients, single } => {
            m.single_recipient = *single;
            m.recipient_class = recipients.first().map(|r| r.class().name().to_string());
            Some(recipients.as_slice())
        }
        Seal::Unencrypted { chosen } => {
            m.unencrypted = Some(if *chosen { "chosen" } else { "no-recipients" }.into());
            None
        }
    };
    archive::write(&m, &staging.dir, out, recipients)?;
    for s in &m.stores {
        println!("{}={}", s.key, s.nodes);
    }
    println!("identity={}", u8::from(m.identity));
    match seal {
        Seal::To { recipients, single } => {
            let class = recipients.first().map_or("-", |r| r.class().name());
            eprintln!(
                "backup: sealed to {} {class} recipient(s):",
                recipients.len()
            );
            for r in recipients {
                // A post-quantum key is about 2 KB of text: its start and end
                // name it well enough to check.
                let r = r.to_string();
                let short = match r.len() > 48 {
                    true => format!("{}…{}", &r[..24], &r[r.len() - 12..]),
                    false => r,
                };
                eprintln!("  {short}");
            }
            if *single {
                eprintln!(
                    "WARNING: single recipient (--single-recipient, recorded in the manifest): \
                     losing its identity loses this backup"
                );
            }
        }
        Seal::Unencrypted { chosen } => eprintln!("{}", unencrypted_warning(*chosen)),
    }
    eprintln!("backup: {} files -> {}", m.files.len() + 1, out.display());
    Ok(())
}

fn unencrypted_warning(chosen: bool) -> String {
    let why = if chosen {
        "--unencrypted was given"
    } else {
        "no recipient is named. A later release refuses this: name at least two with \
         --recipient, --recipients-file or [backup] recipients, or pass --unencrypted to keep \
         a plaintext backup on purpose"
    };
    format!(
        "WARNING: UNENCRYPTED BACKUP: this file holds the daemon's private key and every store \
         in clear; {why}. Recorded in its manifest."
    )
}

/// Restore an unencrypted archive.
pub(crate) fn run_restore(archive_path: &Path, dir: &Path) -> Result<(), String> {
    run_restore_with(archive_path, dir, None)
}

/// Restore `archive_path` into the empty (or missing) directory `dir`,
/// opening it with `identity` when it is sealed. Refused: a sealed archive
/// without an identity, and an identity with an unsealed archive (a sealed one
/// was expected). On any failure, whatever this restore wrote is removed.
pub(crate) fn run_restore_with(
    archive_path: &Path,
    dir: &Path,
    identity: Option<&Path>,
) -> Result<(), String> {
    let existed = dir.exists();
    if existed {
        let occupied = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .next()
            .is_some();
        if occupied {
            return Err(format!(
                "{} is not empty; restore only into an empty directory (it never overwrites)",
                dir.display()
            ));
        }
    }
    // Opened, and the identity checked, before anything is written.
    let file = std::fs::File::open(archive_path)
        .map_err(|e| format!("{}: {e}", archive_path.display()))?;
    let mut input = std::io::BufReader::new(file);
    let sealed = crypt::is_sealed(&mut input)?;
    let reader: Box<dyn std::io::Read> = match (sealed, identity) {
        (true, Some(id)) => Box::new(crypt::open(input, &crypt::load_identities(id)?)?),
        (true, None) => {
            return Err(format!(
                "{} is encrypted: pass --identity <file>",
                archive_path.display()
            ))
        }
        (false, Some(_)) => {
            return Err(format!(
                "{} is not encrypted, but --identity was given: refusing an unencrypted \
                 archive where an encrypted one was expected",
                archive_path.display()
            ))
        }
        (false, None) => Box::new(input),
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    match archive::extract_from(reader, dir) {
        Ok(m) => {
            println!(
                "restored: {} files, {} KB stores, identity={} -> {}",
                m.files.len(),
                m.stores.len(),
                u8::from(m.identity),
                dir.display()
            );
            Ok(())
        }
        Err(e) => match undo_restore(dir, existed) {
            Ok(()) => Err(format!("{e}; nothing was restored")),
            Err(left) => Err(format!(
                "{e}; removing what the restore wrote failed ({left}): check {}",
                dir.display()
            )),
        },
    }
}

/// Remove what a failed restore wrote: everything in `dir`, which was empty
/// or missing when it began, and `dir` itself if restore created it.
/// Says what it could not remove, so the caller never claims a clean undo.
fn undo_restore(dir: &Path, existed: bool) -> Result<(), String> {
    if !existed {
        return match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let entries = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut failed = None;
    for entry in entries {
        let p = match entry {
            Ok(e) => e.path(),
            Err(e) => {
                failed.get_or_insert_with(|| format!("{}: {e}", dir.display()));
                continue;
            }
        };
        let r = if p.is_dir() && !p.is_symlink() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        if let Err(e) = r {
            failed.get_or_insert_with(|| format!("{}: {e}", p.display()));
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Prints the `key=number` lines even when verification fails, so an operator
/// sees what WAS restored next to what disagrees.
pub(crate) fn run_verify(dir: &Path) -> i32 {
    match verify::verify(dir) {
        Ok(report) => {
            for line in &report.lines {
                println!("{line}");
            }
            for p in &report.problems {
                eprintln!("FAIL: {p}");
            }
            i32::from(!report.problems.is_empty())
        }
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

/// `backup install`: prints the read-back `key=number` lines on stdout and
/// every file `--replace` set aside on stderr. 0 installed and read back, 1
/// refused, failed (undone) or read back wrong.
pub(crate) fn install_cli(config: &DaemonConfig, dir: &Path, opts: install::InstallOptions) -> i32 {
    match install::run_install_with(config, dir, opts) {
        Ok(done) => {
            for line in &done.lines {
                println!("{line}");
            }
            for p in &done.set_aside {
                eprintln!("set aside: {}", p.display());
            }
            0
        }
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

pub(crate) use install::refuse_start_after_incomplete_install;
#[cfg(test)]
pub(crate) use install::{run_install, run_install_with, InstallOptions, INSTALL_MARKER};

/// A store's node count, for tests that check an installed store.
#[cfg(test)]
pub(crate) fn count_nodes_for_test(path: &Path) -> u64 {
    create::count_nodes(path).unwrap()
}

/// `backup install`'s plan, for tests of what it refuses.
#[cfg(test)]
pub(crate) fn install_plan(config: &DaemonConfig, dir: &Path, m: &Manifest) -> Result<(), String> {
    install::plan(config, dir, m).map(|_| ())
}

/// `backup install`'s set-aside name for `file` at `stamp`.
#[cfg(test)]
pub(crate) fn install_aside_name(file: &Path, stamp: u64) -> PathBuf {
    install::aside_name(file, stamp)
}
