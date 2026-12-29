//! Replace a file's content atomically without changing what the file is.
//!
//! Writing a temporary and renaming it over the target makes a NEW file: left
//! alone it has default permissions and the writer's ownership, and it
//! replaces a symlink instead of writing through it (#577). This is the one
//! implementation of that write for everything that rewrites a user's file:
//!
//! - [`write_atomic`] edits "this file": links are followed to their final
//!   target (Vim's `backupcopy`, Emacs' `file-precious-flag` care for the
//!   same), and the mode bits, and the owner and group where the process may
//!   set them, carry over.
//! - [`replace_atomic`] replaces "this path": a link there is replaced, never
//!   written through (for destinations something else may have chosen).
//! - [`replace_private_atomic`] is [`replace_atomic`], owner-only.
//!
//! Each is all-or-nothing: on any error the old file is as it was. A crash
//! between create and rename can leave a `.mae-save-*.tmp` beside the target.
//!
//! A file with another hard link, an ACL or another extended attribute is
//! instead rewritten in place (Vim's `backupcopy=auto`): the content is staged
//! in the temporary first, then copied into the original inode. That copy is
//! not atomic; a failure part-way keeps the new content beside the file.
//!
//! A link someone else planted in a sticky world-writable directory is not
//! followed (the kernel's `fs.protected_symlinks`).
//!
//! @ai-caution: [security] The temporary is created `create_new` under an
//! unpredictable name, and is owner-only until the content is written whenever
//! it replaces an existing file. Never create it at the default mode and
//! narrow it afterwards.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Linux's own limit (`MAXSYMLINKS`).
const MAX_LINKS: usize = 40;

/// Where a write to `path` lands: the end of the chain of symbolic links at
/// `path`, or `path` itself when it is not a link. A dangling link resolves to
/// the file it names, which a write creates. Links in the directory part need
/// no help: the OS follows them.
pub fn follow_links(path: &Path) -> io::Result<PathBuf> {
    #[cfg(unix)]
    let follower = unsafe { libc::geteuid() };
    #[cfg(not(unix))]
    let follower = 0;
    follow_links_as(path, follower)
}

/// [`follow_links`] as the user `follower` (a test stands in for another).
fn follow_links_as(path: &Path, follower: u32) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..=MAX_LINKS {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                #[cfg(unix)]
                refuse_a_protected_link(&current, &meta, follower)?;
                #[cfg(not(unix))]
                let _ = (&meta, follower);
                let to = fs::read_link(&current)?;
                current = if to.is_absolute() {
                    to
                } else {
                    link_dir(&current)?.join(to)
                };
            }
            // Missing, or not a link. Any other error surfaces at the write.
            _ => return Ok(current),
        }
    }
    Err(io::Error::other(format!(
        "too many levels of symbolic links: {}",
        path.display()
    )))
}

/// The kernel's `fs.protected_symlinks` rule, applied whether or not that
/// sysctl is on: in a sticky world-writable directory (`/tmp`), a link is
/// followed only by its owner, or when the directory's owner made it. Without
/// it, another user plants `/tmp/notes.txt -> ~/.bashrc` and a save to that
/// name writes the victim's file.
#[cfg(unix)]
fn refuse_a_protected_link(link: &Path, meta: &fs::Metadata, follower: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dir = fs::metadata(parent_of(link))?;
    if may_follow(meta.uid(), dir.uid(), dir.mode(), follower) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "not following {}: another user's link in a sticky world-writable directory",
            link.display()
        ),
    ))
}

/// The kernel's `may_follow_link`, on the numbers alone.
#[cfg(unix)]
fn may_follow(link_uid: u32, dir_uid: u32, dir_mode: u32, follower: u32) -> bool {
    const STICKY_AND_WORLD_WRITABLE: u32 = 0o1002;
    link_uid == follower
        || dir_mode & STICKY_AND_WORLD_WRITABLE != STICKY_AND_WORLD_WRITABLE
        || link_uid == dir_uid
}

/// The directory a relative link target is read from. On unix the kernel uses
/// the link's REAL directory, which matters when the target starts with `..`.
/// Windows reads it lexically, and a canonical (`\\?\`) path would take `..`
/// literally.
fn link_dir(link: &Path) -> io::Result<PathBuf> {
    #[cfg(unix)]
    return parent_of(link).canonicalize();
    #[cfg(not(unix))]
    return Ok(parent_of(link).to_path_buf());
}

/// Rewrite the file `path` names (following links) with what `write` produces.
/// A file that does not exist yet is created with the default permissions.
pub fn write_atomic(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let target = follow_links(path)?;
    let existing = match fs::metadata(&target) {
        // Renaming over a device, FIFO or socket would destroy it.
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a regular file: {}", target.display()),
            ))
        }
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let way = match &existing {
        Some(meta) if must_keep_inode(&target, meta) => Way::InPlace,
        _ => Way::Rename,
    };
    commit(&target, existing.as_ref(), false, way, write, &RealDisk)
}

