use super::*;

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A crash or failure between writing the temporary and renaming it.
#[test]
fn a_failed_rename_leaves_the_original_and_no_temporary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, "original").unwrap();
    let meta = fs::metadata(&path).unwrap();

    struct RenameFails;
    impl Disk for RenameFails {
        fn rename(&self, tmp: &Path, to: &Path) -> io::Result<()> {
            // The whole content was staged, and the target is still the old one.
            assert_eq!(fs::read_to_string(tmp)?, "replacement");
            assert_eq!(fs::read_to_string(to)?, "original");
            Err(io::Error::other("injected"))
        }
    }

    let result = commit(
        &path,
        Some(&meta),
        false,
        Way::Rename,
        |w| w.write_all(b"replacement"),
        &RenameFails,
    );

    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert_eq!(entries(dir.path()), ["f"]);
}

/// Disk full part-way through: more than the buffer, so bytes reached disk.
#[test]
fn a_failed_write_leaves_the_original_and_no_temporary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, "original").unwrap();

    for write in [write_atomic, replace_atomic, replace_private_atomic] {
        let result = write(&path, |w: &mut dyn Write| {
            w.write_all(&vec![b'x'; 1 << 20])?;
            Err(io::Error::other("disk full"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(entries(dir.path()), ["f"]);
    }
}

/// A name near the filesystem's limit is still writable.
#[cfg(unix)]
#[test]
fn a_long_file_name_can_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("n".repeat(250));
    write_atomic(&path, |w| w.write_all(b"ok")).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "ok");
}

/// The in-place copy: what survives when it fails, and what it checks first.
#[cfg(unix)]
mod in_place {
    use super::*;
    use std::cell::RefCell;

    /// Records each step; the copy stops part-way and the rename that would
    /// keep the temporary can be made to fail too.
    #[derive(Default)]
    struct Faulty {
        copy_fails: bool,
        rename_fails: bool,
        steps: RefCell<Vec<&'static str>>,
    }

    impl Disk for Faulty {
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.steps.borrow_mut().push("rename");
            if self.rename_fails {
                return Err(io::Error::other("rename refused"));
            }
            fs::rename(from, to)
        }

        fn copy(&self, from: &mut fs::File, to: &mut fs::File) -> io::Result<u64> {
            self.steps.borrow_mut().push("copy");
            if self.copy_fails {
                to.write_all(b"ha")?;
                return Err(io::Error::other("disk full"));
            }
            io::copy(from, to)
        }

        fn sync_dir(&self, _: &Path) {
            self.steps.borrow_mut().push("sync_dir");
        }
    }

    fn save_in_place(path: &Path, content: &str, disk: &Faulty) -> io::Result<()> {
        let meta = fs::metadata(path).unwrap();
        commit(
            path,
            Some(&meta),
            false,
            Way::InPlace,
            |w| w.write_all(content.as_bytes()),
            disk,
        )
    }

    /// Once the copy has started the temporary may be the only complete copy,
    /// so no later failure removes it.
    #[test]
    fn a_partial_copy_never_loses_the_new_content() {
        for rename_fails in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("f");
            fs::write(&path, "original").unwrap();
            let disk = Faulty {
                copy_fails: true,
                rename_fails,
                ..Faulty::default()
            };
            let new = format!("the whole new content ({rename_fails})");

            let err = save_in_place(&path, &new, &disk).unwrap_err().to_string();

            let kept: Vec<String> = entries(dir.path())
                .into_iter()
                .filter(|n| n != "f")
                .collect();
            assert_eq!(kept.len(), 1, "rename_fails={rename_fails}: {kept:?}");
            assert_eq!(fs::read_to_string(dir.path().join(&kept[0])).unwrap(), new);
            assert!(err.contains(&kept[0]), "the error must name it: {err}");
        }
    }

    /// The temporary's directory entry is durable before the target changes.
    #[test]
    fn the_directory_is_flushed_before_the_copy_begins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, "original").unwrap();
        let disk = Faulty::default();

        save_in_place(&path, "new", &disk).unwrap();

        let steps = disk.steps.borrow();
        assert_eq!(steps[..2], ["sync_dir", "copy"], "{steps:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(entries(dir.path()), ["f"]);
    }

    /// Another file put at the name after it was inspected is not written.
    #[test]
    fn a_file_swapped_in_during_the_save_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        let aside = dir.path().join("aside");
        fs::write(&path, "original").unwrap();
        let meta = fs::metadata(&path).unwrap();
        let disk = Faulty::default();

        let result = commit(
            &path,
            Some(&meta),
            false,
            Way::InPlace,
            |w| {
                // Kept under another name, so its inode number is not reused.
                fs::rename(&path, &aside)?;
                fs::write(&path, "someone else's")?;
                w.write_all(b"new")
            },
            &disk,
        );

        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "someone else's");
        assert_eq!(fs::read_to_string(&aside).unwrap(), "original");
        assert_eq!(entries(dir.path()), ["aside", "f"]);
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
    }

    /// While the content is being written, nobody else can read it.
    #[test]
    fn the_temporary_is_owner_only_while_being_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let fresh = dir.path().join("fresh-private");

        for (write, target) in [
            (write_atomic as fn(&Path, _) -> _, &path),
            (replace_atomic, &path),
            (replace_private_atomic, &fresh),
        ] {
            write(target, |w: &mut dyn Write| {
                let temps: Vec<_> = entries(dir.path())
                    .into_iter()
                    .filter(|n| n.starts_with(".mae-save-"))
                    .collect();
                assert_eq!(temps.len(), 1);
                assert_eq!(mode(&dir.path().join(&temps[0])) & 0o077, 0);
                w.write_all(b"new")
            })
            .unwrap();
        }
        assert_eq!(mode(&path), 0o644);
        assert_eq!(mode(&fresh), 0o600);
    }

    /// A destination something else chose: the link is replaced, its target is
    /// neither written nor read, and the link's own 0777 is not copied.
    #[test]
    fn replace_never_writes_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        for write in [replace_atomic, replace_private_atomic] {
            let victim = dir.path().join("victim");
            fs::write(&victim, "untouched").unwrap();
            let link = dir.path().join("out");
            let _ = fs::remove_file(&link);
            symlink(&victim, &link).unwrap();

            write(&link, |w: &mut dyn Write| w.write_all(b"new")).unwrap();

            assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
            assert!(fs::symlink_metadata(&link).unwrap().is_file());
            assert_eq!(mode(&link) & 0o022, 0);
        }
    }

    /// Every mode, every outcome of keeping owner and group: nobody gains a
    /// permission they did not have on the old file.
    #[test]
    fn carried_mode_never_widens_access() {
        for old in 0..=0o7777u32 {
            for same_owner in [true, false] {
                for same_group in [true, false] {
                    let new = carried_mode(0o100_000 | old, same_owner, same_group);
                    assert_eq!(new & 0o1707, old & 0o1707, "{old:o}");
                    if same_owner {
                        assert_eq!(new & 0o4000, old & 0o4000);
                    } else {
                        assert_eq!(new & 0o4000, 0, "{old:o}: setuid changed hands");
                    }
                    if same_group {
                        assert_eq!(new & 0o2070, old & 0o2070);
                    } else {
                        assert_eq!(new & 0o2000, 0, "{old:o}: setgid changed hands");
                        assert_eq!((new >> 3) & 7, old & 7, "{old:o}");
                    }
                }
            }
        }
    }

    /// `fs.protected_symlinks`, case by case: another user's link in a
    /// sticky world-writable directory (`/tmp`) is not followed, and nothing
    /// else changes.
    #[test]
    fn may_follow_matches_the_kernels_protected_symlinks_rule() {
        let (me, other, root) = (1000, 1001, 0);
        // (link owner, directory owner, directory mode, follower, allowed)
        let cases = [
            (other, root, 0o1777, me, false),   // planted in /tmp
            (other, root, 0o1777, root, false), // root is held to it too
            (other, me, 0o1777, me, false),     // planted in my own 1777 directory
            (other, root, 0o1003, me, false),   // sticky and o+w is all it takes
            (me, root, 0o1777, me, true),       // my own link in /tmp
            (root, root, 0o1777, me, true),     // the directory owner's link
            (other, other, 0o1777, me, true),   // likewise, a user-owned directory
            (other, root, 0o0777, me, true),    // world-writable, not sticky
            (other, root, 0o1775, me, true),    // sticky, not world-writable
            (other, me, 0o0700, me, true),      // an ordinary private directory
        ];
        for (link, dir, mode, follower, allowed) in cases {
            assert_eq!(
                may_follow(link, dir, 0o040_000 | mode, follower),
                allowed,
                "link {link}, dir {dir} {mode:o}, follower {follower}"
            );
        }
    }

    /// A real sticky world-writable directory: links its owner made are
    /// followed whoever follows them, and so are the follower's own.
    #[test]
    fn a_link_in_a_sticky_world_writable_directory_is_followed_when_allowed() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
        let target = dir.path().join("t");
        let link = shared.join("l");
        symlink(&target, &link).unwrap();
        let me = fs::symlink_metadata(&link).unwrap().uid();

        assert_eq!(follow_links_as(&link, me).unwrap(), target);
        // Another follower: the link's owner is the directory's owner.
        assert_eq!(follow_links_as(&link, me.wrapping_add(1)).unwrap(), target);
        write_atomic(&link, |w| w.write_all(b"via link")).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "via link");
    }

    /// The attack itself, where the system has a root-owned sticky `/tmp`: a
    /// link someone else planted there is not followed, so a save to that
    /// name cannot write the victim's file.
    #[test]
    fn a_foreign_link_in_a_sticky_world_writable_directory_is_not_followed() {
        use std::os::unix::fs::MetadataExt;
        let tmp = Path::new("/tmp");
        let Ok(meta) = fs::metadata(tmp) else {
            eprintln!("skipped: no /tmp");
            return;
        };
        let me = fs::metadata(std::env::temp_dir()).map_or(0, |m| m.uid());
        if meta.mode() & 0o1002 != 0o1002 || meta.uid() == me {
            eprintln!("skipped: /tmp is not a sticky world-writable directory of another user");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        fs::write(&victim, "untouched").unwrap();
        let link = tmp.join(format!(
            ".mae-protected-symlink-test-{}-{:x}",
            std::process::id(),
            rand::Rng::next_u64(&mut rand::rng())
        ));
        symlink(&victim, &link).unwrap();
        struct Remove<'a>(&'a Path);
        impl Drop for Remove<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let _remove = Remove(&link);
        let planter = fs::symlink_metadata(&link).unwrap().uid();
        // Followed as someone who is neither the planter nor /tmp's owner.
        let follower = (1..u32::MAX)
            .find(|u| *u != planter && *u != meta.uid())
            .unwrap();

        let err = follow_links_as(&link, follower).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(follow_links_as(&link, planter).unwrap(), victim);
        assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
    }

    fn ino(path: &Path) -> (u64, u64) {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).unwrap();
        (m.dev(), m.ino())
    }

    /// A file with a second hard link is rewritten in place: renaming a new
    /// inode over it would split the two names, leaving the other with the
    /// old content.
    #[test]
    fn a_hard_linked_file_is_written_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, "old content, longer than the new").unwrap();
        fs::set_permissions(&a, fs::Permissions::from_mode(0o640)).unwrap();
        fs::hard_link(&a, &b).unwrap();
        let before = ino(&a);

        write_atomic(&a, |w| w.write_all(b"new")).unwrap();

        assert_eq!(ino(&a), before, "a new inode replaced the file");
        assert_eq!(fs::read_to_string(&b).unwrap(), "new", "the other link");
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        assert_eq!(mode(&a), 0o640);
        let temps: Vec<_> = entries(dir.path())
            .into_iter()
            .filter(|n| n.starts_with(".mae-save-"))
            .collect();
        assert!(temps.is_empty(), "{temps:?}");
    }

    /// A destination something else chose, hard-linked to another file (a
    /// trust list, say): the name is replaced and the other file untouched,
    /// as for a symbolic link.
    #[test]
    fn replace_never_writes_through_a_hard_link() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        fs::write(&victim, "untouched").unwrap();
        let out = dir.path().join("out");
        fs::hard_link(&victim, &out).unwrap();

        replace_atomic(&out, |w| w.write_all(b"new")).unwrap();

        assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
        assert_eq!(fs::read_to_string(&out).unwrap(), "new");
        assert_ne!(ino(&out), ino(&victim));
    }

    /// Replacing a file with an ACL drops the ACL (the name gets a new inode),
    /// and its group bits, which are the ACL's mask, are not handed to the
    /// owning group. Skipped where `setfacl` is missing or unsupported.
    #[cfg(target_os = "linux")]
    #[test]
    fn replace_gives_an_acl_files_group_no_more_than_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acl");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let me = unsafe { libc::geteuid() };
        let set = std::process::Command::new("setfacl")
            .arg("-m")
            .arg(format!("u:{me}:rw"))
            .arg(&path)
            .output();
        if !set.is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: setfacl unavailable or unsupported here");
            return;
        }
        assert_eq!(mode(&path), 0o660, "the mask shows in the group bits");

        replace_atomic(&path, |w| w.write_all(b"new")).unwrap();

        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    /// A file with an extended attribute, or an ACL, is rewritten in place,
    /// keeping both. With an ACL the group bits are the ACL's mask, so a new
    /// inode given that mode and no ACL hands the owning group what only a
    /// named user had. Skipped where the filesystem or the tools are missing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_with_an_acl_or_extended_attributes_is_written_in_place() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();

        let tagged = dir.path().join("tagged");
        fs::write(&tagged, "old").unwrap();
        let c = std::ffi::CString::new(tagged.as_os_str().as_bytes()).unwrap();
        let set = unsafe {
            libc::setxattr(
                c.as_ptr(),
                c"user.mae-test".as_ptr(),
                b"1".as_ptr().cast(),
                1,
                0,
            )
        };
        if set == 0 {
            let before = ino(&tagged);
            write_atomic(&tagged, |w| w.write_all(b"new")).unwrap();
            assert_eq!(ino(&tagged), before, "xattr: a new inode replaced the file");
            assert!(has_extended_attributes(&tagged));
            assert_eq!(fs::read_to_string(&tagged).unwrap(), "new");
        } else {
            eprintln!("skipped xattr case: {}", io::Error::last_os_error());
        }

        let acl = dir.path().join("acl");
        fs::write(&acl, "old").unwrap();
        fs::set_permissions(&acl, fs::Permissions::from_mode(0o600)).unwrap();
        let me = unsafe { libc::geteuid() };
        let setfacl = std::process::Command::new("setfacl")
            .arg("-m")
            .arg(format!("u:{me}:rw"))
            .arg(&acl)
            .output();
        match setfacl {
            Ok(out) if out.status.success() => {
                let mask = mode(&acl);
                let before = ino(&acl);
                write_atomic(&acl, |w| w.write_all(b"new")).unwrap();
                assert_eq!(ino(&acl), before, "acl: a new inode replaced the file");
                assert_eq!(mode(&acl), mask);
                assert!(has_extended_attributes(&acl), "the ACL was lost");
                assert_eq!(fs::read_to_string(&acl).unwrap(), "new");
            }
            _ => eprintln!("skipped ACL case: setfacl unavailable or unsupported here"),
        }
    }

    /// Nothing marked: the save still replaces the file atomically, by rename.
    #[test]
    fn a_plain_file_is_still_replaced_by_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain");
        fs::write(&path, "old").unwrap();
        let before = ino(&path);
        write_atomic(&path, |w| w.write_all(b"new")).unwrap();
        assert_ne!(ino(&path), before);
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn follow_links_reads_a_relative_target_from_the_links_real_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("real/sub")).unwrap();
        symlink("real/sub", root.join("alias")).unwrap();
        // `..` from alias/ is real/, not the root.
        symlink("../t", root.join("real/sub/link")).unwrap();

        write_atomic(&root.join("alias/link"), |w| w.write_all(b"here")).unwrap();

        assert_eq!(fs::read_to_string(root.join("real/t")).unwrap(), "here");
        assert!(!root.join("t").exists());
    }
}
