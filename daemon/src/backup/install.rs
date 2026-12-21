//! `mae-daemon backup install <restored-dir> [--replace]`: put a restored,
//! verified backup back where this instance's config says its files live.
//!
//! The steps, each a refusal that writes nothing until the last:
//!
//! 1. The directory must pass `verify` with no problem.
//! 2. The daemon must be stopped: the collab store's lock is taken (and held to
//!    the end) and nothing may answer on the control socket.
//! 3. Every file gets a target from this config, never from a path in the
//!    archive: KB stores go into `data_dir` under their own file name, and the
//!    registry is rewritten to point at them there.
//! 4. A target that exists, or any `-wal`/`-shm`/`-journal` beside one, refuses
//!    the install unless `--replace`. With it, each is moved aside to
//!    `<name>.pre-restore-<unix time>`, never deleted. A stale WAL left beside a
//!    restored database would be replayed over it on the next open, silently
//!    re-applying writes the backup did not contain.
//! 5. Each file is copied to `<target>.restoring`, synced, and renamed into
//!    place. Any failure undoes every file installed so far and moves every
//!    set-aside file back.
//! 6. The installed files are read back from their targets: every store's nodes
//!    and every database's rows must equal the manifest's, and the private key
//!    must load from the identity directory.
//! 7. Every KB in the installed collab store is given a new incarnation
//!    (`doc_store_incarnation.rs`), so its members author under client ids
//!    they have never used once its history has gone back to the backup's.
//!    This needs the store opened, so it runs on the installed `state.db`,
//!    still under the store lock, after the read-back (which compares row
//!    counts with the manifest, and these rows are new).
//!
//! Two guards keep step 7 from being skipped:
//!
//! - A KB its transport policy exposes over the P2P mesh refuses the install
//!   before anything is written, unless `--accept-mesh-split`: the new
//!   incarnation is this daemon's own, and the mesh peers fence relayed ops
//!   with theirs, so the two would refuse each other's members until peers
//!   learn a restored KB's incarnation (phase 2 of the incarnation work).
//! - A marker, [`INSTALL_MARKER`] beside `state.db`, is written before step 5
//!   installs anything and removed only once step 7 has committed. The daemon
//!   neither serves nor opens the store to write it while it is there
//!   ([`refuse_start_after_incomplete_install`]), so an install that stops
//!   part way, however it stops, is never served: it is run again. A failure
//!   this run undoes completely removes the marker only if this run wrote it:
//!   when an earlier install's marker was already there, the undo puts back
//!   that install's unfinished files, and its marker stays with them.
//!
//! @ai-caution: [secrets] The identity key is written owner-only (0600), as
//! every installed file is.
//!
//! @ai-caution: [daemon-state] An operator command. It must never become an RPC
//! or an MCP tool (CLAUDE.md principle #16): it replaces the daemon's state.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use mae_kb::federation::KbRegistry;

use super::manifest::{Manifest, IDENTITY_DIR, MANIFEST_PATH};
use crate::config::DaemonConfig;

/// One file to install: from the restored directory to its target.
#[derive(Debug)]
pub(crate) struct Step {
    pub archive_path: String,
    pub target: PathBuf,
}

/// What an install did, for the operator.
#[derive(Debug, Default)]
pub(crate) struct Installed {
    /// `key=number` lines read back from the installed files.
    pub lines: Vec<String>,
    /// Files moved aside by `--replace`, which the operator may delete.
    pub set_aside: Vec<PathBuf>,
}

/// How `install` was asked to run.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct InstallOptions {
    /// `--replace`: set existing targets aside instead of refusing.
    pub replace: bool,
    /// `--accept-mesh-split`: install a backup holding a KB shared over the
    /// P2P mesh (see [`mesh_exposed_kbs`]).
    pub accept_mesh_split: bool,
    /// Tests: stop as a crash would, after the files are installed and read
    /// back and before the incarnations are replaced.
    #[cfg(test)]
    pub stop_after_files: bool,
    /// Tests: fail as a copy would, once every file is in place, so the undo
    /// puts back everything this run set aside.
    #[cfg(test)]
    pub fail_in_apply: bool,
}

/// The marker `install` keeps in the collab directory, beside `state.db`,
/// from before it installs anything until every KB has its new incarnation.
pub(crate) const INSTALL_MARKER: &str = "backup-install-incomplete";

