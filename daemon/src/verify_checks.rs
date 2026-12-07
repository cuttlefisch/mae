//! Periodic checks (ADR-123 D11): the daemon projects a KB through a mapping
//! and decides a catalogue against it on a schedule, with the Lean checker
//! as the gate (D1), and writes each run's results to a directory the
//! operator names.
//!
//! Everything a check runs is named in `daemon.toml`, which is the
//! operator's: the Lean checker's path (and optionally its SHA-256), the
//! mapping and the catalogue. No KB, client or agent can name a program
//! for the daemon to run or change what a check decides (principle #16).
//!
//! A run either decides through Lean or records why it did not; it never
//! falls back to the Rust kernel alone. Each run is a directory,
//! `<results_dir>/<check>/<UTC time>/`, made under a temporary name and
//! renamed into place once whole, with:
//! - `run.json`: what was checked, the SHA-256 of every input, the kernels
//!   and the counts, or the error;
//! - when decided, `snapshot.json` (the exact text the report names by its
//!   hash, so anyone can re-check a verdict), `report.json`, `oscal.json`
//!   and `projection.json` (the projection's diagnostics and the closure
//!   claims it dropped).
//!
//! `<results_dir>/<check>/latest.json` is the newest `run.json`. Nothing is
//! deleted: the runs are a record, and keeping them is the operator's call.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mae_kb::KbStore;
use mae_verify::lean::LeanChecker;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// `run.json`'s format.
pub const RUN_FORMAT: &str = "mae-daemon-verify-run/1";

/// The shortest interval between two runs of one check. The scheduler looks
/// for due checks this often, so a shorter interval could not be honoured.
pub const MIN_INTERVAL_SECS: u64 = 60;

/// `[verify]` in `daemon.toml`. With no `[[verify.check]]`, nothing runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VerifySettings {
    /// The Lean checker's executable (`maeverify-check`), absolute.
    pub lean_checker: Option<PathBuf>,
    /// When set, a run refuses a checker whose bytes hash otherwise.
    pub lean_checker_sha256: Option<String>,
    /// How long the checker may take on one run before it is stopped and
    /// the run records an error. No default: how long a catalogue takes on a
    /// host is the operator's measurement to make.
    pub lean_timeout_secs: Option<u64>,
    /// Where runs are written, absolute. Made owner-only when created.
    pub results_dir: Option<PathBuf>,
    /// The checks.
    pub check: Vec<CheckSettings>,
}

/// One `[[verify.check]]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSettings {
    /// Names the check's directory: lowercase letters, digits and `-`.
    pub name: String,
    /// The KB, by registered name, instance uuid or collab id.
    pub kb: String,
    /// The `maeverify-map/1` mapping, absolute; read on every run.
    pub mapping: PathBuf,
    /// The `maeverify-catalogue/1` catalogue, absolute; read on every run.
    pub catalogue: PathBuf,
    /// The catalogue level to decide, if the catalogue has levels.
    pub level: Option<String>,
    /// Seconds between runs; at least [`MIN_INTERVAL_SECS`]. No default:
    /// how stale a result may be is the requirement owner's decision.
    pub interval_secs: u64,
}

