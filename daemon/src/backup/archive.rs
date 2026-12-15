//! Writing and strictly reading the backup tar.
//!
//! Written: the manifest first, then exactly the files it lists, every entry a
//! regular file with mode 0600 (the archive holds a private key).
//! Read: the manifest first, then only regular files it lists, each once, and
//! all of them. So a restore can never write a `-wal`/`-shm`, a symlink, or
//! anything outside its target directory, even from a tampered archive.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use super::manifest::{self, Manifest, MANIFEST_MAX_BYTES, MANIFEST_PATH};

fn header(size: u64, mtime: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Regular);
    h.set_size(size);
    h.set_mode(0o600);
    h.set_mtime(mtime);
    h
}

/// Write the archive for `m` from files staged under `staging`, to `out`
/// through `<out>.parcial` and a rename, so a reader never sees half a file.
/// With `recipients`, every byte written is age ciphertext, the first included.
pub(crate) fn write(
    m: &Manifest,
    staging: &Path,
    out: &Path,
    recipients: Option<&[super::crypt::Recipient]>,
) -> Result<(), String> {
    let mut partial = out.as_os_str().to_owned();
    partial.push(".parcial");
    let partial = std::path::PathBuf::from(partial);
    // `file` is owned here and only lent out, so its lock is held until this
    // function returns: through the rename (released before it, another create
    // could take the finished file for an abandoned one) and through the
    // removal of a failed run's file (released before that, it could be
    // another run's by then).
    let file = claim_partial(&partial)?;
    let result = write_to(m, staging, &file, recipients).and_then(|()| {
        std::fs::rename(&partial, out).map_err(|e| format!("rename to {}: {e}", out.display()))
    });
    match &result {
        Err(_) => {
            let _ = std::fs::remove_file(&partial);
        }
        Ok(()) => sync_parent(out),
    }
    drop(file);
    result
}

/// Take `<out>.parcial` for this run, locked for as long as it writes.
///
/// A file there that no run holds is what a stopped run left (sealed, only
/// ciphertext): it is replaced, and said so, so one crash never stops a
/// scheduled backup for good. One a live run holds is refused. A link, or
/// anything but a regular file, is never opened through.
fn claim_partial(partial: &Path) -> Result<File, String> {
    let shown = partial.display();
    let (file, existed) = match create_private_new(partial) {
        Ok(f) => (f, false),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (
            open_existing(partial).map_err(|e| format!("{shown}: {e}"))?,
            true,
        ),
        Err(e) => return Err(format!("{shown}: {e}")),
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(format!(
                "{shown} is being written by another `backup create` to the same \
                 output; let it finish"
            ))
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(format!("{shown}: lock: {e}")),
    }
    let meta = file.metadata().map_err(|e| format!("{shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown}: not a regular file"));
    }
    // Locked, but is it still the file named `.parcial`? A run that finished
    // renamed it to the output; one that failed removed it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let now = std::fs::symlink_metadata(partial).ok();
        if now.is_none_or(|n| (n.dev(), n.ino()) != (meta.dev(), meta.ino())) {
            return Err(format!(
                "{shown}: another `backup create` to the same output finished or \
                 gave up meanwhile; run again"
            ));
        }
    }
    // A second name for some other file (a hard link planted here) would be
    // truncated through this one.
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(format!("{shown}: has other links; refused"));
    }
    if existed {
        let when = meta.modified().map_or_else(
            |_| "an unknown time".to_string(),
            |t| humantime::format_rfc3339_seconds(t).to_string(),
        );
        eprintln!("backup: replacing an abandoned partial from {when}: {shown}");
        file.set_len(0).map_err(|e| format!("{shown}: {e}"))?;
    }
    Ok(file)
}

/// An existing file, for writing: never through a link, and never waiting
/// on a FIFO with no reader.
fn open_existing(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path)
}

/// Make a finished rename durable: fsync the directory holding `path`.
fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        let parent = match parent.as_os_str().is_empty() {
            true => Path::new("."),
            false => parent,
        };
        if let Ok(d) = File::open(parent) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn write_to(
    m: &Manifest,
    staging: &Path,
    file: &File,
    recipients: Option<&[super::crypt::Recipient]>,
) -> Result<(), String> {
    let mut file = match recipients {
        Some(r) => {
            let sealed = super::crypt::seal(file, r)?;
            write_tar(m, staging, sealed)?
                .finish()
                .map_err(|e| format!("finish encryption: {e}"))?
        }
        None => write_tar(m, staging, file)?,
    };
    file.flush()
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("sync: {e}"))
}