/// [`run_install_with`] with only `--replace` decided, for tests.
#[cfg(test)]
pub(crate) fn run_install(
    config: &DaemonConfig,
    dir: &Path,
    replace: bool,
) -> Result<Installed, String> {
    run_install_with(
        config,
        dir,
        InstallOptions {
            replace,
            ..Default::default()
        },
    )
}

pub(crate) fn run_install_with(
    config: &DaemonConfig,
    dir: &Path,
    opts: InstallOptions,
) -> Result<Installed, String> {
    let replace = opts.replace;
    let report = super::verify::verify(dir)?;
    if !report.problems.is_empty() {
        return Err(format!(
            "{} does not verify; nothing installed: {}",
            dir.display(),
            report.problems.join("; ")
        ));
    }
    let m = Manifest::parse(
        &std::fs::read(dir.join(MANIFEST_PATH)).map_err(|e| format!("{MANIFEST_PATH}: {e}"))?,
    )?;
    let paths = config.instance_paths();
    std::fs::create_dir_all(&paths.collab_data_dir)
        .map_err(|e| format!("{}: {e}", paths.collab_data_dir.display()))?;
    let _lock = mae_daemon::store_lock::StoreLock::acquire(&paths.collab_data_dir)?;
    // Only "nothing there" and "nobody listening" mean no daemon: any other
    // error (a socket this user may not open, a path too long) could be one.
    match std::os::unix::net::UnixStream::connect(&paths.socket) {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) => {}
        Ok(_) => {
            return Err(format!(
                "a daemon is answering on {}: stop it first; nothing installed",
                paths.socket.display()
            ))
        }
        Err(e) => {
            return Err(format!(
                "cannot tell whether a daemon serves {} ({e}); nothing installed",
                paths.socket.display()
            ))
        }
    }
    let Plan {
        steps,
        clear,
        registry,
    } = plan(config, dir, &m)?;
    let mut occupied = Vec::new();
    for target in steps.iter().map(|s| &s.target).chain(&clear) {
        occupied.extend(present(target));
    }
    if !occupied.is_empty() && !replace {
        let list: Vec<String> = occupied.iter().map(|p| p.display().to_string()).collect();
        return Err(format!(
            "these already exist; nothing installed (--replace moves them aside): {}",
            list.join(", ")
        ));
    }
    refuse_mesh_split(dir, &m, opts.accept_mesh_split)?;
    let marker = paths.collab_data_dir.join(INSTALL_MARKER);
    // An earlier install that did not finish: what this run sets aside is
    // that install's files, and an undo puts them back.
    let unfinished_before = marker_present(&marker)?;
    write_marker(&marker, dir)?;
    let mut done = Done::default();
    let targets: Vec<&Path> = steps
        .iter()
        .map(|s| s.target.as_path())
        .chain(clear.iter().map(PathBuf::as_path))
        .collect();
    let applied = apply(
        dir,
        &steps,
        &targets,
        registry.as_ref(),
        &paths.data_dir,
        &mut done,
    );
    #[cfg(test)]
    let applied = applied.and_then(|()| match opts.fail_in_apply {
        true => Err("a copy failed (test)".to_string()),
        false => Ok(()),
    });
    if let Err(e) = applied {
        let undo = done.undo();
        // Everything is as it was before this run. That is a store with its
        // own incarnations only if no earlier install was unfinished: an
        // earlier one's files are back, without their new incarnations, and
        // so is its marker. An undo that did not finish leaves the marker too.
        if undo.is_empty() && !unfinished_before {
            let _ = std::fs::remove_file(&marker);
            sync_dir(&paths.collab_data_dir);
        }
        let still = if unfinished_before {
            "; an earlier install had not finished either, so its files are back and the \
             marker stays: the daemon refuses this store until an install completes"
        } else {
            ""
        };
        return Err(format!("{e}; every change was undone{undo}{still}"));
    }
    let lines = read_back(config, &m)?;
    #[cfg(test)]
    if opts.stop_after_files {
        return Err("stopped after the files were installed (test)".into());
    }
    new_incarnations(&paths.collab_data_dir.join("state.db"))?;
    std::fs::remove_file(&marker).map_err(|e| {
        format!(
            "installed, read back and every KB given a new incarnation, but the marker {} \
             could not be removed ({e}); the daemon refuses to start while it is there: run \
             the install again with --replace",
            marker.display()
        )
    })?;
    sync_dir(&paths.collab_data_dir);
    Ok(Installed {
        lines,
        set_aside: done.set_aside.into_iter().map(|(_, aside)| aside).collect(),
    })
}

