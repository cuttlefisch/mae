//! The Lean checker as the authoritative gate (ADR-123 D1).
//!
//! `lean/` proves its checker sound: a certificate it accepts gives that
//! value in every completion of the snapshot. The Rust kernel is the fast
//! path; a verdict is authoritative only once the Lean checker has also
//! accepted its certificate. This module sends every decided verdict to the
//! checker's executable, one case per line, and demotes each one it does not
//! accept to unknown, as a disagreement between the kernels: one of them has
//! a defect, so nothing is decided.
//!
//! Either the checker answers every case or there is no gated result: a
//! checker that cannot be run, exits with a failure, or answers out of
//! protocol is an error, never a quiet fallback to the Rust kernel alone.
//!
//! The executable is named by its path and identified by the SHA-256 of its
//! bytes, read when it is opened; a report records that hash, so a reader
//! can tell which build checked it. The path is made absolute and canonical
//! first, and that one path is both hashed and run: a bare name would
//! otherwise be read from the working directory but run from `PATH`. The
//! file is run by path afterwards, so the hash speaks for the bytes that
//! were run only while the file is not replaced in between.
//!
//! Every case the checker reads is `maeverify-kernel-case/1`: the loaded
//! snapshot (each edge's ends as object indices), its closure claims, the
//! policy, the formula, the claim and the certificate, as one JSON line. The
//! checker answers `accept`, `reject` or `error: …` to each.
//!
//! A caller that cannot wait indefinitely (the daemon's periodic checks,
//! D11) gives the checker a time limit. A checker still running at the limit
//! is stopped, with every process it started, and gives no answers.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

use crate::cert::Cert;
use crate::formula::Formula;
use crate::kernel::Policy;
use crate::model::{Snapshot, Val};

fn val(v: &Val) -> Json {
    match v {
        Val::Int(n) => json!({ "int": n }),
        Val::Bool(b) => json!({ "bool": b }),
        Val::Sym(s) => json!({ "sym": s }),
    }
}

/// One case for the checker: the claim that `f` has value `claim` on `s`
/// under `policy`, with certificate `c`, as one line of JSON.
pub fn case(s: &Snapshot, policy: Policy, f: &Formula, claim: bool, c: &Cert) -> String {
    let objects: Vec<Json> = s
        .objects
        .iter()
        .map(|o| {
            let attrs: Vec<Json> = o
                .attrs
                .iter()
                .map(|(k, v)| json!([k, v.as_ref().map(val)]))
                .collect();
            json!({
                "id": o.id,
                "kind": o.kind,
                "attrs": attrs,
                "ends": o.ends.map(|(a, b)| json!([a, b])),
            })
        })
        .collect();
    let closed: Vec<Json> = s
        .closed
        .iter()
        .map(|(k, c)| json!({ "kind": k, "basis": c.basis, "as_of": c.as_of }))
        .collect();
    // Compact JSON escapes every line break inside a string, so a case is
    // always exactly one line.
    json!({
        "instant": s.instant,
        "max_closure_age": policy.max_closure_age,
        "objects": objects,
        "closed": closed,
        "formula": f,
        "claim": claim,
        "cert": c,
    })
    .to_string()
}

/// The checker's answer to one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Accept,
    /// Not accepted: the checker's line, `reject` or `error: …`.
    Refuse(String),
}

/// The Lean checker's executable (`maeverify-check`, built by
/// `lake build maeverify-check` in `lean/`).
#[derive(Clone, Debug)]
pub struct LeanChecker {
    exe: PathBuf,
    sha256: String,
    timeout: Option<Duration>,
}

impl LeanChecker {
    /// Name the executable at `path` and hash it. Refused when it cannot be
    /// read.
    pub fn open(path: &Path) -> Result<Self, String> {
        let exe = std::fs::canonicalize(path)
            .map_err(|e| format!("the Lean checker {}: {e}", path.display()))?;
        let bytes =
            std::fs::read(&exe).map_err(|e| format!("the Lean checker {}: {e}", exe.display()))?;
        let sha256 = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self {
            exe,
            sha256,
            timeout: None,
        })
    }

    /// Stop the checker, and answer nothing, once it has run for `limit`.
    pub fn with_timeout(mut self, limit: Duration) -> Self {
        self.timeout = Some(limit);
        self
    }

    /// The absolute, canonical path that is hashed and run.
    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// The SHA-256 of the executable's bytes when it was opened.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The checker's answer to each case, in order. An error unless it ran,
    /// exited successfully, and answered each case with one line in its
    /// protocol.
    pub fn answers(&self, cases: &[String]) -> Result<Vec<Answer>, String> {
        let who = format!("the Lean checker {}", self.exe.display());
        let deadline = self.timeout.map(|limit| Instant::now() + limit);
        let mut child = self.spawn().map_err(|e| format!("{who}: {e}"))?;
        let streams = Streams::start(&mut child, cases)?;
        let waited = match deadline {
            None => child.wait().map(Some),
            Some(deadline) => wait_until(&mut child, deadline),
        };
        let stopped = matches!(waited, Ok(None) | Err(_));
        let Some((read, wrote, errors)) = streams.finish(deadline, stopped, child.id()) else {
            return Err(format!(
                "{who}: its output stayed open after it exited, held by a process outside its \
                 group, and was abandoned"
            ));
        };
        let detail = |what: String| {
            let e = errors.trim();
            if e.is_empty() {
                format!("{who}: {what}")
            } else {
                format!("{who}: {what}; it wrote: {e}")
            }
        };
        let status = match waited {
            Ok(Some(status)) => status,
            Ok(None) => {
                return Err(detail(format!(
                    "did not finish within {} s and was stopped",
                    self.timeout.unwrap_or_default().as_secs_f64()
                )))
            }
            Err(e) => return Err(detail(e.to_string())),
        };
        if !status.success() {
            return Err(detail(format!("exited with {status}")));
        }
        wrote.map_err(|e| detail(format!("could not be sent every case: {e}")))?;
        let read = read.map_err(|e| detail(format!("its answers are not text: {e}")))?;
        if read.len() != cases.len() {
            return Err(detail(format!(
                "answered {} of {} cases",
                read.len(),
                cases.len()
            )));
        }
        let detail = &detail;
        read.into_iter()
            .map(|l| answer(l).map_err(detail))
            .collect()
    }

    /// The checker, started with every stream piped. With a time limit, in
    /// its own process group, so a stop reaches whatever it started too: a
    /// process left holding its output would keep the reads open.
    fn spawn(&self) -> std::io::Result<Child> {
        let mut command = Command::new(&self.exe);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        if self.timeout.is_some() {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        command.spawn()
    }
}

