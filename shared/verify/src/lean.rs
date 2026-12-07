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

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
        Ok(Self { exe, sha256 })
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
        let mut child = Command::new(&self.exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{who}: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut stderr = child.stderr.take().ok_or("no stderr")?;
        // Write and drain stderr on their own threads, so no pipe fills
        // while another is waited on.
        let lines = cases.to_vec();
        let writer = std::thread::spawn(move || -> std::io::Result<()> {
            for l in lines {
                writeln!(stdin, "{l}")?;
            }
            Ok(())
        });
        let errors = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s
        });
        let read: Result<Vec<String>, _> = BufReader::new(stdout).lines().collect();
        let wrote = writer
            .join()
            .map_err(|_| format!("{who}: the writer panicked"))?;
        let status = child.wait().map_err(|e| format!("{who}: {e}"))?;
        let errors = errors.join().unwrap_or_default();
        let detail = |what: String| {
            let e = errors.trim();
            if e.is_empty() {
                format!("{who}: {what}")
            } else {
                format!("{who}: {what}; it wrote: {e}")
            }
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
        read.into_iter()
            .map(|l| match l.as_str() {
                "accept" => Ok(Answer::Accept),
                "reject" => Ok(Answer::Refuse(l)),
                _ if l.starts_with("error: ") => Ok(Answer::Refuse(l)),
                _ => Err(detail(format!(
                    "answered {l:?}, which is not in its protocol"
                ))),
            })
            .collect()
    }
}