/// What an install writes and clears.
pub(crate) struct Plan {
    pub steps: Vec<Step>,
    /// Store paths of registry rows the backup has no store for: nothing is
    /// installed there, but a file already there is set aside, or the daemon
    /// would open it under the restored registry.
    pub clear: Vec<PathBuf>,
    /// The registry to write in place of the archived one.
    pub registry: Option<KbRegistry>,
}

/// Names `create` never writes and an install never places: a database's
/// sidecars (a stale WAL would be replayed over the restore) and this
/// command's own temporary names.
const REFUSED_SUFFIXES: [&str; 5] = ["-wal", "-shm", "-journal", ".restoring", ".pre-restore-"];

/// Every file's target, from this config, never from a path in the archive
/// or the archived registry: every registry row's store is placed in
/// `data_dir` under its own file name.
pub(crate) fn plan(config: &DaemonConfig, dir: &Path, m: &Manifest) -> Result<Plan, String> {
    let paths = config.instance_paths();
    let data_dir = &paths.data_dir;
    refuse_shapes(m)?;
    let mut registry = read_registry(dir, m)?;
    let mut store_targets: BTreeMap<&str, PathBuf> = BTreeMap::new();
    for store in &m.stores {
        let name = Path::new(&store.file)
            .file_name()
            .ok_or_else(|| format!("store {} has no file name", store.key))?;
        store_targets.insert(store.file.as_str(), data_dir.join(name));
    }
    let clear = place_rows(registry.as_mut(), m, &store_targets, data_dir)?;
    let mut named = std::collections::BTreeSet::new();
    for store in &m.stores {
        let Some(uuid) = &store.uuid else { continue };
        if !named.insert(uuid) {
            return Err(format!("two stores name KB {uuid}"));
        }
        if !registry
            .as_ref()
            .is_some_and(|r| r.instances.iter().any(|i| &i.uuid == uuid))
        {
            return Err(format!(
                "store {} names KB {uuid}, which the registry lacks",
                store.key
            ));
        }
    }
    let mut steps = Vec::new();
    for f in &m.files {
        let target = if let Some(t) = store_targets.get(f.path.as_str()) {
            t.clone()
        } else if f.path == "kb-registry.toml" {
            data_dir.join("kb-registry.toml")
        } else if let Some(rest) = f.path.strip_prefix("collab/") {
            paths.collab_data_dir.join(rest)
        } else if let Some(name) = f.path.strip_prefix(&format!("{IDENTITY_DIR}/")) {
            identity_target(&paths, name)
                .ok_or_else(|| format!("{}: this config has no place for it", f.path))?
        } else {
            return Err(format!(
                "{}: not a file an install knows where to put",
                f.path
            ));
        };
        steps.push(Step {
            archive_path: f.path.clone(),
            target,
        });
    }
    let mut targets = std::collections::BTreeSet::new();
    for t in steps.iter().map(|s| &s.target).chain(&clear) {
        if !targets.insert(t) {
            return Err(format!("two files would be installed at {}", t.display()));
        }
    }
    Ok(Plan {
        steps,
        clear,
        registry,
    })
}

/// Shapes `create` never writes, refused before anything is planned: a file
/// named like a sidecar or this command's temporaries, and a database entry
/// outside `collab/`.
fn refuse_shapes(m: &Manifest) -> Result<(), String> {
    for f in &m.files {
        let name = f.path.rsplit('/').next().unwrap_or(&f.path);
        if let Some(sfx) = REFUSED_SUFFIXES.iter().find(|x| name.contains(*x)) {
            return Err(format!(
                "{}: an install never places a `{sfx}` file",
                f.path
            ));
        }
    }
    for db in &m.databases {
        if !db.file.starts_with("collab/") {
            return Err(format!("{}: a database outside collab/", db.file));
        }
    }
    Ok(())
}

