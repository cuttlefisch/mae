//! `mae-verify`: decide a catalogue against a snapshot, or check one
//! certificate (ADR-123 D9).
//! @stability: experimental
//!
//! ```text
//! mae-verify run SNAPSHOT.json CATALOGUE.json [--level LEVEL] [REPORT.json] [--lean EXE]
//! mae-verify oscal SNAPSHOT.json CATALOGUE.json [--level LEVEL] [RESULTS.json] [--lean EXE]
//! mae-verify check SNAPSHOT.json FORMULA.json true|false CERT.json MAX_CLOSURE_AGE
//! mae-verify assemble SNAPSHOT.json CLAIMS.json OUT.json LOG.json STORE... [--source-kind KIND] [--collectors COLLECTORS.json]
//! mae-verify signers COLLECTORS.json
//! mae-verify basis SNAPSHOT.json REPORT.json [BASIS.json] [--names NAMES.json]
//! ```
//!
//! `assemble` adds the evidence of a store of captures to a snapshot (see
//! `assemble.rs`) and writes the new snapshot and a log of every record. Its
//! exit status is 0 when every record became verified evidence and every
//! kind declared complete was closed, 2 when any record was refused,
//! unresolved or unverified, a capture's signature was refused or a
//! declared kind was left open, and 3 when nothing could be assembled.
//! `--collectors` names the collectors whose signatures it checks
//! (`mae_verify::assemble_sig`); `signers` prints that list as an OpenSSH
//! `allowed_signers` file, for `ssh-keygen -Y verify`.
//!
//! `--lean EXE` makes the Lean checker (`maeverify-check`) the gate
//! (ADR-123 D1): every pass and fail stands only if it accepts the same
//! certificate, and the report records the checker's SHA-256. When the
//! checker cannot be run, or does not answer every case, nothing is
//! written and the exit status is 3. Without it, the report says the Rust
//! kernel alone checked it.
//!
//! `oscal` decides as `run` does and writes the report as OSCAL assessment
//! results (ADR-123 D8) instead, with the same exit status.
//!
//! `basis` writes what each verdict of a report rests on
//! (`mae_verify::basis`): measured, documented, stated or undecided, with
//! the evidence records and closure claims behind it. `--names` gives the
//! evidence kind and attribute names when a catalogue chose its own. It
//! decides nothing, so its exit status is 0 when it writes, and 3 when an
//! input cannot be read or the report was not decided over that snapshot.
//!
//! `coverage` says how much of a catalogue the verdicts speak for
//! (`mae_verify::coverage`): each requirement checked, evidence only or
//! uncovered, and with `--snapshot`, whether the records its procedures
//! must leave behind exist, count and are fresh. It decides nothing: its
//! exit status is 0 with no gap, 2 with one, and 3 when an input cannot be
//! read.
//!
//! Exit status: 0 every verdict passes (or the certificate is accepted);
//! 1 a verdict fails (or the certificate is refused); 2 a verdict is unknown
//! or refused, or a requirement is not machine-checkable; 3 an input could
//! not be read.

use std::process::ExitCode;

use mae_verify::basis::{basis_report, BasisNames, Class};
use mae_verify::coverage::coverage;
use mae_verify::lean::LeanChecker;
use mae_verify::report::{run_gated, Catalogue, Report};
use mae_verify::{check, Cert, Formula, Policy, Snapshot};

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn snapshot(path: &str) -> Result<Snapshot, String> {
    Snapshot::from_json(&read(path)?).map_err(|e| format!("{path}: {e}"))
}

fn json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let v = mae_verify::model::strict_json(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_value(v).map_err(|e| format!("{path}: {e}"))
}

/// A formula or certificate: also refused if it carries a field its type
/// does not have.
fn exact<T: serde::Serialize + serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let v = mae_verify::model::strict_json(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    mae_verify::model::exact(v).map_err(|e| format!("{path}: {e}"))
}

const USAGE: &str = "usage: mae-verify run SNAPSHOT CATALOGUE [--level LEVEL] [REPORT] [--lean EXE]\n       mae-verify oscal SNAPSHOT CATALOGUE [--level LEVEL] [RESULTS] [--lean EXE]\n       mae-verify check SNAPSHOT FORMULA true|false CERT MAX_CLOSURE_AGE\n       mae-verify assemble SNAPSHOT CLAIMS OUT LOG STORE... [--source-kind KIND] [--collectors COLLECTORS]\n       mae-verify signers COLLECTORS\n       mae-verify basis SNAPSHOT REPORT [BASIS] [--names NAMES]\n       mae-verify coverage CATALOGUE [--snapshot SNAPSHOT] [--level LEVEL] [COVERAGE]";

