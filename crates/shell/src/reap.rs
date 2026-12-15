//! Ending a terminal without waiting on its child (#1265).
//!
//! alacritty's `Pty` ends its child on drop by sending SIGHUP and then
//! waiting for it, with no deadline, on whichever thread drops it last. A
//! shell that ignores SIGHUP (`trap '' HUP`, a `nohup`ed program) never
//! exits, so that thread waits forever. When the I/O thread had already
//! finished, that thread was the one dropping the [`ShellTerminal`]: the
//! editor's, on closing a shell buffer.
//!
//! [`ShellTerminal`]'s drop now hands the I/O thread's handle to a detached
//! reaper thread and returns. The reaper joins the I/O thread, sends the same
//! SIGHUP alacritty would, gives the child [`HANGUP_GRACE`] to exit, then
//! SIGKILLs it, and only then drops the `Pty`, whose own wait now returns at
//! once.
//!
//! Signalling by PID is safe here: once the I/O thread is joined, nothing
//! else reaps the child (alacritty's `try_wait` runs on that thread), so the
//! PID cannot be reused until the `Pty`'s drop reaps it. If the I/O thread
//! reaped it before finishing, `waitid` reports no such child and nothing is
//! signalled.
//!
//! [`ShellTerminal`]: crate::terminal::ShellTerminal

use std::thread::JoinHandle;
use std::time::Duration;

/// How long a child has to exit after SIGHUP before it is killed. A shell
/// uses SIGHUP to save its history and end its jobs; this leaves time for
/// that on a loaded machine, and it delays no one, since the reaper is
/// detached.
pub(crate) const HANGUP_GRACE: Duration = Duration::from_secs(5);

/// End the I/O thread `io` and the child `pid` on a detached thread.
pub(crate) fn reap_detached<T: Send + 'static>(io: JoinHandle<T>, pid: u32) {
    let spawned = std::thread::Builder::new()
        .name("shell reaper".into())
        .spawn(move || {
            // The loop and its `Pty`: dropped only after the child is gone.
            let finished = io.join();
            end_child(pid, HANGUP_GRACE);
            drop(finished);
        });
    if let Err(e) = spawned {
        // No thread to reap on: the I/O thread drops its own `Pty` when it
        // finishes, which can wait, but on that thread, not the caller's.
        tracing::warn!(error = %e, pid, "no reaper thread; the I/O thread ends the shell");
    }
}

/// SIGHUP `pid`, wait up to `grace` for it to exit, then SIGKILL it. Does not
/// reap it: the `Pty` that owns it does.
#[cfg(unix)]
pub(crate) fn end_child(pid: u32, grace: Duration) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid <= 0 || !unreaped(pid) {
        return;
    }
    unsafe { libc::kill(pid, libc::SIGHUP) };
    let deadline = std::time::Instant::now() + grace;
    while std::time::Instant::now() < deadline {
        if !running(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if running(pid) {
        tracing::debug!(pid, "shell ignored SIGHUP; killing it");
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
pub(crate) fn end_child(_pid: u32, _grace: Duration) {}

/// Whether `pid` is our child, not yet reaped (running or a zombie).
#[cfg(unix)]
fn unreaped(pid: libc::pid_t) -> bool {
    waitid_nowait(pid).is_some()
}

/// Whether `pid` is our child and has not exited.
#[cfg(unix)]
fn running(pid: libc::pid_t) -> bool {
    waitid_nowait(pid) == Some(false)
}

/// `Some(exited)` for our unreaped child `pid`, `None` if there is none.
/// WNOWAIT leaves an exited child for its owner to reap.
#[cfg(unix)]
fn waitid_nowait(pid: libc::pid_t) -> Option<bool> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if r != 0 {
        return None;
    }
    // WNOHANG with nothing to report leaves si_pid zero.
    Some(unsafe { info.si_pid() } != 0)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    /// `sh -c script`, returned once the script has printed its first line:
    /// whatever it set up before that line is in place.
    fn sh(script: &str) -> std::process::Child {
        let mut child = Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "ready");
        child
    }

    /// A child that ends on SIGHUP gets SIGHUP, and nothing harsher.
    #[test]
    fn a_child_that_honours_hangup_ends_on_hangup() {
        let mut child = sh("echo ready; exec sleep 100");
        end_child(child.id(), Duration::from_secs(30));
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGHUP));
    }

    /// A child that ignores SIGHUP is killed once the grace has passed.
    #[test]
    fn a_child_that_ignores_hangup_is_killed_after_the_grace() {
        // `exec` so the PID signalled is the one ignoring SIGHUP; an ignored
        // signal stays ignored across it.
        let mut child = sh("trap '' HUP; echo ready; exec sleep 100");
        end_child(child.id(), Duration::from_millis(300));
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    /// A child that has already been reaped is seen as gone, so it is not
    /// signalled (its PID may belong to another process by now). What this
    /// can observe is the check: a signal to a free PID fails unseen.
    #[test]
    fn a_reaped_child_is_seen_as_gone() {
        let mut child = sh("echo ready");
        let pid = child.id();
        assert!(child.wait().unwrap().success());
        assert!(!unreaped(pid as libc::pid_t));
        end_child(pid, Duration::from_secs(30)); // returns at once
    }

    /// The grace is a judgement, pinned to its reasons: seconds, so a shell
    /// on a loaded machine can save its history, and few, so a stuck shell
    /// is gone soon after its terminal.
    #[test]
    fn the_grace_leaves_a_shell_time_to_save_and_ends_a_stuck_one() {
        assert!(HANGUP_GRACE >= Duration::from_secs(2));
        assert!(HANGUP_GRACE <= Duration::from_secs(10));
    }
}
