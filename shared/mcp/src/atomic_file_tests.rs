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

    let result = commit(
        &path,
        Some(&meta),
        false,
        |w| w.write_all(b"replacement"),
        |tmp, to| {
            // The whole content was staged, and the target is still the old one.
            assert_eq!(fs::read_to_string(tmp)?, "replacement");
            assert_eq!(fs::read_to_string(to)?, "original");
            Err(io::Error::other("injected"))
        },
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
