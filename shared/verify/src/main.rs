//! `mae-verify`: decide a catalogue against a snapshot, or check one
//! certificate (ADR-123 D9).
//! @stability: experimental
//!
//! ```text
//! mae-verify run SNAPSHOT.json CATALOGUE.json [--level LEVEL] [REPORT.json]
//! mae-verify oscal SNAPSHOT.json CATALOGUE.json [--level LEVEL] [RESULTS.json]
//! mae-verify check SNAPSHOT.json FORMULA.json true|false CERT.json MAX_CLOSURE_AGE
//! ```
//!
//! `oscal` decides as `run` does and writes the report as OSCAL assessment
//! results (ADR-123 D8) instead, with the same exit status.
//!
//! Exit status: 0 every verdict passes (or the certificate is accepted);
//! 1 a verdict fails (or the certificate is refused); 2 a verdict is unknown
//! or refused, or a requirement is not machine-checkable; 3 an input could
//! not be read.

use std::process::ExitCode;

use mae_verify::report::{run, Catalogue, Report};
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match argv.as_slice() {
        ["run", snap, cat] => cmd_run(snap, cat, None, None),
        ["run", snap, cat, out] => cmd_run(snap, cat, None, Some(out)),
        ["run", snap, cat, "--level", l] => cmd_run(snap, cat, Some(l), None),
        ["run", snap, cat, "--level", l, out] => cmd_run(snap, cat, Some(l), Some(out)),
        ["oscal", snap, cat] => cmd_oscal(snap, cat, None, None),
        ["oscal", snap, cat, out] => cmd_oscal(snap, cat, None, Some(out)),
        ["oscal", snap, cat, "--level", l] => cmd_oscal(snap, cat, Some(l), None),
        ["oscal", snap, cat, "--level", l, out] => cmd_oscal(snap, cat, Some(l), Some(out)),
        ["check", snap, formula, claim, cert, age] => cmd_check(snap, formula, claim, cert, age),
        _ => Err("usage: mae-verify run SNAPSHOT CATALOGUE [--level LEVEL] [REPORT]\n       mae-verify oscal SNAPSHOT CATALOGUE [--level LEVEL] [RESULTS]\n       mae-verify check SNAPSHOT FORMULA true|false CERT MAX_CLOSURE_AGE".to_string()),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("mae-verify: {e}");
            ExitCode::from(3)
        }
    }
}

fn cmd_run(snap: &str, cat: &str, level: Option<&str>, out: Option<&str>) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let c: Catalogue = json(cat)?;
    let report = run(&s, &c, level)?;
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    emit(&report, text, out)
}

fn cmd_oscal(snap: &str, cat: &str, level: Option<&str>, out: Option<&str>) -> Result<u8, String> {
    let (report, text) = mae_verify::api::oscal(&read(snap)?, &read(cat)?, level)?;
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
        "{} pass, {} fail, {} unknown, {} refused, {} not machine-checkable, of {} ({} not applicable at this level)",
        n.pass,
        n.fail,
        n.unknown,
        n.refused,
        n.not_checkable,
        report.results.len(),
        n.not_applicable
    );
    Ok(if n.fail > 0 {
        1
    } else if n.unknown > 0 || n.refused > 0 || n.not_checkable > 0 {
        2
    } else {
        0
    })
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