/// Point every registry row's store into `data_dir`: an archived store's row
/// at that store's target, any other row at its own file name there. Returns
/// the paths of rows the backup has no store for, to be cleared.
fn place_rows(
    registry: Option<&mut KbRegistry>,
    m: &Manifest,
    store_targets: &BTreeMap<&str, PathBuf>,
    data_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut clear = Vec::new();
    if let Some(reg) = registry {
        let mut seen = std::collections::BTreeSet::new();
        for row in &mut reg.instances {
            if !seen.insert(row.uuid.clone()) {
                return Err(format!("the registry lists KB {} twice", row.uuid));
            }
            if row.db_path.as_os_str().is_empty() {
                continue; // a remote hub: no local store
            }
            let archived = m.stores.iter().find(|s| s.uuid.as_ref() == Some(&row.uuid));
            row.db_path = match archived {
                Some(store) => store_targets[store.file.as_str()].clone(),
                None => {
                    let name = row.db_path.file_name().ok_or_else(|| {
                        format!("KB {}: its store path has no file name", row.uuid)
                    })?;
                    clear.push(data_dir.join(name));
                    data_dir.join(name)
                }
            };
        }
    }
    Ok(clear)
}

fn identity_target(paths: &crate::config::InstancePaths, name: &str) -> Option<PathBuf> {
    match name {
        "id_ed25519" | "id_ed25519.pub" | "known_hosts" => {
            paths.identity_dir.as_ref().map(|d| d.join(name))
        }
        "authorized_keys" => paths.authorized_keys.clone(),
        "trusted_keys" => paths.keystore.clone(),
        _ => None,
    }
}

/// The archived registry, read strictly: an unreadable registry is an error,
/// never the empty registry `KbRegistry::load` falls back to.
fn read_registry(dir: &Path, m: &Manifest) -> Result<Option<KbRegistry>, String> {
    if m.file("kb-registry.toml").is_none() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(dir.join("kb-registry.toml"))
        .map_err(|e| format!("kb-registry.toml: {e}"))?;
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| format!("kb-registry.toml: {e}"))
}

/// The target and every sidecar of it that exists.
fn present(target: &Path) -> Vec<PathBuf> {
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|s| {
            let mut p = target.as_os_str().to_owned();
            p.push(s);
            PathBuf::from(p)
        })
        .filter(|p| p.symlink_metadata().is_ok())
        .collect()
}

/// What `apply` has changed so far, so a failure can be undone.
#[derive(Default)]
struct Done {
    installed: Vec<PathBuf>,
    /// `(original, where it was moved)`.
    set_aside: Vec<(PathBuf, PathBuf)>,
}

impl Done {
    /// Undo every change, newest first; a note of anything that could not be.
    fn undo(&mut self) -> String {
        let mut failed = Vec::new();
        for p in self.installed.drain(..).rev() {
            if let Err(e) = std::fs::remove_file(&p) {
                failed.push(format!("remove {}: {e}", p.display()));
            }
        }
        for (orig, aside) in self.set_aside.drain(..).rev() {
            if let Err(e) = std::fs::rename(&aside, &orig) {
                failed.push(format!("move {} back: {e}", aside.display()));
            }
        }
        if failed.is_empty() {
            String::new()
        } else {
            format!(", except: {}", failed.join("; "))
        }
    }
}

fn apply(
    dir: &Path,
    steps: &[Step],
    targets: &[&Path],
    registry: Option<&KbRegistry>,
    data_dir: &Path,
    done: &mut Done,
) -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    for target in targets {
        for existing in present(target) {
            let aside = aside_name(&existing, stamp);
            std::fs::rename(&existing, &aside)
                .map_err(|e| format!("move {} aside: {e}", existing.display()))?;
            // Logged as it happens, so a crash part way still says where
            // every original went.
            eprintln!("set aside: {} -> {}", existing.display(), aside.display());
            done.set_aside.push((existing, aside));
        }
    }
    for step in steps {
        let bytes = if step.archive_path == "kb-registry.toml" {
            match registry {
                Some(reg) => toml::to_string_pretty(reg)
                    .map_err(|e| format!("kb-registry.toml: {e}"))?
                    .into_bytes(),
                None => read(&dir.join(&step.archive_path))?,
            }
        } else {
            read(&dir.join(&step.archive_path))?
        };
        install_file(&step.target, &bytes)?;
        done.installed.push(step.target.clone());
    }
    sync_dir(data_dir);
    Ok(())
}

