//! The user's daemon socket, listening, so a test can tell whether a run
//! dialled it. Shared by the hermetic e2e tests (`check_e2e`,
//! `test_clean_hermetic_e2e`). Not itself a test target: Cargo's
//! `tests/*.rs` discovery reads only direct children of `tests/`.
//!
//! Unix only (principle #13): on Windows the daemon is a named pipe
//! (ADR-066), not a socket in the runtime directory, and the hermetic run
//! skips the dial explicitly, so this check does not run there and
//! [`DaemonSocket::dialled`] says so (`None`) rather than passing.

use std::path::Path;

pub struct DaemonSocket(#[cfg(unix)] std::os::unix::net::UnixListener);

impl DaemonSocket {
    /// Listen where the user's daemon would, under `root/run`.
    pub fn listen(root: &Path) -> Self {
        #[cfg(unix)]
        {
            let l =
                std::os::unix::net::UnixListener::bind(root.join("run/mae-daemon.sock")).unwrap();
            l.set_nonblocking(true).unwrap();
            DaemonSocket(l)
        }
        #[cfg(not(unix))]
        {
            let _ = root;
            DaemonSocket()
        }
    }

    /// Whether anything connected; `None` where the check does not run.
    pub fn dialled(&self) -> Option<bool> {
        #[cfg(unix)]
        {
            Some(self.0.accept().is_ok())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}