impl VerifySettings {
    /// What is wrong with these settings; empty when nothing is.
    pub fn issues(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.check.is_empty() {
            return out;
        }
        let absolute = |what: &str, p: &Option<PathBuf>, out: &mut Vec<String>| match p {
            None => out.push(format!(
                "verify.{what} is required when a check is configured"
            )),
            Some(p) if !p.is_absolute() => {
                out.push(format!("verify.{what} must be absolute: {}", p.display()))
            }
            Some(_) => {}
        };
        absolute("lean_checker", &self.lean_checker, &mut out);
        absolute("results_dir", &self.results_dir, &mut out);
        match self.lean_timeout_secs {
            None => out.push(
                "verify.lean_timeout_secs is required when a check is configured".to_string(),
            ),
            Some(0) => out.push("verify.lean_timeout_secs must be > 0".to_string()),
            Some(_) => {}
        }
        if let Some(pin) = &self.lean_checker_sha256 {
            if pin.len() != 64 || !pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                out.push("verify.lean_checker_sha256 must be 64 lowercase hex digits".to_string());
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for c in &self.check {
            let who = format!("verify.check {:?}", c.name);
            if !valid_name(&c.name) {
                out.push(format!(
                    "{who}: a name is 1 to 64 of a-z, 0-9 and '-', starting with a letter or digit"
                ));
            }
            if !seen.insert(c.name.as_str()) {
                out.push(format!("{who}: the name is used twice"));
            }
            if c.kb.trim().is_empty() {
                out.push(format!("{who}: kb is empty"));
            }
            for (what, p) in [("mapping", &c.mapping), ("catalogue", &c.catalogue)] {
                if !p.is_absolute() {
                    out.push(format!("{who}: {what} must be absolute: {}", p.display()));
                }
            }
            if c.level.as_deref().is_some_and(|l| l.trim().is_empty()) {
                out.push(format!("{who}: level is empty"));
            }
            if c.interval_secs < MIN_INTERVAL_SECS {
                out.push(format!(
                    "{who}: interval_secs must be at least {MIN_INTERVAL_SECS}"
                ));
            }
        }
        out
    }
}

impl VerifySettings {
    /// What would stop a run now, read as a run reads it: the checker opens
    /// (and is the pinned build), and every mapping and catalogue reads. For
    /// `--check-config`; a run checks each again, since any can change.
    pub fn preflight(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.check.is_empty() {
            return out;
        }
        if let Err(e) = open_checker(self) {
            out.push(e);
        }
        for c in &self.check {
            for (what, p) in [("mapping", &c.mapping), ("catalogue", &c.catalogue)] {
                if let Err(e) = std::fs::read_to_string(p) {
                    out.push(format!(
                        "verify.check {:?}: the {what} {}: {e}",
                        c.name,
                        p.display()
                    ));
                }
            }
        }
        out
    }
}

fn valid_name(n: &str) -> bool {
    (1..=64).contains(&n.len())
        && n.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        && !n.starts_with('-')
}

/// What the daemon could read of the check's KB.
pub enum KbRead<'a> {
    /// Its store; `attached` when org files, not the store, are its truth.
    Store {
        store: &'a dyn KbStore,
        attached: bool,
    },
    /// Why it is not read: absent, no store, end-to-end encrypted, or its
    /// encryption could not be established.
    Refused(String),
}

/// A run, as `run.json` records it.
#[derive(Debug, Clone)]
pub struct RunOutcome {
    /// The run's directory.
    pub dir: PathBuf,
    /// `run.json`.
    pub record: Value,
}

impl RunOutcome {
    /// Whether the run decided the catalogue (through Lean).
    pub fn decided(&self) -> bool {
        self.record["outcome"] == "decided"
    }
}

/// Run `check` once at `instant` (unix seconds) and write the run. An
/// error is returned only when nothing could be written; a run that could
/// not decide is written as an error record.
pub fn run_check(
    settings: &VerifySettings,
    check: &CheckSettings,
    kb: KbRead<'_>,
    instant: i64,
) -> Result<RunOutcome, String> {
    let results = settings
        .results_dir
        .as_deref()
        .ok_or("verify.results_dir is not set")?;
    // Settings are validated at start-up; the name is a path component, so
    // it is checked again here, where it is used.
    if !valid_name(&check.name) {
        return Err(format!("{:?} is not a check name", check.name));
    }
    let mut record = json!({
        "format": RUN_FORMAT,
        "check": check.name,
        "kb": check.kb,
        "instant": instant,
        "at": crate::rfc3339::utc(instant),
        "level": check.level,
    });
    let files = match decide(settings, check, kb, instant, &mut record) {
        Ok(files) => {
            record["outcome"] = json!("decided");
            files
        }
        Err(why) => {
            record["outcome"] = json!("error");
            record["error"] = json!(why);
            Vec::new()
        }
    };
    let dir = write_run(results, &check.name, instant, &record, &files)?;
    Ok(RunOutcome { dir, record })
}

