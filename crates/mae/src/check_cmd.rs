//! `mae check --kb-dir DIR [--type T]... [--from ID [--path SPEC]]
//! [--instant T] [--format jsonl]`: the KB checks of ADR-121 D6 over a
//! directory, as JSONL, for scripts and CI. Always hermetic (hermetic.rs):
//! the user's configuration, data and daemon are never read or reached, and
//! the KB is read from DIR alone.
//!
//! `--from ID` checks only the links of the nodes within `--path` of ID (a
//! D6.1 path spec, default `over * depth 1`; `*` is every relation, untyped
//! `[[id:]]` links included): link integrity to a declared depth. The run
//! then also prints, on stderr, the nodes checked, the corpus digest (the
//! files read) and the report digest (SHA-256 of stdout), so two runs can be
//! compared and the input they saw named.
//!
//! Exit 0 when no unsuppressed error is found, 1 when one is, 3 when no
//! error is found but a walk ran out of budget (`not-evaluated`: incomplete,
//! so not a pass), 2 when the check could not run (a bad directory, type,
//! path, start, instant or format, an unreadable file); a run that exits 2
//! prints no findings.

use std::path::PathBuf;

use mae_kb::check::{self, Finding};

/// The check types of ADR-121 D6 this command knows. Only `dangling` needs
/// no KB type; the others are declared in type notes and wait on T2–T4.
const AVAILABLE: &[&str] = &["dangling"];
const WITH_TYPES: &[&str] = &[
    "in-vocabulary",
    "agrees-with",
    "has-heading",
    "reachable-from",
];

#[derive(Debug, PartialEq)]
pub(crate) struct CheckArgs {
    pub kb_dir: PathBuf,
    pub types: Vec<String>,
    /// The evaluation instant (D6), validated; no available check is dated yet.
    pub instant: Option<String>,
    /// `--from ID` and its path: the checks run within reach of one node.
    pub scope: Option<(String, mae_kb::traverse::PathSpec)>,
}

/// The path a `--from` without `--path` walks: the node and every node it
/// links to, by any relation.
const DEFAULT_PATH: &str = "over * depth 1";

/// The arguments after `check`, or why they cannot run.
pub(crate) fn parse(args: &[String]) -> Result<CheckArgs, String> {
    let mut kb_dir = None;
    let mut types = Vec::new();
    let mut instant = None;
    let mut from = None;
    let mut path = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
        match a.as_str() {
            "--kb-dir" => kb_dir = Some(PathBuf::from(value("--kb-dir")?)),
            "--type" => types.push(value("--type")?),
            "--instant" => instant = Some(value("--instant")?),
            "--from" => from = Some(value("--from")?),
            "--path" => path = Some(value("--path")?),
            "--format" => {
                let f = value("--format")?;
                if f != "jsonl" {
                    return Err(format!("unknown format {f:?}: only jsonl"));
                }
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let kb_dir = kb_dir.ok_or("--kb-dir DIR is required")?;
    if !kb_dir.is_dir() {
        return Err(format!("{} is not a directory", kb_dir.display()));
    }
    if types.is_empty() {
        types = AVAILABLE.iter().map(|s| s.to_string()).collect();
    }
    for t in &types {
        if WITH_TYPES.contains(&t.as_str()) {
            return Err(format!(
                "the check type {t} is declared in KB types (ADR-121 D6), which are not built yet (T2-T4)"
            ));
        }
        if !AVAILABLE.contains(&t.as_str()) {
            return Err(format!("unknown check type {t:?}"));
        }
    }
    if let Some(i) = &instant {
        let ok = chrono::DateTime::parse_from_rfc3339(i).is_ok()
            || chrono::NaiveDate::parse_from_str(i, "%Y-%m-%d").is_ok();
        if !ok {
            return Err(format!(
                "--instant {i:?} is not an RFC 3339 time or a YYYY-MM-DD date"
            ));
        }
    }
    let scope = match (from, path) {
        (Some(id), p) => {
            let text = p.as_deref().unwrap_or(DEFAULT_PATH);
            let spec = mae_kb::traverse::PathSpec::parse(text)
                .map_err(|e| format!("--path {text:?}: {} (at byte {})", e.message, e.start))?;
            Some((id, spec))
        }
        (None, Some(_)) => return Err("--path needs --from ID".into()),
        (None, None) => None,
    };
    Ok(CheckArgs {
        kb_dir,
        types,
        instant,
        scope,
    })
}

/// The findings of `a`'s checks, or why they could not be made.
/// A scoped run (`--from`) also returns its stderr summary.
pub(crate) fn run(a: &CheckArgs) -> Result<(Vec<Finding>, Option<String>), String> {
    let mut findings = Vec::new();
    let mut summary = None;
    for t in &a.types {
        match (t.as_str(), &a.scope) {
            ("dangling", None) => findings.extend(check::dangling::dangling(&a.kb_dir)?),
            ("dangling", Some((start, spec))) => {
                let r = check::reach::dangling_within(
                    &a.kb_dir,
                    start,
                    spec,
                    mae_kb::traverse::Limits::default(),
                )?;
                summary = Some(format!(
                    "checked {} node(s) from {start}{}; corpus sha256:{}",
                    r.checked.len(),
                    if r.truncated { " (budget ran out)" } else { "" },
                    r.corpus_digest
                ));
                findings.extend(r.findings);
            }
            (other, _) => return Err(format!("unknown check type {other:?}")),
        }
    }
    Ok((findings, summary))
}

/// `mae check ...`: runs and exits when `args[1]` is `check`; returns otherwise.
pub(crate) fn handle(args: &[String]) {
    if args.get(1).map(String::as_str) != Some("check") {
        return;
    }
    let outcome = parse(&args[2..]).and_then(|a| run(&a));
    match outcome {
        Ok((findings, summary)) => {
            let out = check::report::to_jsonl(&findings);
            print!("{out}");
            if let Some(s) = summary {
                use sha2::Digest as _;
                let digest: String = sha2::Sha256::digest(out.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                eprintln!("mae check: {s}; report sha256:{digest}");
            }
            crate::hermetic::exit(check::exit_code(&findings))
        }
        Err(e) => {
            eprintln!("mae check: {e}");
            crate::hermetic::exit(2)
        }
    }
}

#[cfg(test)]
#[path = "check_cmd_tests.rs"]
mod tests;