/// `<file>.pre-restore-<stamp>`, or with `-<n>` added: never a name that
/// exists, because a rename over one would destroy the original it holds
/// (a second `--replace` in the same second would otherwise do exactly that).
pub(super) fn aside_name(file: &Path, stamp: u64) -> PathBuf {
    let base = |n: u32| {
        let mut p = file.as_os_str().to_owned();
        p.push(format!(".pre-restore-{stamp}"));
        if n > 0 {
            p.push(format!("-{n}"));
        }
        PathBuf::from(p)
    };
    (0..)
        .map(base)
        .find(|p| p.symlink_metadata().is_err())
        .expect("an unused name")
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write `bytes` to `<target>.restoring` (owner-only), sync it, rename it
/// into place and sync the directory.
fn install_file(target: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let parent = target
        .parent()
        .ok_or_else(|| format!("{} has no directory", target.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(".restoring");
    let tmp = PathBuf::from(tmp);
    let what = |e: std::io::Error| format!("{}: {e}", tmp.display());
    // A `.restoring` file is this command's own, left by one that was killed.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(what(e)),
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(what)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, target)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", target.display()));
    }
    sync_dir(parent);
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Step 7: every KB in the installed collab store gets a new incarnation, all
/// in one transaction. A store the backup did not hold has no KB to change.
/// The daemon serves the installed store only after this has committed: on a
/// failure the files stay installed and the marker stays with them.
fn new_incarnations(state_db: &Path) -> Result<(), String> {
    if !state_db.is_file() {
        return Ok(());
    }
    let failed = |e: String| {
        format!(
            "installed and read back, but the KB incarnations were not replaced ({e}); the \
             daemon refuses to start on {} until the install is run again with --replace",
            state_db.display()
        )
    };
    let store = mae_daemon::storage::SqliteBackend::open_with_pool_size(state_db, 1)
        .map_err(|e| failed(e.to_string()))?;
    let rotated = store
        .rotate_every_kb_incarnation("backup-install", "backup install")
        .map_err(|e| failed(e.to_string()))?;
    eprintln!("new incarnation: {} KBs", rotated.len());
    Ok(())
}

/// Count what is now at the targets, through this config, against the
/// manifest: the proof that the instance would start on what was installed.
fn read_back(config: &DaemonConfig, m: &Manifest) -> Result<Vec<String>, String> {
    let paths = config.instance_paths();
    let mut lines = Vec::new();
    let mut problems = Vec::new();
    // Strictly: `KbRegistry::load` answers an unreadable file with an empty
    // registry, which here would hide the very thing being checked.
    let registry: KbRegistry =
        match std::fs::read_to_string(paths.data_dir.join("kb-registry.toml")) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| format!("installed kb-registry.toml: {e}"))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => KbRegistry::default(),
            Err(e) => return Err(format!("installed kb-registry.toml: {e}")),
        };
    for store in &m.stores {
        let path = match &store.uuid {
            Some(uuid) => match registry.instances.iter().find(|i| &i.uuid == uuid) {
                Some(row) => row.db_path.clone(),
                None => {
                    problems.push(format!(
                        "{}: the installed registry lacks KB {uuid}",
                        store.key
                    ));
                    continue;
                }
            },
            None => paths
                .data_dir
                .join(Path::new(&store.file).file_name().unwrap_or_default()),
        };
        // On a snapshot, so the installed file stays byte for byte what the
        // manifest hashed.
        match super::create::count_nodes_unchanged(&path) {
            Ok(n) if n == store.nodes => lines.push(format!("{}={n}", store.key)),
            Ok(n) => problems.push(format!(
                "{}: {n} nodes installed, {} backed up",
                store.key, store.nodes
            )),
            Err(e) => problems.push(format!("{}: {e}", store.key)),
        }
    }
    for db in &m.databases {
        let Some(rest) = db.file.strip_prefix("collab/") else {
            problems.push(format!("{}: not a collab database", db.file));
            continue;
        };
        match super::rows::count_rows(&paths.collab_data_dir.join(rest)) {
            Ok(got) if got == db.tables => lines.push(format!(
                "{}={}",
                super::rows::db_key(&db.file),
                got.values().sum::<u64>()
            )),
            Ok(_) => problems.push(format!(
                "{}: rows installed differ from the backup",
                db.file
            )),
            Err(e) => problems.push(format!("{}: {e}", db.file)),
        }
    }
    let identity = m.identity
        && paths
            .identity_dir
            .as_ref()
            .and_then(|d| mae_mcp::identity::Identity::load_secret(d, "backup-install"))
            .is_some();
    if m.identity && !identity {
        problems.push("identity: the installed private key does not load".into());
    }
    lines.push(format!("identity={}", u8::from(identity)));
    if problems.is_empty() {
        Ok(lines)
    } else {
        Err(format!(
            "installed, but the read-back disagrees (files set aside are still in place): {}",
            problems.join("; ")
        ))
    }
}