/// Remove `FLAG VALUE` from `args`, and return the value.
fn take_flag(args: &mut Vec<String>, flag: &str, what: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == flag) else {
        return Ok(None);
    };
    if i + 1 >= args.len() {
        return Err(format!("{flag} needs {what}"));
    }
    let value = args.remove(i + 1);
    args.remove(i);
    if args.iter().any(|a| a == flag) {
        return Err(format!("{flag} is given twice"));
    }
    Ok(Some(value))
}

/// Remove `--lean EXE` from `args`, and open the checker it names.
fn take_lean(args: &mut Vec<String>) -> Result<Option<LeanChecker>, String> {
    match take_flag(args, "--lean", "the Lean checker's executable")? {
        None => Ok(None),
        Some(exe) => LeanChecker::open(std::path::Path::new(&exe)).map(Some),
    }
}

fn dispatch(mut args: Vec<String>) -> Result<u8, String> {
    if args.first().map(String::as_str) == Some("assemble") {
        return cmd_assemble(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("signers") {
        let [_, path] = args.as_slice() else {
            return Err(USAGE.to_string());
        };
        let list = mae_verify::assemble_sig::Collectors::parse(&read(path)?)?;
        print!("{}", list.allowed_signers()?);
        return Ok(0);
    }
    if args.first().map(String::as_str) == Some("coverage") {
        return cmd_coverage(args.split_off(1));
    }
    let names = take_flag(&mut args, "--names", "a file of evidence names")?;
    let lean = take_lean(&mut args)?;
    let lean = lean.as_ref();
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    match argv.as_slice() {
        ["basis", ..] if lean.is_some() => Err("--lean applies to run and oscal".to_string()),
        ["basis", snap, report] => cmd_basis(snap, report, names.as_deref(), None),
        ["basis", snap, report, out] => cmd_basis(snap, report, names.as_deref(), Some(out)),
        _ if names.is_some() => Err("--names applies to basis".to_string()),
        ["run", snap, cat] => cmd_run(snap, cat, None, None, lean),
        ["run", snap, cat, out] => cmd_run(snap, cat, None, Some(out), lean),
        ["run", snap, cat, "--level", l] => cmd_run(snap, cat, Some(l), None, lean),
        ["run", snap, cat, "--level", l, out] => cmd_run(snap, cat, Some(l), Some(out), lean),
        ["oscal", snap, cat] => cmd_oscal(snap, cat, None, None, lean),
        ["oscal", snap, cat, out] => cmd_oscal(snap, cat, None, Some(out), lean),
        ["oscal", snap, cat, "--level", l] => cmd_oscal(snap, cat, Some(l), None, lean),
        ["oscal", snap, cat, "--level", l, out] => cmd_oscal(snap, cat, Some(l), Some(out), lean),
        ["check", ..] if lean.is_some() => Err("--lean applies to run and oscal".to_string()),
        ["check", snap, formula, claim, cert, age] => cmd_check(snap, formula, claim, cert, age),
        _ => Err(USAGE.to_string()),
    }
}

fn main() -> ExitCode {
    match dispatch(std::env::args().skip(1).collect()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("mae-verify: {e}");
            ExitCode::from(3)
        }
    }
}

fn cmd_run(
    snap: &str,
    cat: &str,
    level: Option<&str>,
    out: Option<&str>,
    lean: Option<&LeanChecker>,
) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let c: Catalogue = json(cat)?;
    let report = run_gated(&s, &c, level, lean)?;
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    emit(&report, text, out)
}

fn cmd_oscal(
    snap: &str,
    cat: &str,
    level: Option<&str>,
    out: Option<&str>,
    lean: Option<&LeanChecker>,
) -> Result<u8, String> {
    let (report, text) = mae_verify::api::oscal(&read(snap)?, &read(cat)?, level, lean)?;
    emit(&report, text, out)
}

