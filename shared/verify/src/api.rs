//! The entry points the editor's surfaces share (ADR-123 D9): JSON text
//! in, JSON text out, every input read strictly.
//!
//! An `Err` is an input that could not be read; a decided result, including
//! a refusal by the kernel, is `Ok`.

use crate::cert::Cert;
use crate::formula::{parse, parse_sx, read_sx, typecheck};
use crate::kernel::{check, Policy};
use crate::lean::LeanChecker;
use crate::model::{exact, strict_json, Snapshot};
use crate::oscal::{assessment_results, sha256_hex, Inputs};
use crate::project::{project, KbNodes, Mapping};
use crate::report::{run, run_gated, Catalogue, Report};

/// Decide a catalogue against a snapshot at `level` (every requirement when
/// `None`) and return the report as JSON. The Rust kernel alone checks it,
/// and the report says so (`gate.kernels`): the editor's surfaces have no
/// Lean checker to run yet. `mae-verify --lean` gates by it.
pub fn run_json(snapshot: &str, catalogue: &str, level: Option<&str>) -> Result<String, String> {
    let s = Snapshot::from_json(snapshot).map_err(|e| format!("snapshot: {e}"))?;
    let c: Catalogue =
        serde_json::from_value(strict_json(catalogue)?).map_err(|e| format!("catalogue: {e}"))?;
    let report = run(&s, &c, level)?;
    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
}

/// What `catalogue`'s verdicts at `level` speak for, and which records the
/// requirements list are in `snapshot` (`mae-verify coverage --snapshot`).
/// It decides nothing.
pub fn coverage(
    snapshot: &str,
    catalogue: &str,
    level: Option<&str>,
) -> Result<crate::coverage::Coverage, String> {
    let s = Snapshot::from_json(snapshot).map_err(|e| format!("snapshot: {e}"))?;
    let c: Catalogue =
        serde_json::from_value(strict_json(catalogue)?).map_err(|e| format!("catalogue: {e}"))?;
    crate::coverage::coverage(&c, level, Some(&s))
}

/// Check one certificate for `claim` about `formula` (S-expression text).
/// `Ok(Ok(()))`: accepted; `Ok(Err(why))`: refused.
pub fn check_json(
    snapshot: &str,
    formula: &str,
    claim: bool,
    certificate: &str,
    max_closure_age: i64,
) -> Result<Result<(), String>, String> {
    let s = Snapshot::from_json(snapshot).map_err(|e| format!("snapshot: {e}"))?;
    let f = parse(formula).map_err(|e| e.to_string())?;
    let c: Cert = exact(strict_json(certificate)?).map_err(|e| format!("certificate: {e}"))?;
    Ok(check(&s, Policy { max_closure_age }, &f, claim, &c)
        .map(|_| ())
        .map_err(|e| e.to_string()))
}

/// The SHA-256 a report binds a formula to, after type checking against a
/// snapshot's schema.
pub fn formula_hash(snapshot: &str, formula: &str) -> Result<String, String> {
    let s = Snapshot::from_json(snapshot).map_err(|e| format!("snapshot: {e}"))?;
    // Kind families are expanded against the snapshot, as a report does.
    let sx = read_sx(formula).map_err(|e| e.to_string())?;
    let sx = crate::family::expand(&sx, &s.kinds).map_err(|e| e.to_string())?;
    let f = parse_sx(&sx).map_err(|e| e.to_string())?;
    typecheck(&s.kinds, &f).map_err(|e| e.to_string())?;
    Ok(f.hash())
}

/// Project a KB's nodes (`maeverify-kbnodes/1`) through a mapping
/// (`maeverify-map/1`) at `instant`, and return the projection as JSON: the
/// snapshot, the diagnostics, and the closure claims it dropped (ADR-123
/// D10).
pub fn project_json(nodes: &str, mapping: &str, instant: i64) -> Result<String, String> {
    // `deny_unknown_fields` on every type, not `exact`: these have no unit
    // variant for it to miss, and `exact` would refuse an explicit `[]`.
    let n: KbNodes =
        serde_json::from_value(strict_json(nodes)?).map_err(|e| format!("nodes: {e}"))?;
    let m: Mapping =
        serde_json::from_value(strict_json(mapping)?).map_err(|e| format!("mapping: {e}"))?;
    let p = project(&n, &m, instant)?;
    serde_json::to_string_pretty(&p).map_err(|e| e.to_string())
}

/// Decide a catalogue against a snapshot, as [`run_json`] does (with
/// `lean`, gated by the Lean checker as well), and export the report as
/// OSCAL assessment results (ADR-123 D8). The export names both inputs by
/// the SHA-256 of the text given here. Returns the report too, for a caller
/// that needs its counts.
pub fn oscal(
    snapshot: &str,
    catalogue: &str,
    level: Option<&str>,
    lean: Option<&LeanChecker>,
) -> Result<(Report, String), String> {
    let s = Snapshot::from_json(snapshot).map_err(|e| format!("snapshot: {e}"))?;
    let c: Catalogue =
        serde_json::from_value(strict_json(catalogue)?).map_err(|e| format!("catalogue: {e}"))?;
    let report = run_gated(&s, &c, level, lean)?;
    let doc = assessment_results(&Inputs {
        report: &report,
        catalogue: &c,
        snapshot_sha256: &sha256_hex(snapshot),
        catalogue_sha256: &sha256_hex(catalogue),
    })?;
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    Ok((report, text))
}

/// [`oscal`]'s document alone.
pub fn oscal_json(snapshot: &str, catalogue: &str, level: Option<&str>) -> Result<String, String> {
    oscal(snapshot, catalogue, level, None).map(|(_, text)| text)
}
