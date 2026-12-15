//! `kb-upgrade-probe`: the upgrade check's steps (see `mae_kb::upgrade_probe`).
//!
//!   kb-upgrade-probe fixture --dir DIR
//!   kb-upgrade-probe seed    --dir DIR --store PATH     (run by the base build)
//!   kb-upgrade-probe check   --dir DIR --store PATH --event EVENT   (head build)
//!
//! EVENT is none, delete-hidden or delete-scratch. Each step prints one JSON
//! line on stdout, diagnostics on stderr. Exit 0 ok, 1 the check failed, 2 a
//! usage or I/O error.

use mae_kb::upgrade_probe::{self, Event};
use std::path::PathBuf;
use std::process::ExitCode;

fn arg(args: &[String], name: &str) -> Result<String, String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
        .ok_or_else(|| format!("missing {name}"))
}

fn run(args: &[String]) -> Result<(serde_json::Value, bool), String> {
    let step = args.first().ok_or("missing step: fixture, seed or check")?;
    let dir = PathBuf::from(arg(args, "--dir")?);
    let store = || -> Result<mae_kb::CozoKbStore, String> {
        mae_kb::CozoKbStore::open(PathBuf::from(arg(args, "--store")?)).map_err(|e| e.to_string())
    };
    match step.as_str() {
        "fixture" => {
            upgrade_probe::fixture(&dir).map_err(|e| e.to_string())?;
            let declared = upgrade_probe::declared(&dir).len();
            Ok((
                serde_json::json!({ "step": "fixture", "declared": declared }),
                true,
            ))
        }
        "seed" => {
            let r = upgrade_probe::seed(&dir, &store()?)?;
            Ok((serde_json::json!({ "step": "seed", "report": r }), true))
        }
        "check" => {
            let event: Event = arg(args, "--event")?.parse()?;
            let r = upgrade_probe::check(&dir, &store()?, event)?;
            let ok = r.ok;
            Ok((serde_json::json!({ "step": "check", "report": r }), ok))
        }
        other => Err(format!("unknown step {other:?}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok((json, ok)) => {
            println!("{json}");
            if ok {
                ExitCode::SUCCESS
            } else {
                eprintln!("kb-upgrade-probe: a declared node is missing, a pass failed, or the fast path never ran");
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("kb-upgrade-probe: {e}");
            ExitCode::from(2)
        }
    }
}