fn write_tar<W: Write>(m: &Manifest, staging: &Path, out: W) -> Result<W, String> {
    let mut builder = tar::Builder::new(out);
    let json = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
    builder
        .append_data(
            &mut header(json.len() as u64, m.created_unix),
            MANIFEST_PATH,
            json.as_slice(),
        )
        .map_err(|e| format!("write manifest: {e}"))?;
    for f in &m.files {
        let src = File::open(staging.join(&f.path)).map_err(|e| format!("{}: {e}", f.path))?;
        builder
            .append_data(&mut header(f.bytes, m.created_unix), &f.path, src)
            .map_err(|e| format!("write {}: {e}", f.path))?;
        super::crash_point("partial");
    }
    builder
        .into_inner()
        .map_err(|e| format!("finish archive: {e}"))
}

/// A file readable by its owner only (on Unix), truncated if it exists. Only
/// ever called inside a directory checked empty (restore).
fn create_private(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// A new file readable by its owner only (on Unix); fails if `path` exists,
/// a symbolic link included.
fn create_private_new(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Extract the archive `input` into the EMPTY directory `dir`, returning its
/// manifest. The input is read to its end, past tar's end marker, so a sealed
/// archive's last chunk is authenticated: a truncated one is refused.
pub(crate) fn extract_from<R: Read>(input: R, dir: &Path) -> Result<Manifest, String> {
    let mut tar = tar::Archive::new(input);
    let m = extract_entries(&mut tar, dir)?;
    let mut rest = tar.into_inner();
    std::io::copy(&mut rest, &mut std::io::sink()).map_err(|e| format!("read archive: {e}"))?;
    std::fs::write(
        dir.join(MANIFEST_PATH),
        serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write manifest: {e}"))?;
    Ok(m)
}

fn extract_entries<R: Read>(tar: &mut tar::Archive<R>, dir: &Path) -> Result<Manifest, String> {
    let mut entries = tar.entries().map_err(|e| format!("read archive: {e}"))?;
    let first = entries
        .next()
        .ok_or("the archive is empty")?
        .map_err(|e| format!("read archive: {e}"))?;
    let m = read_manifest(first)?;
    let mut expected: HashSet<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("read archive: {e}"))?;
        let path = entry_path(&entry)?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            return Err(format!("{path}: not a regular file"));
        }
        if !expected.remove(path.as_str()) {
            return Err(format!(
                "{path}: not listed in the manifest, or listed once and seen twice"
            ));
        }
        unpack_private(&mut entry, dir, &path)?;
    }
    if let Some(missing) = expected.iter().next() {
        return Err(format!(
            "the archive is missing {missing}, which its manifest lists"
        ));
    }
    Ok(m)
}

fn read_manifest<R: Read>(mut entry: tar::Entry<'_, R>) -> Result<Manifest, String> {
    if entry_path(&entry)? != MANIFEST_PATH {
        return Err(format!(
            "the first entry must be {MANIFEST_PATH}: not a MAE daemon backup"
        ));
    }
    if entry.header().size().unwrap_or(u64::MAX) > MANIFEST_MAX_BYTES {
        return Err("the manifest is implausibly large".into());
    }
    let mut buf = Vec::new();
    entry
        .read_to_end(&mut buf)
        .map_err(|e| format!("read manifest: {e}"))?;
    Manifest::parse(&buf)
}

fn entry_path<R: Read>(entry: &tar::Entry<'_, R>) -> Result<String, String> {
    let raw = entry.path_bytes();
    let path = std::str::from_utf8(&raw).map_err(|_| "archive path is not UTF-8".to_string())?;
    if path != MANIFEST_PATH {
        manifest::check_archive_path(path)?;
    }
    Ok(path.to_string())
}

/// Write the entry's bytes to `dir/path` with owner-only permissions.
fn unpack_private<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    dir: &Path,
    path: &str,
) -> Result<(), String> {
    let dst = dir.join(path);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut out = create_private(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::io::copy(entry, &mut out).map_err(|e| format!("extract {path}: {e}"))?;
    Ok(())
}