/// Whether the marker is there; a presence that cannot be read refuses the
/// install, as it refuses the daemon's start.
fn marker_present(marker: &Path) -> Result<bool, String> {
    match marker.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!(
            "cannot tell whether an earlier backup install is unfinished ({}: {e}); nothing \
             installed",
            marker.display()
        )),
    }
}

/// Write the marker, synced, before anything is installed: what it says is
/// for the operator; that it exists is what the daemon checks. An earlier
/// unfinished install's lines are kept, and this one's added after them.
fn write_marker(marker: &Path, dir: &Path) -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let mut text = std::fs::read_to_string(marker).unwrap_or_default();
    text.push_str(&format!(
        "mae-daemon backup install of {} started at {stamp} (unix time) and has not finished.\n\
         Complete an install before this store is used: mae-daemon backup install {} --replace \
         (with --accept-mesh-split if it was given)\n",
        dir.display(),
        dir.display()
    ));
    install_file(marker, text.as_bytes()).map_err(|e| format!("{e}; nothing installed"))
}

/// Whether the daemon may serve, or a subcommand open the collab store to
/// write it: refused while an install's marker is in the collab directory,
/// since only an install that completes removes it, once every KB in the
/// store has its new incarnation. A marker whose presence cannot be read
/// refuses too.
pub(crate) fn refuse_start_after_incomplete_install(config: &DaemonConfig) -> Result<(), String> {
    let marker = config.instance_paths().collab_data_dir.join(INSTALL_MARKER);
    match marker.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "cannot tell whether a backup install is unfinished ({}: {e}); refusing to start",
            marker.display()
        )),
        Ok(_) => {
            let said = std::fs::read_to_string(&marker).unwrap_or_default();
            Err(format!(
                "{} exists: a `mae-daemon backup install` did not finish, so the KBs in this \
                 store may not have their new incarnation yet; refusing to serve or to open the \
                 store to write it. Complete an install with --replace (and \
                 --accept-mesh-split if it was given), from a restored directory the marker \
                 names; only an install that completes removes the marker. {}",
                marker.display(),
                said.trim()
            ))
        }
    }
}

/// Refuse, before anything is installed, a backup whose collab store holds a
/// KB that is, or may be, exposed over the P2P mesh ([`mesh_exposed_kbs`]),
/// unless the operator accepted the split (`--accept-mesh-split`), which is
/// then said on stderr. A collab store that cannot be read at all refuses
/// whatever the flag.
fn refuse_mesh_split(dir: &Path, m: &Manifest, accept: bool) -> Result<(), String> {
    const STATE_DB: &str = "collab/state.db";
    if m.file(STATE_DB).is_none() {
        return Ok(());
    }
    let mesh = mesh_exposed_kbs(&dir.join(STATE_DB))
        .map_err(|e| format!("{STATE_DB}: {e}; nothing installed"))?;
    if mesh.is_empty() {
        return Ok(());
    }
    let list = mesh.join(", ");
    if accept {
        eprintln!(
            "--accept-mesh-split: installing KBs that are, or may be, shared over the P2P mesh \
             ({list}); their mesh peers refuse their members' ops until peers learn the new \
             incarnation"
        );
        return Ok(());
    }
    Err(format!(
        "the backup holds KBs that are, or may be, shared over the P2P mesh: {list}; nothing \
         installed. An install gives every KB a new incarnation on this daemon only, and the \
         mesh peers would then refuse these KBs' members' ops, and this daemon theirs, until \
         peers learn a restored KB's incarnation (phase 2 of the incarnation work). To install \
         and accept that split, give --accept-mesh-split"
    ))
}

