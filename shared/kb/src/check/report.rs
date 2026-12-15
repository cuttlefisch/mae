//! The findings report every check writes (ADR-121 D6), and the JSONL form
//! `mae check --format jsonl` prints.
//!
//! - One JSON object per finding, fields in this order: `check`, `class`,
//!   `severity`, `file`, `line`, `node_id`, `key`, `message`, `related`, and
//!   `suppressed` only when true.
//! - `key` is D6's: the SHA-256 (hex) of the finding's source line, its
//!   UTF-8 bytes without the newline, unstripped. A finding about something
//!   absent has no line: its `line` is null and its key is the SHA-256 of
//!   `<class>:<subject>`.
//! - Sorted by (file, line, check, key) and never deduplicated: two findings
//!   may share all four (two terms on one line), and both are printed.
//! - The exit code: 0 with no unsuppressed error, 1 with at least one, and
//!   2 when the tool could not run (never mixed with findings).

use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub check: String,
    pub class: String,
    pub severity: Severity,
    /// Relative to the KB root, with `/` separators.
    pub file: String,
    /// 1-based; `None` for a finding about something absent.
    pub line: Option<usize>,
    pub node_id: Option<String>,
    pub key: String,
    pub message: String,
    /// The other ids the finding is about (a dangling link's target).
    pub related: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The 1-based line holding byte `at` of `text`, and that line's D6 key.
pub fn line_and_key(text: &str, at: usize) -> (usize, String) {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let line = text[..start].matches('\n').count() + 1;
    (line, sha256_hex(&text.as_bytes()[start..end]))
}

/// The key of a finding about something absent: SHA-256 of `<class>:<subject>`.
pub fn absent_key(class: &str, subject: &str) -> String {
    sha256_hex(format!("{class}:{subject}").as_bytes())
}

/// Sort findings by (file, line, check, key); a missing line sorts first.
pub fn sort(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        (&a.file, a.line, &a.check, &a.key).cmp(&(&b.file, b.line, &b.check, &b.key))
    });
}

/// The findings as JSONL, one object per line, sorted.
pub fn to_jsonl(findings: &[Finding]) -> String {
    let mut sorted = findings.to_vec();
    sort(&mut sorted);
    sorted
        .iter()
        .map(|f| serde_json::to_string(f).expect("a finding always serialises") + "\n")
        .collect()
}

/// The class of a finding saying a check could not be completed: a walk
/// whose budget ran out (D6, "Budgets"). What was checked is reported; what
/// was not is unknown, so the run is not a pass.
pub const NOT_EVALUATED: &str = "not-evaluated";

/// The exit code a gate reads: 1 if any unsuppressed finding is an error;
/// else 3 if any check was `not-evaluated` (incomplete, so not a pass);
/// else 0. (2 is the caller's: the check could not run at all.)
pub fn exit_code(findings: &[Finding]) -> i32 {
    let live = || findings.iter().filter(|f| !f.suppressed);
    if live().any(|f| f.severity == Severity::Error) {
        1
    } else if live().any(|f| f.class == NOT_EVALUATED) {
        3
    } else {
        0
    }
}