/// Write `text`, summarise the report's counts, and return the exit status
/// they call for.
fn emit(report: &Report, text: String, out: Option<&str>) -> Result<u8, String> {
    match out {
        Some(path) => std::fs::write(path, text + "\n").map_err(|e| format!("{path}: {e}"))?,
        None => println!("{text}"),
    }
    let n = &report.counts;
    eprintln!(
        "{} pass, {} fail, {} unknown, {} refused, {} not machine-checkable, of {} ({} not applicable at this level); checked by {}",
        n.pass,
        n.fail,
        n.unknown,
        n.refused,
        n.not_checkable,
        report.results.len(),
        n.not_applicable,
        report.gate.kernels.join(" and ")
    );
    if n.kernel_disagreements > 0 {
        eprintln!(
            "{} verdicts the kernels disagree on, reported unknown: a defect in one of them",
            n.kernel_disagreements
        );
    }
    Ok(if n.fail > 0 {
        1
    } else if n.unknown > 0 || n.refused > 0 || n.not_checkable > 0 {
        2
    } else {
        0
    })
}

fn cmd_coverage(mut args: Vec<String>) -> Result<u8, String> {
    let snap = take_flag(&mut args, "--snapshot", "a snapshot")?;
    let level = take_flag(&mut args, "--level", "a level")?;
    let (cat, out) = match args.as_slice() {
        [cat] => (cat, None),
        [cat, out] if !out.starts_with("--") => (cat, Some(out)),
        _ => return Err(USAGE.to_string()),
    };
    let c: Catalogue = json(cat)?;
    let s = snap.as_deref().map(snapshot).transpose()?;
    let cov = coverage(&c, level.as_deref(), s.as_ref())?;
    let text = serde_json::to_string_pretty(&cov).map_err(|e| e.to_string())?;
    match out {
        Some(path) => std::fs::write(path, text + "\n").map_err(|e| format!("{path}: {e}"))?,
        None => println!("{text}"),
    }
    eprintln!("{}", cov.headline());
    if !cov.summary.entries.is_empty() {
        let e: Vec<String> = cov
            .summary
            .entries
            .iter()
            .map(|(k, n)| format!("{n} {k}"))
            .collect();
        eprintln!("evidence entries: {}", e.join(", "));
    }
    Ok(if cov.has_gaps() { 2 } else { 0 })
}

fn cmd_basis(
    snap: &str,
    report: &str,
    names: Option<&str>,
    out: Option<&str>,
) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let r: Report = exact(report)?;
    let n: BasisNames = match names {
        Some(path) => json(path)?,
        None => BasisNames::default(),
    };
    let b = basis_report(&s, &r, &n)?;
    let text = serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?;
    match out {
        Some(path) => std::fs::write(path, text + "\n").map_err(|e| format!("{path}: {e}"))?,
        None => println!("{text}"),
    }
    let count = |c: Class| b.rows.iter().filter(|r| r.class == c).count();
    eprintln!(
        "{} measured, {} documented, {} stated, {} undecided, of {}",
        count(Class::Measured),
        count(Class::Documented),
        count(Class::Stated),
        count(Class::Undecided),
        b.rows.len()
    );
    Ok(0)
}

fn cmd_check(snap: &str, formula: &str, claim: &str, cert: &str, age: &str) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let f: Formula = exact(formula)?;
    let c: Cert = exact(cert)?;
    let claim = match claim {
        "true" => true,
        "false" => false,
        _ => return Err("the claim is true or false".to_string()),
    };
    let max_closure_age = age
        .parse()
        .map_err(|_| "MAX_CLOSURE_AGE is an integer".to_string())?;
    match check(&s, Policy { max_closure_age }, &f, claim, &c) {
        Ok(_) => {
            println!("accepted");
            Ok(0)
        }
        Err(e) => {
            println!("{e}");
            Ok(1)
        }
    }
}

/// `assemble SNAPSHOT CLAIMS OUT LOG STORE... [--source-kind KIND]`. An
/// error is shown only if it does not look like a credential: a store's
/// paths and contents are not ours to print.
fn cmd_assemble(args: &[String]) -> Result<u8, String> {
    assemble_args(args).map_err(mae_verify::assemble::shown)
}

/// Write `text` to `path` through a new file beside it, renamed into place
/// by [`commit`]: a reader never sees half a file.
fn stage(path: &str, text: &str) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    let tmp = std::path::PathBuf::from(format!("{path}.tmp-{}", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("{path}: {e}"))?;
    let written = f
        .write_all(text.as_bytes())
        .and_then(|()| f.write_all(b"\n"))
        .and_then(|()| f.sync_all());
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{path}: {e}"));
    }
    Ok(tmp)
}

/// Rename staged files into place, in order; on an error, remove what is
/// still staged.
fn commit(staged: &[(std::path::PathBuf, &str)]) -> Result<(), String> {
    for (i, (tmp, path)) in staged.iter().enumerate() {
        if let Err(e) = std::fs::rename(tmp, path) {
            for (t, _) in &staged[i..] {
                let _ = std::fs::remove_file(t);
            }
            return Err(format!("{path}: {e}"));
        }
    }
    Ok(())
}