/// Decide the check, filling `record`; the files a decided run writes.
fn decide(
    settings: &VerifySettings,
    check: &CheckSettings,
    kb: KbRead<'_>,
    instant: i64,
    record: &mut Value,
) -> Result<Vec<(&'static str, String)>, String> {
    let lean = open_checker(settings)?;
    record["gate"] = json!({ "lean_checker_sha256": lean.sha256() });
    let read = |what: &str, p: &Path| {
        std::fs::read_to_string(p).map_err(|e| format!("the {what} {}: {e}", p.display()))
    };
    let mapping = read("mapping", &check.mapping)?;
    let catalogue = read("catalogue", &check.catalogue)?;
    record["inputs"] = json!({
        "mapping_sha256": sha256_hex(&mapping),
        "catalogue_sha256": sha256_hex(&catalogue),
    });
    let (store, attached) = match kb {
        KbRead::Store { store, attached } => (store, attached),
        KbRead::Refused(why) => return Err(format!("KB '{}' is not read: {why}", check.kb)),
    };
    let incomplete = if attached {
        vec![format!(
            "KB '{}' is attached to its org files (ADR-110), which are its truth; the store \
             may lag them",
            check.kb
        )]
    } else {
        Vec::new()
    };
    let projection = mae_verify::kb::project_store(store, &mapping, instant, incomplete)?;
    let mut p: Value = serde_json::from_str(&projection).map_err(|e| e.to_string())?;
    let snapshot = serde_json::to_string_pretty(&p["snapshot"]).map_err(|e| e.to_string())?;
    record["inputs"]["snapshot_sha256"] = json!(sha256_hex(&snapshot));
    let (report, oscal) =
        mae_verify::api::oscal(&snapshot, &catalogue, check.level.as_deref(), Some(&lean))?;
    let report = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    record["gate"] = report["gate"].clone();
    record["counts"] = report["counts"].clone();
    let dropped = p["closures_dropped"].take();
    let diagnostics = p["diagnostics"].take();
    record["closures_dropped"] = json!(dropped.as_array().map_or(0, Vec::len));
    record["diagnostics"] = json!(diagnostics.as_array().map_or(0, Vec::len));
    let pretty = |v: &Value| serde_json::to_string_pretty(v).map_err(|e| e.to_string());
    Ok(vec![
        ("snapshot.json", snapshot),
        ("report.json", pretty(&report)?),
        ("oscal.json", oscal),
        (
            "projection.json",
            pretty(&json!({"diagnostics": diagnostics, "closures_dropped": dropped}))?,
        ),
    ])
}

/// The configured checker, time-limited, refused when it is not the pinned
/// build.
fn open_checker(settings: &VerifySettings) -> Result<LeanChecker, String> {
    let path = settings
        .lean_checker
        .as_deref()
        .ok_or("verify.lean_checker is not set")?;
    let secs = settings
        .lean_timeout_secs
        .ok_or("verify.lean_timeout_secs is not set")?;
    let lean = LeanChecker::open(path)?.with_timeout(Duration::from_secs(secs));
    if let Some(pin) = &settings.lean_checker_sha256 {
        if lean.sha256() != pin {
            return Err(format!(
                "the Lean checker {} has SHA-256 {}, not the pinned {pin}",
                lean.exe().display(),
                lean.sha256()
            ));
        }
    }
    Ok(lean)
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `20261207T134500Z` for `instant`: sorts as time does, and has no `:`.
fn stamp(instant: i64) -> String {
    crate::rfc3339::utc(instant).replace(['-', ':'], "")
}

/// Write the run under a temporary name, rename it into place, and point
/// `latest.json` at it. Directories are made owner-only, files owner-read.
fn write_run(
    results: &Path,
    check: &str,
    instant: i64,
    record: &Value,
    files: &[(&str, String)],
) -> Result<PathBuf, String> {
    let check_dir = results.join(check);
    make_private_dirs(&check_dir)?;
    let name = stamp(instant);
    let dir = check_dir.join(&name);
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let partial = check_dir.join(format!(".{name}.partial"));
    if partial.exists() {
        std::fs::remove_dir_all(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    }
    make_private_dirs(&partial)?;
    let run = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
    for (file, text) in files
        .iter()
        .chain(std::iter::once(&("run.json", run.clone())))
    {
        write_private(&partial.join(file), text)?;
    }
    std::fs::rename(&partial, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let latest_tmp = check_dir.join(".latest.json.partial");
    write_private(&latest_tmp, &run)?;
    std::fs::rename(&latest_tmp, check_dir.join("latest.json"))
        .map_err(|e| format!("{}: {e}", check_dir.display()))?;
    Ok(dir)
}

fn make_private_dirs(dir: &Path) -> Result<(), String> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(all(test, unix))]
#[path = "verify_checks_tests.rs"]
mod tests;
