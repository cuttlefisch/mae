//! Deciding a catalogue of requirements into a report (ADR-123 D8).
//!
//! Each requirement's formula is type-checked, decided by the prover, and
//! the prover's certificate is checked by the kernel before its verdict is
//! reported. A certificate the kernel refuses makes the verdict unknown and
//! is reported as a prover defect: never a pass.
//!
//! The report never says "compliant": it counts pass, fail and unknown.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::cert::Cert;
use crate::formula::{parse, typecheck, Formula};
use crate::kernel::{check, Policy};
use crate::model::Snapshot;
use crate::prove::{prove, Outcome};

/// The format tag a catalogue must carry.
pub const CATALOGUE_FORMAT: &str = "maeverify-catalogue/1";
/// The format tag of a report.
pub const REPORT_FORMAT: &str = "maeverify-report/1";

/// One requirement: an id, its formula as written, and the text it
/// implements.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub id: String,
    /// The formula, as an S-expression.
    pub formula: String,
    /// The framework text this formula implements, quoted.
    #[serde(default)]
    pub quote: String,
}

/// A catalogue: requirements and the policy they are decided under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    pub format: String,
    /// The oldest closure claim (seconds before the instant) accepted.
    pub max_closure_age: i64,
    pub requirements: Vec<Requirement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Pass,
    Fail,
    Unknown,
    /// The formula could not be read or type-checked: nothing was decided.
    Refused,
}

/// One requirement's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Result1 {
    pub id: String,
    pub verdict: Verdict,
    /// The formula decided, in its JSON form, and its hash.
    pub formula: Option<Formula>,
    pub formula_sha256: Option<String>,
    /// The certificate the kernel accepted, for a pass or a fail.
    pub certificate: Option<Cert>,
    /// For an unknown or a refusal: why.
    pub blockers: Vec<String>,
    /// The closure claims a pass or a fail relied on.
    pub closures: Vec<String>,
    /// A pass with a quantifier over an empty domain.
    pub vacuous: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub pass: usize,
    pub fail: usize,
    pub unknown: usize,
    pub refused: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub format: String,
    pub instant: i64,
    pub counts: Counts,
    pub results: Vec<Result1>,
}

fn has_empty_each(c: &Cert) -> bool {
    match c {
        Cert::Each { items } => items.is_empty() || items.iter().any(|i| has_empty_each(&i.p)),
        Cert::Atom | Cert::NoPathTrue { .. } | Cert::NoPathFalse { .. } => false,
        Cert::Not { p }
        | Cert::Pick { p, .. }
        | Cert::ImpLeft { p }
        | Cert::ImpRight { p }
        | Cert::Witness { p, .. } => has_empty_each(p),
        Cert::All { ps } => ps.iter().any(has_empty_each),
        Cert::ImpBoth { a, b } => has_empty_each(a) || has_empty_each(b),
        Cert::AtLeastTrue { items } => items.iter().any(|i| has_empty_each(&i.p)),
        Cert::AtLeastFalse { excluded } => excluded.iter().any(|i| has_empty_each(&i.p)),
    }
}

/// Decide one requirement.
pub fn decide(snap: &Snapshot, policy: Policy, req: &Requirement) -> Result1 {
    let mut r = Result1 {
        id: req.id.clone(),
        verdict: Verdict::Refused,
        formula: None,
        formula_sha256: None,
        certificate: None,
        blockers: Vec::new(),
        closures: Vec::new(),
        vacuous: false,
    };
    let f = match parse(&req.formula).and_then(|f| typecheck(&snap.kinds, &f).map(|()| f)) {
        Ok(f) => f,
        Err(e) => {
            r.blockers.push(e.to_string());
            return r;
        }
    };
    r.formula_sha256 = Some(f.hash());
    let (claim, cert) = match prove(snap, policy, &f) {
        Outcome::True(c) => (true, c),
        Outcome::False(c) => (false, c),
        Outcome::Unknown(why) => {
            r.verdict = Verdict::Unknown;
            r.blockers = why.into_iter().collect();
            r.formula = Some(f);
            return r;
        }
    };
    match check(snap, policy, &f, claim, &cert) {
        Ok(acc) => {
            r.verdict = if claim { Verdict::Pass } else { Verdict::Fail };
            r.vacuous = claim && has_empty_each(&cert);
            r.closures = acc.closures.into_iter().collect();
            r.certificate = Some(cert);
        }
        Err(e) => {
            // A prover defect: report it, decide nothing.
            r.verdict = Verdict::Unknown;
            r.blockers.push(format!(
                "prover defect: the kernel refused its certificate: {e}"
            ));
        }
    }
    r.formula = Some(f);
    r
}

/// Decide every requirement of a catalogue.
pub fn run(snap: &Snapshot, cat: &Catalogue) -> Result<Report, String> {
    if cat.format != CATALOGUE_FORMAT {
        return Err(format!("the catalogue's format is not {CATALOGUE_FORMAT}"));
    }
    let mut ids = BTreeSet::new();
    for r in &cat.requirements {
        if !ids.insert(&r.id) {
            return Err(format!("the requirement id {:?} is used twice", r.id));
        }
    }
    let policy = Policy {
        max_closure_age: cat.max_closure_age,
    };
    let results: Vec<Result1> = cat
        .requirements
        .iter()
        .map(|r| decide(snap, policy, r))
        .collect();
    let mut counts = Counts::default();
    for r in &results {
        match r.verdict {
            Verdict::Pass => counts.pass += 1,
            Verdict::Fail => counts.fail += 1,
            Verdict::Unknown => counts.unknown += 1,
            Verdict::Refused => counts.refused += 1,
        }
    }
    Ok(Report {
        format: REPORT_FORMAT.to_string(),
        instant: snap.instant,
        counts,
        results,
    })
}
