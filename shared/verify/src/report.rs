//! Deciding a catalogue of requirements into a report (ADR-123 D7, D8).
//!
//! A catalogue is checked whole before anything is decided: its ids, its
//! levels, what each requirement refines or replaces, and its definitions.
//! Each requirement's formula is then expanded, type-checked, decided by the
//! prover, and the prover's certificate is checked by the kernel before its
//! verdict is reported. A certificate the kernel refuses makes the verdict
//! unknown and is reported as a prover defect: never a pass.
//!
//! With a Lean checker, every pass and fail is then sent to it as well, and
//! stands only if it accepts the same certificate (ADR-123 D1: the Lean
//! checker is the authoritative gate). The report records which kernels
//! checked it.
//!
//! The report never says "compliant": it counts pass, fail, unknown,
//! refused and not machine-checkable.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::cert::Cert;
use crate::define::{Definition, Library};
use crate::formula::{parse_sx, typecheck, Formula};
use crate::kernel::{check, Policy};
use crate::lean::{case, Answer, LeanChecker};
use crate::model::Snapshot;
use crate::prove::{prove, Outcome};

/// The format tag a catalogue must carry.
pub const CATALOGUE_FORMAT: &str = "maeverify-catalogue/1";
/// The format tag of a report.
/// `/2` added `gate` and `kernel_disagreements`: a `/1` report was checked by
/// the Rust kernel alone. `/3` added "any of" groups (`any_of`,
/// `alternative_of`, `counts.alternatives`): a reader of `/2` would count an
/// alternative's fail as a requirement failing.
pub const REPORT_FORMAT: &str = "maeverify-report/3";

/// One requirement.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub id: String,
    /// The formula, as an S-expression. Absent: the requirement is not
    /// machine-checkable, and is counted as such.
    #[serde(default)]
    pub formula: Option<String>,
    /// The framework text this requirement implements, quoted.
    #[serde(default)]
    pub quote: String,
    /// The lowest level at which it applies; absent, every level.
    #[serde(default)]
    pub level: Option<String>,
    /// A requirement at a lower level that this one strengthens. Its
    /// formula must be `(and REFINED-FORMULA more …)`.
    #[serde(default)]
    pub refines: Option<String>,
    /// A requirement this one stands in for (a compensating measure). Both
    /// are decided and reported.
    #[serde(default)]
    pub replaces: Option<String>,
    /// Why a replacement is acceptable; required with `replaces`.
    #[serde(default)]
    pub justification: String,
    /// Who approved the formula as meaning the quoted text.
    #[serde(default)]
    pub approved_by: Option<String>,
    /// An "any of" group: met when at least one of these requirements is.
    /// A group states no formula; its formula is the disjunction of theirs,
    /// decided like any other, so a pass or fail still carries a certificate
    /// the kernels check. Each alternative is also decided and reported.
    #[serde(default)]
    pub any_of: Vec<String>,
    /// The records its procedures must leave behind (`crate::coverage`).
    /// Decides nothing: coverage reports whether they exist.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<crate::coverage::EvidenceNeed>,
}

/// A catalogue: requirements, the definitions they use, their levels, and
/// the policy they are decided under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    pub format: String,
    /// The oldest closure claim (seconds before the instant) accepted.
    pub max_closure_age: i64,
    /// Levels, lowest first.
    #[serde(default)]
    pub levels: Vec<String>,
    #[serde(default)]
    pub definitions: Vec<Definition>,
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
    /// The requirement has no formula.
    NotCheckable,
}

/// One requirement's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Result1 {
    pub id: String,
    pub verdict: Verdict,
    pub level: Option<String>,
    /// The formula decided, expanded to the core language, and its hash.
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
    pub refines: Option<String>,
    pub replaces: Option<String>,
    /// The applicable requirement that stands in for this one.
    pub replaced_by: Option<String>,
    /// For an "any of" group: its alternatives.
    #[serde(default)]
    pub any_of: Vec<String>,
    /// The applicable "any of" group this requirement is one alternative of.
    /// Its fail alone is not the requirement failing: the group's verdict is.
    #[serde(default)]
    pub alternative_of: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub pass: usize,
    pub fail: usize,
    pub unknown: usize,
    pub refused: usize,
    pub not_checkable: usize,
    /// Requirements above the level decided, left out of the results.
    pub not_applicable: usize,
    /// Results that an applicable replacement stands in for (each is also
    /// counted under its own verdict).
    pub replaced: usize,
    /// Results that are one alternative of an applicable "any of" group (each
    /// is also counted under its own verdict).
    #[serde(default)]
    pub alternatives: usize,
    /// Verdicts the Rust kernel accepted and the Lean checker did not: each
    /// is reported unknown, and each is a defect in one of the kernels.
    pub kernel_disagreements: usize,
}

