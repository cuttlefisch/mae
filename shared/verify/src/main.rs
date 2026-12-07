//! `mae-verify`: decide a catalogue against a snapshot, or check one
//! certificate (ADR-123 D9).
//! @stability: experimental
//!
//! ```text
//! mae-verify run SNAPSHOT.json CATALOGUE.json [--level LEVEL] [REPORT.json] [--lean EXE]
//! mae-verify oscal SNAPSHOT.json CATALOGUE.json [--level LEVEL] [RESULTS.json] [--lean EXE]
//! mae-verify check SNAPSHOT.json FORMULA.json true|false CERT.json MAX_CLOSURE_AGE
//! mae-verify basis SNAPSHOT.json REPORT.json [BASIS.json] [--names NAMES.json]
//! ```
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
//! Exit status: 0 every verdict passes (or the certificate is accepted);
//! 1 a verdict fails (or the certificate is refused); 2 a verdict is unknown
//! or refused, or a requirement is not machine-checkable; 3 an input could
//! not be read.

use std::process::ExitCode;

use mae_verify::basis::{basis_report, BasisNames, Class};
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

const USAGE: &str = "usage: mae-verify run SNAPSHOT CATALOGUE [--level LEVEL] [REPORT] [--lean EXE]\n       mae-verify oscal SNAPSHOT CATALOGUE [--level LEVEL] [RESULTS] [--lean EXE]\n       mae-verify check SNAPSHOT FORMULA true|false CERT MAX_CLOSURE_AGE\n       mae-verify basis SNAPSHOT REPORT [BASIS] [--names NAMES]";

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
