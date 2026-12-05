//! `mae-verify`: decide a catalogue against a snapshot, or check one
//! certificate (ADR-123 D9).
//!
//! ```text
//! mae-verify run SNAPSHOT.json CATALOGUE.json [REPORT.json]
//! mae-verify check SNAPSHOT.json FORMULA.json true|false CERT.json MAX_CLOSURE_AGE
//! ```
//!
//! Exit status: 0 every verdict passes (or the certificate is accepted);
//! 1 a verdict fails (or the certificate is refused); 2 a verdict is unknown
//! or refused; 3 an input could not be read.

use std::process::ExitCode;

use mae_verify::report::{run, Catalogue};
use mae_verify::{check, Cert, Formula, Policy, Snapshot};

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn snapshot(path: &str) -> Result<Snapshot, String> {
    Snapshot::from_json(&read(path)?).map_err(|e| format!("{path}: {e}"))
}

fn json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_str(&read(path)?).map_err(|e| format!("{path}: {e}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match argv.as_slice() {
        ["run", snap, cat] => cmd_run(snap, cat, None),
        ["run", snap, cat, out] => cmd_run(snap, cat, Some(out)),
        ["check", snap, formula, claim, cert, age] => cmd_check(snap, formula, claim, cert, age),
        _ => Err("usage: mae-verify run SNAPSHOT CATALOGUE [REPORT]\n       mae-verify check SNAPSHOT FORMULA true|false CERT MAX_CLOSURE_AGE".to_string()),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("mae-verify: {e}");
            ExitCode::from(3)
        }
    }
}

fn cmd_run(snap: &str, cat: &str, out: Option<&str>) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let c: Catalogue = json(cat)?;
    let report = run(&s, &c)?;
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    match out {
        Some(path) => std::fs::write(path, text + "\n").map_err(|e| format!("{path}: {e}"))?,
        None => println!("{text}"),
    }
    let n = &report.counts;
    eprintln!(
        "{} pass, {} fail, {} unknown, {} refused, of {}",
        n.pass,
        n.fail,
        n.unknown,
        n.refused,
        report.results.len()
    );
    Ok(if n.fail > 0 {
        1
    } else if n.unknown > 0 || n.refused > 0 {
        2
    } else {
        0
    })
}

fn cmd_check(snap: &str, formula: &str, claim: &str, cert: &str, age: &str) -> Result<u8, String> {
    let s = snapshot(snap)?;
    let f: Formula = json(formula)?;
    let c: Cert = json(cert)?;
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
