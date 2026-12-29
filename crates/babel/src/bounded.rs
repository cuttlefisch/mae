//! One bounded way to run a child process: a deadline that also covers the
//! output pipes, a kill that reaches everything the child started, and capped
//! capture.

use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the readers get to hand over partial output after a kill. A process
/// that left the group (`setsid`) can hold a pipe open; its reader is abandoned.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// What a bounded run produced.
pub(crate) struct Captured {
    /// `None` when the deadline passed before the child exited and closed its
    /// output; the whole process group has then been killed.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Start the child as the leader of a new session, so it has no controlling
/// terminal (an interactive shell cannot take the editor's) and its process
/// group can be killed as a whole. No-op off Unix.
pub(crate) fn isolate(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe and touches no memory.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// Kill the child and, on Unix, every process left in its group, then reap it.
/// The child must have been started through [`isolate`]. On Windows only the
/// child itself is killed.
pub(crate) fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    if let Ok(group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: plain syscall. An empty group gives ESRCH, which is fine.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
    // Already-exited children report an error here; `wait` below is what matters.
    let _ = child.kill();
    if let Err(e) = child.wait() {
        eprintln!("babel: failed to reap child process: {e}");
    }
}

/// Spawn attempt with a short retry on `ExecutableFileBusy` (issue #482):
/// `exec` of a just-written binary can fail transiently. Every other error
/// surfaces at once.
pub(crate) fn retry_on_etxtbsy<T>(
    mut attempt: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    const MAX_ATTEMPTS: u32 = 5;
    let mut tries = 1;
    loop {
        match attempt() {
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < MAX_ATTEMPTS =>
            {
                std::thread::sleep(Duration::from_millis(20 * u64::from(tries)));
                tries += 1;
            }
            result => return result,
        }
    }
}

/// Run `command` to completion within `timeout`, feeding `stdin` and keeping at
/// most `max_bytes` of each output stream. `Err` means it could not be started
/// or waited on.
pub(crate) fn run_bounded(
    command: &mut Command,
    stdin: &[u8],
    timeout: Duration,
    max_bytes: usize,
) -> std::io::Result<Captured> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate(command);
    let deadline = Instant::now() + timeout;
    let mut child = retry_on_etxtbsy(|| command.spawn())?;

    if let Some(mut pipe) = child.stdin.take() {
        let input = stdin.to_vec();
        // On its own thread: a child that writes before it reads would
        // otherwise deadlock against us.
        std::thread::spawn(move || {
            // A child that exits without reading everything closes the pipe.
            if let Err(e) = pipe.write_all(&input) {
                if e.kind() != std::io::ErrorKind::BrokenPipe {
                    eprintln!("babel: failed writing to child stdin: {e}");
                }
            }
        });
    }

    let (tx, rx) = mpsc::channel();
    let mut open = 0;
    if let Some(out) = child.stdout.take() {
        open += 1;
        drain(out, false, max_bytes, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        open += 1;
        drain(err, true, max_bytes, tx.clone());
    }
    drop(tx);

    let mut captured = Captured {
        status: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    let mut keep = |captured: &mut Captured, (is_err, bytes): (bool, Vec<u8>)| {
        if is_err {
            captured.stderr = bytes;
        } else {
            captured.stdout = bytes;
        }
        open -= 1;
        open == 0
    };
    let mut drained = false;
    let mut status = None;
    loop {
        if status.is_none() {
            status = child.try_wait()?;
        }
        if status.is_some() && drained {
            captured.status = status;
            return Ok(captured);
        }
        if Instant::now() >= deadline {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(stream) => drained = keep(&mut captured, stream),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drained = true;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    kill_group(&mut child);
    let grace = Instant::now() + DRAIN_GRACE;
    while let Ok(stream) = rx.recv_timeout(grace.saturating_duration_since(Instant::now())) {
        keep(&mut captured, stream);
    }
    Ok(captured)
}

/// Read up to `max_bytes` from `pipe` on a thread. The pipe is closed at the
/// cap, which stops a producer that would otherwise never end.
fn drain(
    pipe: impl Read + Send + 'static,
    is_err: bool,
    max_bytes: usize,
    tx: mpsc::Sender<(bool, Vec<u8>)>,
) {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Err(e) = pipe.take(max_bytes as u64).read_to_end(&mut buf) {
            eprintln!("babel: failed reading child output: {e}");
        }
        // The receiver is gone only when the run was abandoned.
        let _ = tx.send((is_err, buf));
    });
}
