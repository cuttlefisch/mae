//! Ownership checks for the editor's MCP sockets and PSK files.
//!
//! The sockets live in `/tmp`, where any local account can create a
//! `mae-<pid>.sock` of its own, so a name proves nothing: the owner does.
//! `/tmp` is sticky, so another account cannot replace an entry of ours after
//! it passed a check here.
//!
//! `me` is the current uid, passed in so tests can play a different account.
//! Windows uses named pipes (ADR-066), not filesystem sockets: every check
//! passes there and nothing changes.

use std::io;
use std::path::Path;

/// The effective uid of this process (0 where there are no uids).
pub fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// True when the entry at `path` itself (a symlink is never followed) belongs
/// to `me` and is neither a symlink nor a directory. Gates what a client
/// connects to and what startup cleanup deletes.
pub fn is_owned_entry(path: &Path, me: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        path.symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_symlink() && !m.file_type().is_dir() && m.uid() == me)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, me);
        true
    }
}

/// True when `path` is a PSK file a client may use: [`is_owned_entry`], a
/// regular file, and no access for group or others.
pub fn is_private_file(path: &Path, me: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        is_owned_entry(path, me)
            && path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o077 == 0)
    }
    #[cfg(not(unix))]
    {
        is_owned_entry(path, me)
    }
}

/// Fail if something at `path` belongs to another account. Nothing there, or an
/// entry of ours (a symlink included: callers replace by rename, which never
/// follows it), passes.
pub fn refuse_foreign(path: &Path, me: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match path.symlink_metadata() {
            Ok(m) if m.uid() != me => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is owned by another user", path.display()),
            )),
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, me);
        Ok(())
    }
}

/// Write the per-process PSK: refused over another account's entry, created
/// 0600 in a fresh `O_EXCL` temporary and renamed into place, so a planted
/// symlink or file never receives the secret.
pub fn write_psk(path: &Path, psk: &str) -> io::Result<()> {
    refuse_foreign(path, current_uid())?;
    crate::keystore::write_secure_atomic(path, psk)
}

#[cfg(all(test, unix))]
#[path = "socket_owner_tests.rs"]
mod tests;