/// Put a file holding what `write` produces at `path` itself. A regular file
/// already there hands on its permissions; a link, symbolic or hard, is
/// replaced and hands on nothing (its other names keep the old content).
pub fn replace_atomic(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let existing = fs::symlink_metadata(path).ok().filter(|m| m.is_file());
    let way = match &existing {
        Some(_) if has_acl(path) => Way::RenameNarrowingGroup,
        _ => Way::Rename,
    };
    commit(path, existing.as_ref(), false, way, write, &RealDisk)
}

/// [`replace_atomic`], but the file is readable by its owner only.
pub fn replace_private_atomic(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    commit(path, None, true, Way::Rename, write, &RealDisk)
}

/// How the content reaches the target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    /// Rename the temporary over it, carrying the old file's permissions.
    Rename,
    /// [`Way::Rename`] over a file with an ACL. Its group bits are the ACL's
    /// mask, so the group gets no more than everyone else had.
    RenameNarrowingGroup,
    /// Copy into the old inode, which a new one would lose links or
    /// attributes from ([`must_keep_inode`]).
    InPlace,
}

/// The filesystem steps of a commit that a test can fail or observe.
trait Disk {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    /// The in-place copy of the temporary into the target (Unix only: elsewhere
    /// a save always renames).
    #[cfg(unix)]
    fn copy(&self, from: &mut fs::File, to: &mut fs::File) -> io::Result<u64> {
        io::copy(from, to)
    }

    /// Make the directory's entries durable. Best effort: not every platform
    /// or filesystem can flush a directory.
    fn sync_dir(&self, dir: &Path) {
        #[cfg(unix)]
        if let Ok(dir) = fs::File::open(dir) {
            let _ = dir.sync_all();
        }
        #[cfg(not(unix))]
        let _ = dir;
    }
}

struct RealDisk;
impl Disk for RealDisk {}

fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// A name no other write uses. Short and independent of the target's name, so
/// a target near the filename length limit can still be saved.
fn temp_path(target: &Path) -> PathBuf {
    use rand::Rng;
    parent_of(target).join(format!(
        ".mae-save-{}.{:016x}.tmp",
        std::process::id(),
        rand::rng().next_u64()
    ))
}