/// Which kernels checked the report's certificates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    /// `["rust"]`, or `["rust", "lean"]` when every pass and fail was also
    /// checked by the Lean checker (ADR-123 D1's authoritative gate).
    pub kernels: Vec<String>,
    /// The SHA-256 of the Lean checker's executable, when it checked.
    pub lean_checker_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub format: String,
    pub instant: i64,
    /// The level decided; absent, every requirement.
    pub level: Option<String>,
    pub gate: Gate,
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

/// Refuse a catalogue `run` would refuse: its format, levels, ids, groups,
/// links and definitions.
pub fn check_catalogue(cat: &Catalogue) -> Result<(), String> {
    Checked::new(cat).map(|_| ())
}

/// A checked catalogue: definitions expanded, each requirement's level as
/// an index.
struct Checked<'c> {
    cat: &'c Catalogue,
    lib: Library,
    rank: BTreeMap<&'c str, usize>,
}

impl<'c> Checked<'c> {
    fn new(cat: &'c Catalogue) -> Result<Checked<'c>, String> {
        if cat.format != CATALOGUE_FORMAT {
            return Err(format!("the catalogue's format is not {CATALOGUE_FORMAT}"));
        }
        let mut rank = BTreeMap::new();
        for (i, l) in cat.levels.iter().enumerate() {
            if rank.insert(l.as_str(), i).is_some() {
                return Err(format!("the level {l:?} is listed twice"));
            }
        }
        let mut by_id = BTreeMap::new();
        for r in &cat.requirements {
            if by_id.insert(r.id.as_str(), r).is_some() {
                return Err(format!("the requirement id {:?} is used twice", r.id));
            }
            if let Some(l) = &r.level {
                if !rank.contains_key(l.as_str()) {
                    return Err(format!("{:?}'s level {l:?} is not declared", r.id));
                }
            }
        }
        let checked = Checked {
            cat,
            lib: Library::new(&cat.definitions).map_err(|e| e.to_string())?,
            rank,
        };
        let mut replaced = BTreeSet::new();
        let mut grouped = BTreeSet::new();
        for r in &cat.requirements {
            checked.links(r, &by_id, &mut replaced)?;
            checked.group(r, &by_id, &mut grouped)?;
        }
        Ok(checked)
    }

    /// An "any of" group names at least two other requirements, each in no
    /// other group and applying wherever the group does; it states no
    /// formula of its own.
    fn group(
        &self,
        r: &Requirement,
        by_id: &BTreeMap<&str, &'c Requirement>,
        grouped: &mut BTreeSet<&'c str>,
    ) -> Result<(), String> {
        let id = &r.id;
        if r.any_of.is_empty() {
            return Ok(());
        }
        if r.any_of.len() < 2 {
            return Err(format!("{id:?} is an any-of group of fewer than two"));
        }
        if r.formula.is_some() || r.refines.is_some() {
            return Err(format!(
                "{id:?} is an any-of group: its formula is its alternatives' \
                 disjunction, so it states none and refines nothing"
            ));
        }
        for m in &r.any_of {
            let t = by_id
                .get(m.as_str())
                .filter(|t| t.id != *id)
                .ok_or(format!(
                    "{id:?} lists {m:?}, which is not another requirement"
                ))?;
            if !t.any_of.is_empty() {
                return Err(format!("{id:?} lists {m:?}, which is itself a group"));
            }
            if !grouped.insert(t.id.as_str()) {
                return Err(format!("{m:?} is listed in a group twice"));
            }
            let fewer = match (self.level(r), self.level(t)) {
                (_, None) => false,
                (Some(g), Some(l)) => l > g,
                (None, Some(_)) => true,
            };
            if fewer {
                return Err(format!(
                    "{m:?} applies at fewer levels than its group {id:?}"
                ));
            }
        }
        Ok(())
    }

    /// What `r` refines or replaces exists and is consistent with it.
    fn links(
        &self,
        r: &Requirement,
        by_id: &BTreeMap<&str, &'c Requirement>,
        replaced: &mut BTreeSet<&'c str>,
    ) -> Result<(), String> {
        let id = &r.id;
        if let Some(t) = &r.refines {
            let target = by_id
                .get(t.as_str())
                .ok_or(format!("{id:?} refines {t:?}, which does not exist"))?;
            let (Some(lo), Some(hi)) = (self.level(target), self.level(r)) else {
                return Err(format!("{id:?} refines {t:?}: both need a level"));
            };
            if lo >= hi {
                return Err(format!("{id:?} refines {t:?} at a level no higher than it"));
            }
            if r.formula.is_none() || target.formula.is_none() {
                return Err(format!("{id:?} refines {t:?}: both need a formula"));
            }
        }
        if let Some(t) = &r.replaces {
            if t == id || !by_id.contains_key(t.as_str()) {
                return Err(format!(
                    "{id:?} replaces {t:?}, which is not another requirement"
                ));
            }
            if r.justification.trim().is_empty() {
                return Err(format!("{id:?} replaces {t:?} without a justification"));
            }
            let t: &'c str = by_id[t.as_str()].id.as_str();
            if !replaced.insert(t) {
                return Err(format!("{t:?} is replaced twice"));
            }
        }
        Ok(())
    }

    fn level(&self, r: &Requirement) -> Option<usize> {
        r.level.as_deref().map(|l| self.rank[l])
    }

    fn applies(&self, r: &Requirement, target: Option<usize>) -> bool {
        match (target, self.level(r)) {
            (Some(t), Some(l)) => l <= t,
            _ => true,
        }
    }

    /// The requirement's formula, expanded, parsed and type-checked.
    fn formula(&self, snap: &Snapshot, text: &str) -> Result<Formula, String> {
        let sx = self.lib.expand_text(text).map_err(|e| e.to_string())?;
        let sx = crate::family::expand(&sx, &snap.kinds).map_err(|e| e.to_string())?;
        let f = parse_sx(&sx).map_err(|e| e.to_string())?;
        typecheck(&snap.kinds, &f).map_err(|e| e.to_string())?;
        Ok(f)
    }

    /// A refinement's formula is its target's, conjoined with more.
    fn refinement_ok(&self, snap: &Snapshot, r: &Requirement, f: &Formula) -> Result<(), String> {
        let Some(t) = &r.refines else { return Ok(()) };
        let target = self
            .cat
            .requirements
            .iter()
            .find(|x| &x.id == t)
            .expect("checked in links");
        let tf = self
            .formula(snap, target.formula.as_deref().expect("checked in links"))
            .map_err(|e| format!("refines {t:?}, whose formula is refused: {e}"))?;
        match f {
            Formula::And { ps } if ps.len() >= 2 && ps[0] == tf => Ok(()),
            _ => Err(format!(
                "refines {t:?}, so its formula must be (and <{t}'s formula> more …)"
            )),
        }
    }
}

fn result(r: &Requirement) -> Result1 {
    Result1 {
        id: r.id.clone(),
        verdict: Verdict::Refused,
        level: r.level.clone(),
        formula: None,
        formula_sha256: None,
        certificate: None,
        blockers: Vec::new(),
        closures: Vec::new(),
        vacuous: false,
        refines: r.refines.clone(),
        replaces: r.replaces.clone(),
        replaced_by: None,
        any_of: r.any_of.clone(),
        alternative_of: None,
    }
}

/// Decide one formula: prove it, then have the kernel check the proof.
pub fn decide_formula(snap: &Snapshot, policy: Policy, f: Formula, r: &mut Result1) {
    r.formula_sha256 = Some(f.hash());
    let (claim, cert) = match prove(snap, policy, &f) {
        Outcome::True(c) => (true, c),
        Outcome::False(c) => (false, c),
        Outcome::Unknown(why) => {
            r.verdict = Verdict::Unknown;
            r.blockers = why.into_iter().collect();
            r.formula = Some(f);
            return;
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
}

fn decide(c: &Checked, snap: &Snapshot, policy: Policy, req: &Requirement) -> Result1 {
    let mut r = result(req);
    if !req.any_of.is_empty() {
        decide_group(c, snap, policy, req, &mut r);
        return r;
    }
    let Some(text) = &req.formula else {
        r.verdict = Verdict::NotCheckable;
        return r;
    };
    match requirement_formula(c, snap, req, text) {
        Ok(f) => decide_formula(snap, policy, f, &mut r),
        Err(e) => r.blockers.push(e),
    }
    r
}

/// A requirement's own formula, checked as its refinement requires.
fn requirement_formula(
    c: &Checked,
    snap: &Snapshot,
    req: &Requirement,
    text: &str,
) -> Result<Formula, String> {
    c.formula(snap, text)
        .and_then(|f| c.refinement_ok(snap, req, &f).map(|()| f))
}

/// An "any of" group: `(or …)` over its alternatives' formulas, decided like
/// any formula. An alternative with no formula could still be met, so the
/// others failing is reported unknown, never a fail; and a refused
/// alternative refuses the group.
fn decide_group(c: &Checked, snap: &Snapshot, policy: Policy, req: &Requirement, r: &mut Result1) {
    let mut ps = Vec::new();
    let mut unchecked = Vec::new();
    for id in &req.any_of {
        let m = c
            .cat
            .requirements
            .iter()
            .find(|x| &x.id == id)
            .expect("checked in group");
        let Some(text) = &m.formula else {
            unchecked.push(id.as_str());
            continue;
        };
        match requirement_formula(c, snap, m, text) {
            Ok(f) => ps.push(f),
            Err(e) => {
                r.blockers
                    .push(format!("its alternative {id:?} is refused: {e}"));
                return;
            }
        }
    }
    if ps.is_empty() {
        r.verdict = Verdict::NotCheckable;
        return;
    }
    decide_formula(snap, policy, Formula::Or { ps }, r);
    if r.verdict == Verdict::Fail && !unchecked.is_empty() {
        r.verdict = Verdict::Unknown;
        r.certificate = None;
        r.closures.clear();
        r.blockers.push(format!(
            "every alternative with a formula fails, and {unchecked:?} has none to \
             decide, so the group may still be met"
        ));
    }
}

/// Have the Lean checker check every pass and fail in `results`; demote each
/// it does not accept to unknown. Returns how many it demoted.
fn lean_gate(
    snap: &Snapshot,
    policy: Policy,
    results: &mut [Result1],
    lean: &LeanChecker,
) -> Result<usize, String> {
    let mut decided = Vec::new();
    let mut cases = Vec::new();
    for (i, r) in results.iter().enumerate() {
        let claim = match r.verdict {
            Verdict::Pass => true,
            Verdict::Fail => false,
            _ => continue,
        };
        let (Some(f), Some(c)) = (&r.formula, &r.certificate) else {
            return Err(format!(
                "{}: a decided verdict without its formula and certificate",
                r.id
            ));
        };
        decided.push(i);
        cases.push(case(snap, policy, f, claim, c));
    }
    let answers = lean.answers(&cases)?;
    let mut demoted = 0;
    for (i, a) in decided.into_iter().zip(answers) {
        if let Answer::Refuse(why) = a {
            let r = &mut results[i];
            let cert = r
                .certificate
                .take()
                .and_then(|c| serde_json::to_string(&c).ok())
                .unwrap_or_default();
            r.blockers.push(format!(
                "the kernels disagree: the Rust kernel accepted this certificate for {:?} and the Lean checker answered {why:?}, so one of them has a defect and nothing is decided; the certificate: {cert}",
                r.verdict
            ));
            r.verdict = Verdict::Unknown;
            r.closures.clear();
            r.vacuous = false;
            demoted += 1;
        }
    }
    Ok(demoted)
}

/// Decide every requirement of a catalogue that applies at `level` (every
/// requirement when `level` is `None`), with the Rust kernel alone.
pub fn run(snap: &Snapshot, cat: &Catalogue, level: Option<&str>) -> Result<Report, String> {
    run_gated(snap, cat, level, None)
}

/// As [`run`], and with `lean`, have the Lean checker check every pass and
/// fail as well (ADR-123 D1). An error, and no report, when the checker
/// cannot answer every case.
pub fn run_gated(
    snap: &Snapshot,
    cat: &Catalogue,
    level: Option<&str>,
    lean: Option<&LeanChecker>,
) -> Result<Report, String> {
    let c = Checked::new(cat)?;
    let target = match level {
        None => None,
        Some(l) => Some(
            *c.rank
                .get(l)
                .ok_or(format!("the level {l:?} is not declared"))?,
        ),
    };
    let policy = Policy {
        max_closure_age: cat.max_closure_age,
    };
    let mut counts = Counts::default();
    let mut results = Vec::new();
    for req in &cat.requirements {
        if c.applies(req, target) {
            results.push(decide(&c, snap, policy, req));
        } else {
            counts.not_applicable += 1;
        }
    }
    if let Some(l) = lean {
        counts.kernel_disagreements = lean_gate(snap, policy, &mut results, l)?;
    }
    let by: BTreeMap<String, String> = results
        .iter()
        .filter_map(|r| r.replaces.clone().map(|t| (t, r.id.clone())))
        .collect();
    let group_of: BTreeMap<String, String> = results
        .iter()
        .flat_map(|g| g.any_of.iter().map(|m| (m.clone(), g.id.clone())))
        .collect();
    for r in &mut results {
        r.replaced_by = by.get(&r.id).cloned();
        counts.replaced += usize::from(r.replaced_by.is_some());
        r.alternative_of = group_of.get(&r.id).cloned();
        counts.alternatives += usize::from(r.alternative_of.is_some());
        match r.verdict {
            Verdict::Pass => counts.pass += 1,
            Verdict::Fail => counts.fail += 1,
            Verdict::Unknown => counts.unknown += 1,
            Verdict::Refused => counts.refused += 1,
            Verdict::NotCheckable => counts.not_checkable += 1,
        }
    }
    Ok(Report {
        format: REPORT_FORMAT.to_string(),
        instant: snap.instant,
        level: level.map(str::to_string),
        gate: Gate {
            kernels: match lean {
                None => vec!["rust".to_string()],
                Some(_) => vec!["rust".to_string(), "lean".to_string()],
            },
            lean_checker_sha256: lean.map(|l| l.sha256().to_string()),
        },
        counts,
        results,
    })
}
