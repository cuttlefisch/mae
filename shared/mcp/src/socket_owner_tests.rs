//! Attacker cases for the MCP socket / PSK ownership checks, on real files.

use super::*;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

fn file_with_mode(path: &Path, mode: u32) {
    std::fs::write(path, b"secret").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A file some other account really owns. `None` when the tests run as root.
fn foreign_file() -> Option<&'static Path> {
    let path = Path::new("/etc/passwd");
    (path.symlink_metadata().unwrap().uid() != current_uid()).then_some(path)
}

#[test]
fn only_an_entry_of_the_given_user_is_owned() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mae-1.sock");
    std::os::unix::net::UnixListener::bind(&path).unwrap();
    let me = current_uid();
    assert!(is_owned_entry(&path, me));
    for other in [me.wrapping_add(1), me.wrapping_add(1000)] {
        assert!(!is_owned_entry(&path, other), "{other}");
    }
    if let Some(foreign) = foreign_file() {
        assert!(!is_owned_entry(foreign, me));
    }
}

#[test]
fn a_symlink_a_directory_and_a_missing_path_are_never_owned_entries() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    file_with_mode(&target, 0o600);
    let link = dir.path().join("mae-1.sock");
    symlink(&target, &link).unwrap();
    for path in [link, dir.path().to_path_buf(), dir.path().join("absent")] {
        assert!(!is_owned_entry(&path, current_uid()), "{path:?}");
    }
}

#[test]
fn a_psk_readable_or_writable_by_others_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mae-1.psk");
    let me = current_uid();
    for bits in [0o040, 0o020, 0o010, 0o004, 0o002, 0o001] {
        file_with_mode(&path, 0o600 | bits);
        assert!(!is_private_file(&path, me), "{bits:o}");
    }
    for mode in [0o600, 0o400] {
        file_with_mode(&path, mode);
        assert!(is_private_file(&path, me), "{mode:o}");
        assert!(!is_private_file(&path, me.wrapping_add(1)), "{mode:o}");
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn a_symlinked_psk_is_refused_even_when_its_target_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    file_with_mode(&target, 0o600);
    let link = dir.path().join("mae-1.psk");
    symlink(&target, &link).unwrap();
    assert!(!is_private_file(&link, current_uid()));
}

#[test]
fn writing_the_psk_never_follows_a_planted_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    file_with_mode(&target, 0o644);
    let path = dir.path().join("mae-1.psk");
    symlink(&target, &path).unwrap();

    write_psk(&path, "fresh").unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"secret");
    let meta = path.symlink_metadata().unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "fresh");
}

#[test]
fn another_users_path_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let me = current_uid();
    let path = dir.path().join("mae-1.sock");
    refuse_foreign(&path, me).unwrap();
    file_with_mode(&path, 0o666);
    refuse_foreign(&path, me).unwrap();
    let err = refuse_foreign(&path, me.wrapping_add(1)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn a_bound_socket_is_owner_only_and_reachable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mae-1.sock");
    // A stale socket of ours is replaced.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());

    let mut listener = crate::local_ipc::LocalListener::bind(&path).unwrap();

    let mode = path.symlink_metadata().unwrap().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["mae-1.sock"], "no staging directory left behind");
    let accept = tokio::spawn(async move { listener.accept().await });
    crate::local_ipc::connect(&path).await.unwrap();
    accept.await.unwrap().unwrap();
}

#[tokio::test]
async fn binding_over_another_users_path_is_refused() {
    let Some(foreign) = foreign_file() else {
        return;
    };
    let Err(err) = crate::local_ipc::LocalListener::bind(foreign) else {
        panic!("bound over a foreign file");
    };
    assert!(err.to_string().contains("another user"), "{err}");
}

/// The peer's uid decides, whatever the path said: ours connects, and seen from
/// another account the same listener is refused before a byte is sent.
#[tokio::test]
async fn a_connection_to_another_users_listener_is_refused_with_nothing_sent() {
    use tokio::io::AsyncReadExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mae-1.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let me = current_uid();

    crate::local_ipc::connect_as(&path, me).await.unwrap();
    listener.accept().await.unwrap();

    let other = me.wrapping_add(1);
    let Err(err) = crate::local_ipc::connect_as(&path, other).await else {
        panic!("connected to another user's listener");
    };
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut sent = Vec::new();
    stream.read_to_end(&mut sent).await.unwrap();
    assert!(sent.is_empty());
}

#[test]
fn a_psk_is_read_only_from_a_private_regular_file_of_ours() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mae-1.psk");
    let me = current_uid();
    file_with_mode(&path, 0o600);
    assert_eq!(read_private_file(&path, me).unwrap(), "secret");
    assert!(read_private_file(&path, me.wrapping_add(1)).is_err());

    let link = dir.path().join("link.psk");
    symlink(&path, &link).unwrap();
    assert!(read_private_file(&link, me).is_err());

    file_with_mode(&path, 0o644);
    assert!(read_private_file(&path, me).is_err());

    let fifo = dir.path().join("fifo.psk");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert!(read_private_file(&fifo, me).is_err());

    let absent = read_private_file(&dir.path().join("absent"), me).unwrap_err();
    assert_eq!(absent.kind(), io::ErrorKind::NotFound);
}