/// Where `path` will be written: its folder, resolved, and its name. A
/// destination that is a link is refused: the rename would replace the
/// link, not write where it points.
fn destination(path: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::Path::new(path);
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{path} is a link"));
    }
    let name = p
        .file_name()
        .ok_or_else(|| format!("{path} names no file"))?;
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => std::path::Path::new("."),
    };
    let dir = std::fs::canonicalize(parent).map_err(|e| format!("{path}: {e}"))?;
    Ok(dir.join(name))
}

/// SNAPSHOT, OUT and LOG are three different files, however spelled.
fn distinct(snap: &str, out: &str, log: &str) -> Result<(), String> {
    let snap = std::fs::canonicalize(snap).map_err(|e| format!("{snap}: {e}"))?;
    let (out, log) = (destination(out)?, destination(log)?);
    if out == log || out == snap || log == snap {
        return Err("SNAPSHOT, OUT and LOG must be three different files".to_string());
    }
    Ok(())
}

/// Write the snapshot and then the log, each whole: each is staged beside
/// its destination and renamed into place. The log is renamed first and
/// carries the snapshot's SHA-256, so a log beside an older snapshot (a
/// failure between the two renames) shows itself. Nothing is renamed
/// unless both were staged.
fn write_both(
    out: &str,
    snapshot: &serde_json::Value,
    log: &str,
    report: &mut mae_verify::assemble::Log,
) -> Result<(), String> {
    let snap_text = serde_json::to_string_pretty(snapshot).map_err(|e| e.to_string())?;
    report.snapshot_sha256 = Some(mae_verify::assemble::sha256_hex(
        format!("{snap_text}\n").as_bytes(),
    ));
    let log_text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())?;
    let log_tmp = stage(log, &log_text)?;
    let out_tmp = match stage(out, &snap_text) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::remove_file(&log_tmp);
            return Err(e);
        }
    };
    commit(&[(log_tmp, log), (out_tmp, out)])
}

fn assemble_args(args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let source_kind = match args.iter().position(|a| a == "--source-kind") {
        Some(i) if i + 1 < args.len() => {
            let k = args.remove(i + 1);
            args.remove(i);
            k
        }
        Some(_) => return Err("--source-kind needs a kind".to_string()),
        None => mae_verify::assemble::DEFAULT_SOURCE_KIND.to_string(),
    };
    let collectors = take_flag(&mut args, "--collectors", "a collector list")?
        .map(|p| read(&p).and_then(|t| mae_verify::assemble_sig::Collectors::parse(&t)))
        .transpose()?;
    let [snap, claims, out, log, stores @ ..] = args.as_slice() else {
        return Err(USAGE.to_string());
    };
    if stores.is_empty() {
        return Err(USAGE.to_string());
    }
    distinct(snap, out, log)?;
    let map_text = read(snap)?;
    let claims: mae_verify::assemble::Claims = json(claims)?;
    let roots: Vec<std::path::PathBuf> = stores.iter().map(std::path::PathBuf::from).collect();
    // The assembled snapshot must load, or nothing is written.
    let (snapshot, mut report) = mae_verify::assemble_fs::assemble_stores(
        &map_text,
        &claims,
        &source_kind,
        &roots,
        collectors.as_ref(),
    )?;
    write_both(out, &snapshot, log, &mut report)?;
    println!(
        "{} capture(s), {} record(s): {} evidence ({} verified), {} refused, {} unresolved; {} kind(s) closed, {} left open",
        report.captures,
        report.records,
        report.evidence,
        report.verified,
        report.refused.len(),
        report.unresolved.len(),
        report.closed.len(),
        report.not_closed.len()
    );
    let status = |s: &str| report.signatures.iter().filter(|n| n.status == s).count();
    if !report.signatures.is_empty() {
        println!(
            "{} signed capture(s): {} by a listed collector, {} refused, {} unchecked; {} record(s) signed",
            report.signatures.len(),
            status("signed"),
            status("refused"),
            status("unchecked"),
            report.signed
        );
    }
    let clean = status("refused") == 0
        && report.refused.is_empty()
        && report.unresolved.is_empty()
        && report.unverified.is_empty()
        && report.capture_unresolved.is_empty()
        && report.unread == 0
        && report.unpublished == 0
        && report.not_closed.is_empty();
    Ok(if clean { 0 } else { 2 })
}