/// `child`'s exit status, or `None` once `deadline` has passed, when it has
/// been stopped with its whole process group and reaped. A child that
/// cannot be waited on is stopped too.
fn wait_until(child: &mut Child, deadline: Instant) -> std::io::Result<Option<ExitStatus>> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) => {}
            Err(e) => {
                stop(child);
                let _ = child.wait();
                return Err(e);
            }
        }
        if Instant::now() >= deadline {
            stop(child);
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Stop `child` and everything in its process group (unix), or `child`
/// alone elsewhere.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    stop_group(child.id());
    let _ = child.kill();
}

/// Stop every process in the group `id` leads (unix; nothing elsewhere).
fn stop_group(id: u32) {
    #[cfg(unix)]
    if let Ok(pgid) = i32::try_from(id) {
        // SAFETY: kill(2) with a negative pid signals that process group; the
        // group is the checker's own (`process_group(0)` above), so nothing
        // outside it is reached. The result is ignored: the group may be gone.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = id;
}

/// The checker's three streams, each on its own thread, so no pipe fills
/// while another is waited on.
struct Streams {
    writer: Helper<std::io::Result<()>>,
    errors: Helper<String>,
    reader: Helper<std::io::Result<Vec<String>>>,
}

impl Streams {
    /// Write `cases` to `child` and read its output and its errors.
    fn start(child: &mut Child, cases: &[String]) -> Result<Self, String> {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut stderr = child.stderr.take().ok_or("no stderr")?;
        let lines = cases.to_vec();
        Ok(Self {
            writer: Helper::start(move || {
                for l in lines {
                    writeln!(stdin, "{l}")?;
                }
                Ok(())
            }),
            errors: Helper::start(move || {
                let mut s = String::new();
                let _ = stderr.read_to_string(&mut s);
                s
            }),
            reader: Helper::start(move || BufReader::new(stdout).lines().collect()),
        })
    }

    /// What was read, whether every case was written, and the errors; `None`
    /// when a stream was abandoned. With a `deadline` nothing waits past it
    /// (past `GRACE` once the checker was `stopped`). The streams close when
    /// the checker exits, unless a process it started still holds them: that
    /// process is in the checker's group (led by `group`), which a live
    /// member keeps in existence, so stopping the group reaches it. One that
    /// left the group cannot be reached, and its streams are abandoned.
    #[allow(clippy::type_complexity)]
    fn finish(
        self,
        deadline: Option<Instant>,
        stopped: bool,
        group: u32,
    ) -> Option<(std::io::Result<Vec<String>>, std::io::Result<()>, String)> {
        let (mut read, mut wrote, mut errs) = (None, None, None);
        let mut gather = |by: Option<Instant>| {
            read = read.take().or_else(|| self.reader.get(by));
            wrote = wrote.take().or_else(|| self.writer.get(by));
            errs = errs.take().or_else(|| self.errors.get(by));
            read.is_some() && wrote.is_some() && errs.is_some()
        };
        let whole = match deadline {
            None => gather(None),
            Some(deadline) => {
                let by = if stopped {
                    Instant::now() + GRACE
                } else {
                    deadline
                };
                gather(Some(by.max(Instant::now()))) || {
                    stop_group(group);
                    gather(Some(Instant::now() + GRACE))
                }
            }
        };
        if whole {
            Some((read?, wrote?, errs?))
        } else {
            None
        }
    }
}

/// How long the streams are waited for once the checker has been stopped
/// or its streams' holders signalled.
const GRACE: Duration = Duration::from_secs(1);

/// A helper thread's result, received by a deadline when there is one: a
/// thread blocked on a stream someone else holds open must not hold up the
/// caller past it.
struct Helper<T>(std::sync::mpsc::Receiver<T>);

impl<T: Send + 'static> Helper<T> {
    fn start(f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Self(rx)
    }

    /// The result, waiting for it until `by` (forever with `None`); `None`
    /// when it is not there by then.
    fn get(&self, by: Option<Instant>) -> Option<T> {
        match by {
            None => self.0.recv().ok(),
            Some(by) => self
                .0
                .recv_timeout(by.saturating_duration_since(Instant::now()))
                .ok(),
        }
    }
}

/// One line of the checker's output as an answer, or why it is outside the
/// protocol.
fn answer(l: String) -> Result<Answer, String> {
    match l.as_str() {
        "accept" => Ok(Answer::Accept),
        "reject" => Ok(Answer::Refuse(l)),
        _ if l.starts_with("error: ") => Ok(Answer::Refuse(l)),
        _ => Err(format!("answered {l:?}, which is not in its protocol")),
    }
}
