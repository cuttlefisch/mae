//! #577: a save must not change what the file IS: its mode bits, its owner and
//! group where the process may set them, and whether the path is a link.

use super::Buffer;
use std::fs;

/// Windows has no mode bits; its read-only attribute must survive, unwritten.
#[cfg(windows)]
#[test]
fn save_of_a_read_only_file_fails_and_keeps_the_attribute() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, "keep\n").unwrap();
    let mut buf = Buffer::from_file(&path).unwrap();
    buf.insert_text_at(0, "lost? ");
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&path, perms.clone()).unwrap();

    assert!(buf.save().is_err());
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep\n");

    // Windows cannot delete a read-only file, so the directory's cleanup needs
    // this; the file is in a private temporary directory.
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&path, perms).unwrap();
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use std::path::Path;

    /// Open `path`, replace its first line with `text`, save.
    fn edit_and_save(path: &Path, text: &str) -> std::io::Result<Buffer> {
        let mut buf = Buffer::from_file(path)?;
        buf.insert_text_at(0, text);
        buf.save()?;
        Ok(buf)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn is_link(path: &Path) -> bool {
        fs::symlink_metadata(path).unwrap().file_type().is_symlink()
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn save_keeps_the_files_mode_bits() {
        let dir = tempfile::tempdir().unwrap();
        // Executables, secrets, shared and read-only files: narrower AND wider
        // than the 0644 a freshly created file gets.
        for m in [
            0o755, 0o700, 0o600, 0o640, 0o400, 0o444, 0o664, 0o666, 0o4755,
        ] {
            let path = dir.path().join(format!("f{m:o}"));
            fs::write(&path, "body\n").unwrap();
            chmod(&path, m);
            edit_and_save(&path, "new ").unwrap();
            assert_eq!(
                mode(&path),
                m,
                "mode changed by saving: {m:o} -> {:o}",
                mode(&path)
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), "new body\n");
        }
    }

    #[test]
    fn save_of_a_new_file_gets_the_default_mode() {
        let dir = tempfile::tempdir().unwrap();
        let control = dir.path().join("control");
        fs::File::create(&control).unwrap();

        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello\n");
        buf.set_file_path(dir.path().join("fresh"));
        buf.save().unwrap();

        assert_eq!(mode(&dir.path().join("fresh")), mode(&control));
    }

    #[test]
    fn save_through_a_symlink_writes_the_target_and_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("dotfiles");
        fs::create_dir(&repo).unwrap();
        let target = repo.join("bashrc");
        fs::write(&target, "export A=1\n").unwrap();
        chmod(&target, 0o600);
        let link = dir.path().join(".bashrc");
        symlink("dotfiles/bashrc", &link).unwrap();

        let buf = edit_and_save(&link, "# edited\n").unwrap();

        assert!(is_link(&link), "the link was replaced by a regular file");
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("dotfiles/bashrc"));
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "# edited\nexport A=1\n"
        );
        assert_eq!(mode(&target), 0o600);
        // ADR-003 layer 1 still sees through the link.
        assert!(!buf.check_disk_changed_by_hash());
        fs::write(&target, "changed elsewhere\n").unwrap();
        assert!(buf.check_disk_changed_by_hash());
    }

    #[test]
    fn save_follows_a_chain_of_relative_links_across_directories() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["a", "b", "c"] {
            fs::create_dir(dir.path().join(d)).unwrap();
        }
        let end = dir.path().join("c/real");
        fs::write(&end, "end\n").unwrap();
        chmod(&end, 0o755);
        symlink("../c/real", dir.path().join("b/mid")).unwrap();
        symlink("../b/mid", dir.path().join("a/first")).unwrap();

        edit_and_save(&dir.path().join("a/first"), "new ").unwrap();

        assert!(is_link(&dir.path().join("a/first")));
        assert!(is_link(&dir.path().join("b/mid")));
        assert_eq!(fs::read_to_string(&end).unwrap(), "new end\n");
        assert_eq!(mode(&end), 0o755);
    }

    /// Decision: a dangling link creates its target, as Vim and Emacs do, when
    /// the target's directory exists. Otherwise the save fails.
    #[test]
    fn save_through_a_dangling_link_creates_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        symlink("not-yet", &link).unwrap();
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "made\n");
        buf.set_file_path(link.clone());

        buf.save().unwrap();

        assert!(is_link(&link));
        assert_eq!(
            fs::read_to_string(dir.path().join("not-yet")).unwrap(),
            "made\n"
        );
    }

    #[test]
    fn save_refuses_a_link_it_cannot_follow_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        for (name, to) in [("nodir", "missing/file"), ("loop", "loop")] {
            let link = dir.path().join(name);
            symlink(to, &link).unwrap();
            let mut buf = Buffer::new();
            buf.insert_text_at(0, "x");
            buf.modified = true;
            buf.set_file_path(link.clone());

            assert!(buf.save().is_err(), "{name}");
            assert!(buf.modified, "{name}: a failed save must stay modified");
            assert_eq!(fs::read_link(&link).unwrap(), Path::new(to), "{name}");
        }
        assert_eq!(entries(dir.path()), ["loop", "nodir"]);
    }

    /// Renaming over a socket, FIFO or device would replace it with a regular
    /// file (as root, `/dev/null` itself).
    #[test]
    fn save_refuses_a_target_that_is_not_a_regular_file() {
        use std::os::unix::fs::FileTypeExt;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "x");
        buf.set_file_path(sock.clone());

        assert!(buf.save().is_err());
        assert!(fs::symlink_metadata(&sock).unwrap().file_type().is_socket());
    }

    #[test]
    fn save_into_a_read_only_directory_fails_without_touching_the_file() {
        // Root ignores directory permissions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("ro");
        fs::create_dir(&sub).unwrap();
        let path = sub.join("f");
        fs::write(&path, "keep\n").unwrap();
        let mut buf = Buffer::from_file(&path).unwrap();
        buf.insert_text_at(0, "lost? ");
        chmod(&sub, 0o555);

        let result = buf.save();
        chmod(&sub, 0o755);

        assert!(result.is_err());
        assert!(buf.modified);
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep\n");
        assert_eq!(entries(&sub), ["f"]);
    }

    /// A file shared with a group stays in that group. Needs a user with a
    /// second group; does nothing otherwise.
    #[test]
    fn save_keeps_the_files_group() {
        let mut groups = [0 as libc::gid_t; 256];
        let n = unsafe { libc::getgroups(groups.len() as _, groups.as_mut_ptr()) };
        let own = unsafe { libc::getegid() };
        let Some(&other) = groups[..n.max(0) as usize].iter().find(|&&g| g != own) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared");
        fs::write(&path, "x\n").unwrap();
        std::os::unix::fs::chown(&path, None, Some(other)).unwrap();
        chmod(&path, 0o660);

        edit_and_save(&path, "y").unwrap();

        assert_eq!(fs::metadata(&path).unwrap().gid(), other);
        assert_eq!(mode(&path), 0o660);
    }

    /// Crash recovery writes the buffer's text somewhere else: a secret must
    /// not become readable there.
    #[test]
    fn swap_file_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let swaps = dir.path().join("swap");
        let swap = crate::swap::write_swap(
            &dir.path().join("secrets.env"),
            &ropey::Rope::from_str("TOKEN=abc\n"),
            Some(&swaps),
        )
        .unwrap();
        assert_eq!(mode(&swap), 0o600);
    }

    /// The write-through makes a link and its target one file, so they must
    /// take one advisory lock (ADR-003 layer 2).
    #[test]
    fn a_linked_file_is_locked_beside_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let target = repo.join("rc");
        fs::write(&target, "x").unwrap();
        let link = dir.path().join("rc");
        symlink(&target, &link).unwrap();

        let mut editor = crate::Editor::new();
        editor.acquire_file_lock(&link);
        assert!(
            repo.join(".rc.mae.lock").exists(),
            "no lock beside the target"
        );
        editor.release_file_lock(&link);
        assert!(!repo.join(".rc.mae.lock").exists());
    }

    /// The link is retargeted while the file is open: the lock taken beside
    /// the old target is the one released, and the editor forgets it.
    #[test]
    fn a_lock_is_released_where_it_was_taken_after_the_link_moves() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            fs::create_dir(dir.path().join(name)).unwrap();
            fs::write(dir.path().join(name).join("rc"), "x").unwrap();
        }
        let link = dir.path().join("rc");
        symlink("a/rc", &link).unwrap();

        let mut editor = crate::Editor::new();
        editor.acquire_file_lock(&link);
        assert!(dir.path().join("a/.rc.mae.lock").exists());
        fs::remove_file(&link).unwrap();
        symlink("b/rc", &link).unwrap();
        editor.release_file_lock(&link);

        assert!(
            !dir.path().join("a/.rc.mae.lock").exists(),
            "the lock taken at open stayed behind"
        );
        assert!(editor.locked_files.is_empty());
    }

    /// A dangling link into a `.mae` directory is config: writing to it (a save,
    /// or the agent's `create_file`) creates the config file it names.
    #[test]
    fn a_dangling_link_into_project_config_is_protected() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".mae")).unwrap();
        let link = dir.path().join("innocent.txt");
        symlink(".mae/init.scm", &link).unwrap();
        assert!(crate::workspace_trust::is_protected_config_path(&link));
        // Through a second link too.
        let outer = dir.path().join("outer.txt");
        symlink("innocent.txt", &outer).unwrap();
        assert!(crate::workspace_trust::is_protected_config_path(&outer));
    }
}