/// Write the temporary, give it its permissions, flush it, rename it over
/// `target`.
fn commit(
    target: &Path,
    existing: Option<&fs::Metadata>,
    private: bool,
    way: Way,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    disk: &impl Disk,
) -> io::Result<()> {
    if target.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no file name",
        ));
    }
    // Windows has no mode bits; the read-only attribute is its one permission
    // here, and a read-only file is not rewritten.
    #[cfg(not(unix))]
    if existing.is_some_and(|m| m.permissions().readonly()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is read-only",
        ));
    }

    let in_place = way == Way::InPlace && existing.is_some();
    let tmp = temp_path(target);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if private || existing.is_some() {
            0o600
        } else {
            0o666 // narrowed by the umask, as for any new file
        });
    }
    #[cfg(not(unix))]
    let _ = (private, in_place, way);
    let file = options.open(&tmp)?;

    let staged = (|| {
        let mut out = io::BufWriter::new(file);
        write(&mut out)?;
        let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        // After the content: a write by a non-owner clears setuid/setgid.
        // Not when copying in place: the temporary stays owner-only, since
        // an ACL's mask in the group bits would widen it.
        #[cfg(unix)]
        if let Some(meta) = existing.filter(|_| !in_place) {
            carry_ownership_and_mode(&file, meta, way == Way::RenameNarrowingGroup)?;
        }
        file.sync_all()
    })();
    if staged.is_err() {
        let _ = fs::remove_file(&tmp);
        return staged;
    }
    match existing {
        // Removes the temporary itself, and only while that is safe.
        #[cfg(unix)]
        Some(meta) if in_place => copy_into(&tmp, target, meta, disk)?,
        _ => {
            if let Err(e) = disk.rename(&tmp, target) {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
    // The rename is durable only once the directory is flushed.
    disk.sync_dir(parent_of(target));
    Ok(())
}

/// Whether a save must rewrite this inode rather than rename a new one over
/// it, as Vim's `backupcopy=auto` and Emacs's `backup-by-copying-when-linked`
/// decide: another hard link would keep the old content, and an ACL or an
/// extended attribute would be lost. With an ACL the group bits are its mask,
/// so a new inode given that mode hands the owning group what only a named
/// user had.
#[cfg(unix)]
fn must_keep_inode(target: &Path, meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() > 1 || has_extended_attributes(target)
}

#[cfg(not(unix))]
fn must_keep_inode(_target: &Path, _meta: &fs::Metadata) -> bool {
    false
}

/// Any extended attribute (POSIX ACLs are `system.posix_acl_access`), except
/// the SELinux label, which every file on such a system has and which policy
/// gives a new file in the same directory anyway.
#[cfg(target_os = "linux")]
fn has_extended_attributes(path: &Path) -> bool {
    attributes_any(path, |attr| attr != b"security.selinux")
}

#[cfg(target_os = "linux")]
fn has_acl(path: &Path) -> bool {
    attributes_any(path, |attr| attr == b"system.posix_acl_access")
}

/// Does `path` itself (not a link's target) carry an attribute `pick` names?
/// Too many to list counts as yes; no support for attributes as no.
#[cfg(target_os = "linux")]
fn attributes_any(path: &Path, pick: impl Fn(&[u8]) -> bool) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut list = vec![0u8; 1024];
    let len = unsafe { libc::llistxattr(name.as_ptr(), list.as_mut_ptr().cast(), list.len()) };
    if len < 0 {
        return io::Error::last_os_error().raw_os_error() == Some(libc::ERANGE);
    }
    list[..len as usize]
        .split(|b| *b == 0)
        .any(|attr| !attr.is_empty() && pick(attr))
}

/// Elsewhere only hard links are detected: macOS ACLs are not attributes, and
/// its `com.apple.*` attributes are on most files.
#[cfg(all(unix, not(target_os = "linux")))]
fn has_extended_attributes(_path: &Path) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
fn has_acl(_path: &Path) -> bool {
    false
}

/// Copy the finished temporary into `target`'s own inode. The original is
/// opened without following a link and must still be the file `expected`
/// describes, or nothing is written. A failure part-way leaves `target`
/// partly written: the new content is then kept beside it, and the error
/// names where.
///
/// @ai-caution: [data-loss] Once the copy has started the temporary may be
/// the only complete copy. Nothing removes it until the copy has succeeded.
#[cfg(unix)]
fn copy_into(
    tmp: &Path,
    target: &Path,
    expected: &fs::Metadata,
    disk: &impl Disk,
) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let opened = (|| {
        let from = fs::File::open(tmp)?;
        let to = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(target)?;
        let now = to.metadata()?;
        if (now.dev(), now.ino()) != (expected.dev(), expected.ino()) {
            return Err(io::Error::other(format!(
                "{} was replaced while being saved",
                target.display()
            )));
        }
        Ok((from, to))
    })();
    let (mut from, mut to) = match opened {
        Ok(files) => files,
        Err(e) => {
            let _ = fs::remove_file(tmp);
            return Err(e);
        }
    };
    // The temporary's own name must survive a power loss during the copy.
    disk.sync_dir(parent_of(target));
    let copied = (|| {
        let len = disk.copy(&mut from, &mut to)?;
        to.set_len(len)?;
        to.sync_all()
    })();
    if let Err(e) = copied {
        let kept = parent_of(target).join(format!(
            ".mae-unsaved-{}.{:016x}",
            std::process::id(),
            rand::Rng::next_u64(&mut rand::rng())
        ));
        let left = match disk.rename(tmp, &kept) {
            Ok(()) => kept.as_path(),
            Err(_) => tmp,
        };
        return Err(io::Error::new(
            e.kind(),
            format!(
                "{e}: {} may be partly written; the new content is in {}",
                target.display(),
                left.display()
            ),
        ));
    }
    let _ = fs::remove_file(tmp);
    Ok(())
}

#[cfg(unix)]
fn carry_ownership_and_mode(
    file: &fs::File,
    old: &fs::Metadata,
    narrow_group: bool,
) -> io::Result<()> {
    use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};
    // Only root can give a file away; a group member can still keep the group.
    if fchown(file, Some(old.uid()), Some(old.gid())).is_err() {
        let _ = fchown(file, None, Some(old.gid()));
    }
    let new = file.metadata()?;
    let same_group = new.gid() == old.gid() && !narrow_group;
    let mode = carried_mode(old.mode(), new.uid() == old.uid(), same_group);
    file.set_permissions(fs::Permissions::from_mode(mode))
}

/// The mode the new file gets. When an owner or group could not be kept, the
/// bits that referred to it must not pass to someone else: no setuid/setgid
/// for a different user/group, and a different group gets no more than
/// everyone else already had.
#[cfg(unix)]
fn carried_mode(old: u32, same_owner: bool, same_group: bool) -> u32 {
    let mut mode = old & 0o7777;
    if !same_owner {
        mode &= !0o4000;
    }
    if !same_group {
        let others = mode & 0o007;
        mode &= !0o2070;
        mode |= others << 3;
    }
    mode
}

#[cfg(test)]
#[path = "atomic_file_tests.rs"]
mod tests;