/// The KBs in the collab store at `state_db` that are, or may be, exposed
/// over the P2P mesh, each with the reason: a policy of `p2p` or `both`, a
/// policy value this daemon does not know, or a collection that cannot be
/// read or verified (`mae_daemon::checkpoint::mesh_exposure`). A collection
/// that states no policy is hub only, the documented default. `Err` when the
/// store itself cannot be read.
///
/// Read through a read-only connection, so `state.db` is not changed. On a
/// WAL-mode file SQLite may still create `-wal`/`-shm` beside it in the
/// restored directory, as `verify`'s integrity check (step 1) already may.
/// Neither is ever installed: every file is copied by its manifest path
/// (`apply`), `refuse_shapes` refuses a manifest entry named like a sidecar,
/// and `verify` hashes only the manifest's files, so an install run again
/// from the same directory verifies it unchanged.
pub(crate) fn mesh_exposed_kbs(state_db: &Path) -> Result<Vec<String>, String> {
    let sql = |e: sqlite::Error| e.to_string();
    let flags = sqlite::OpenFlags::new().with_read_only();
    let conn = sqlite::Connection::open_with_flags(state_db, flags).map_err(sql)?;
    let mut collections = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT doc_name FROM wal UNION SELECT doc_name FROM snapshots ORDER BY doc_name",
            )
            .map_err(sql)?;
        while let sqlite::State::Row = stmt.next().map_err(sql)? {
            let name = stmt.read::<String, _>("doc_name").map_err(sql)?;
            if let Some(mae_sync::DocAddress::KbCollection { kb_id }) =
                mae_sync::DocAddress::parse(&name)
            {
                collections.push((name, kb_id));
            }
        }
    }
    let mut out = Vec::new();
    for (name, kb) in collections {
        let why = match stored_collection(&conn, &name) {
            Ok(coll) => mae_daemon::checkpoint::mesh_exposure(&coll),
            Err(e) => Some(format!("its collection cannot be read or verified: {e}")),
        };
        if let Some(why) = why {
            out.push(format!("{kb} ({why})"));
        }
    }
    Ok(out)
}

/// The collection document `name` as the store holds it: its snapshot with
/// the WAL after it replayed. A snapshot whose hash disagrees is an error,
/// not dropped: the WAL it covered is gone, so what is left could lack the
/// policy entirely and read as hub only.
fn stored_collection(
    conn: &sqlite::Connection,
    name: &str,
) -> Result<mae_sync::kb::KbCollectionDoc, String> {
    use sha2::{Digest, Sha256};
    let sql = |e: sqlite::Error| e.to_string();
    let mut updates = Vec::new();
    let mut cutoff = 0i64;
    let mut snap = conn
        .prepare("SELECT state, wal_id, hash FROM snapshots WHERE doc_name = ?1")
        .map_err(sql)?;
    snap.bind((1, name)).map_err(sql)?;
    if let sqlite::State::Row = snap.next().map_err(sql)? {
        let state = snap.read::<Vec<u8>, _>("state").map_err(sql)?;
        let wal_id = snap.read::<i64, _>("wal_id").map_err(sql)?;
        let hash = snap.read::<String, _>("hash").map_err(sql)?;
        if !hash.is_empty() && hex::encode(Sha256::digest(&state)) != hash {
            return Err("its snapshot does not match its recorded hash".into());
        }
        updates.push(state);
        cutoff = wal_id;
    }
    let mut wal = conn
        .prepare("SELECT update_bytes FROM wal WHERE doc_name = ?1 AND id > ?2 ORDER BY id")
        .map_err(sql)?;
    wal.bind((1, name)).map_err(sql)?;
    wal.bind((2, cutoff)).map_err(sql)?;
    while let sqlite::State::Row = wal.next().map_err(sql)? {
        updates.push(wal.read::<Vec<u8>, _>("update_bytes").map_err(sql)?);
    }
    let mut updates = updates.into_iter();
    let Some(first) = updates.next() else {
        return Err("nothing is stored for it".into());
    };
    let mut coll = mae_sync::kb::KbCollectionDoc::from_bytes(&first).map_err(|e| e.to_string())?;
    for u in updates {
        coll.apply_update(&u).map_err(|e| e.to_string())?;
    }
    Ok(coll)
}
