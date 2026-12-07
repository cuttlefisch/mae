//! What each verdict rests on: its evidence basis (ADR-123 D7).
//!
//! A report says whether each requirement passes. Its reader also needs to
//! know what a verdict rests on: a measurement, a document, or only what the
//! snapshot states. This module reads that off each pass's and fail's
//! certificate, and changes no verdict.
//!
//! # The rule
//!
//! A verdict asserts a proposition: the formula `F` for a pass, `(not F)`
//! for a fail. Its certificate proves that proposition. The **basis** is
//! the set of objects whose presence the proof uses:
//! - the object of every `witness` (an `exists` proved true, or a `forall`
//!   proved false);
//! - every item of an `at-least-true` (the `n` objects counted);
//! - for a `no-path-false`, the path: its first object, then each edge and
//!   the object it enters.
//!
//! The objects a proof only enumerates are never basis, wherever they sit:
//! the items of an `each` (a `forall` proved true, or an `exists` proved
//! false), the excluded objects of an `at-least-false`, and the invariant,
//! excluded and blocked objects of a `no-path-true`. Each of these proofs
//! covers every object of a closed kind, so it rests on the closure claim
//! (reported separately), not on any one object: deleting an enumerated
//! object leaves it true. The walk does go into each enumerated item's own
//! proof, since that proof can name witnesses of its own.
//!
//! **Polarity** is what decides between the two. The claim the kernel
//! checks at each node flips under `not`, and in an `implies` antecedent:
//! `imp-left` proves the antecedent false, and `imp-both` proves it true
//! while the implication is false. At a quantifier the claim then fixes the
//! certificate (`kernel::Kernel::quantifier`): the existential case is a
//! `witness`, the universal one an `each`. So the certificate's shape *is*
//! the polarity analysis, done by the kernel and checked against the
//! formula. This module reads it, and re-runs the kernel (below) so that it
//! never reads a shape the kernel would not accept.
//!
//! Polarity is **not** taken relative to the formula as written. That
//! reading would drop a fail's contradicting record, which sits under a
//! `not`, and it would give `(not (forall (e evidence) (not P)))` and
//! `(exists (e evidence) P)` different bases, although both are proved by
//! the same object.
//!
//! ## Worked example
//!
//! In `examples/evidence/`, `mfa.servers` is
//! `(forall (a asset) (implies server? (and (shown 2 a …) (not (contradicted a …)))))`.
//! - **The pass.** The `forall` is proved by an `each` over the assets: no
//!   asset is basis. Each server's `shown 2` is an `at-least-true` over two
//!   sources, and each source is shown by a `witness`: the scanner's and
//!   the identity provider's records. Those four records are the basis. The
//!   `(not (contradicted …))` is an `exists` proved false: an `each` over
//!   *every* evidence record, the assistant's `inferred` one included. None
//!   of them is basis. The row is `measured`: two of the records are
//!   observed.
//! - **The fail.** Add a usable record saying MFA is off on `web-1`, and
//!   the `forall` is proved false by a `witness`, `web-1`, whose
//!   consequent fails because `contradicted` is proved true by a `witness`:
//!   the new record. The basis is `web-1` and that record, and nothing else.
//!
//! # Classes
//!
//! Each listed evidence record has a weight:
//! - `measured`, when its method is one of [`BasisNames::measured`];
//! - `documented`, when its method is one of [`BasisNames::documented`];
//! - none, when its method is anything else (`inferred`, unknown, a name
//!   the catalogue does not list), when it is not known to be verified, or
//!   when its kind has the [`BasisNames::asserted_by`] attribute and its
//!   asserter is unknown (the attribute is missing): a record whose author
//!   cannot be named is a statement, whatever its method. A record whose
//!   asserter is absent (null) is weighed by its method: a measurement
//!   rests on nobody's word.
//!
//! A row's class is the highest weight among its records. A row whose
//! records all weigh nothing is `stated`, as is a row with no record at
//! all: it rests on the snapshot's own attributes. Unknown, refused and
//! not-checkable rows are `undecided`, with no basis.
//!
//! The evidence kinds are the kind [`BasisNames::evidence`] names and every
//! kind named `<it>-<asset kind>`, as the snapshot assembler declares them.
//! The evidence kind and its attribute names are parameters
//! ([`BasisNames`]); the defaults are the documented model's
//! (`docs/verification/evidence-requirements.md`).
//!
//! # What is checked
//!
//! Every pass and fail is checked again by the kernel against the snapshot
//! given, with its formula's hash and its closure claims compared. A report
//! that was not decided over this snapshot is refused, never described. The
//! catalogue's closure-age policy is not in the report, so it is not
//! re-applied: each closure claim's age is reported instead.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::assemble_provenance::UNKNOWN;
use crate::cert::{Cert, Item};
use crate::formula::Formula;
use crate::kernel::{check, Policy};
use crate::model::{Cell, Snapshot, Ty, Val};
use crate::report::{Report, Result1, Verdict, REPORT_FORMAT};

/// The format tag of a basis document.
pub const BASIS_FORMAT: &str = "maeverify-basis/1";

/// The names of the evidence model, which the kernel does not build in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BasisNames {
    /// The kind of an evidence record. Every kind named `<evidence>-<asset
    /// kind>` is one too: an edge's end is one kind, so the snapshot
    /// assembler declares one evidence kind per asset kind (`evidence-vm`).
    pub evidence: String,
    /// Its method attribute (a symbol).
    pub method: String,
    /// When it was collected (an integer, unix seconds).
    pub collected_at: String,
    /// Whether its record verified (a boolean). `None`: the catalogue does
    /// not model verification, and a record's method alone weighs it.
    pub verified: Option<String>,
    /// Methods that measure.
    pub measured: Vec<String>,
    /// Methods that document without measuring.
    pub documented: Vec<String>,
    /// Who asserted the record (a symbol), unknown when the attribute is
    /// missing. Optional in the schema: a kind without it weighs every
    /// record by its method. `None`: not modelled.
    pub asserted_by: Option<String>,
}

impl Default for BasisNames {
    fn default() -> BasisNames {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        BasisNames {
            evidence: "evidence".to_string(),
            method: "method".to_string(),
            collected_at: "collected_at".to_string(),
            verified: Some("verified".to_string()),
            measured: s(&["observed"]),
            documented: s(&["declared", "attested"]),
            asserted_by: Some("asserted_by".to_string()),
        }
    }
}

/// What a verdict rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    Undecided,
    /// No record that weighs anything: the snapshot's own attributes.
    Stated,
    /// At least one documenting record, and none measuring.
    Documented,
    /// At least one measuring record.
    Measured,
}

/// One evidence record a verdict rests on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    /// `None`: unknown or absent.
    pub method: Option<String>,
    /// `None`: unknown or absent, or verification is not modelled.
    pub verified: Option<bool>,
    /// Who asserted it, [`UNKNOWN`] when nobody can say; `None`: absent, or
    /// not modelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asserted_by: Option<String>,
    /// The instant minus when it was collected, in seconds. Negative for a
    /// record dated after the instant; `None` when the date is not known.
    pub age: Option<i64>,
    /// The weight it lends the row: `stated` when none.
    pub weight: Class,
}

/// One closure claim a verdict relied on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosureUse {
    pub kind: String,
    pub as_of: i64,
    /// The instant minus `as_of`.
    pub age: i64,
    /// The objects the claim itself rests on.
    pub basis: Vec<String>,
}

/// One requirement's basis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub id: String,
    pub verdict: Verdict,
    pub class: Class,
    /// For a passing "any of" group: the alternative its certificate picks.
    pub picked: Option<String>,
    /// Every object the verdict rests on, in the certificate's order.
    pub objects: Vec<String>,
    /// The evidence records among them, in the same order.
    pub evidence: Vec<Record>,
    /// The largest and smallest known `age` among `evidence`.
    pub oldest_age: Option<i64>,
    pub newest_age: Option<i64>,
    pub closures: Vec<ClosureUse>,
}

/// A report's bases, as written by `mae-verify basis`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BasisReport {
    pub format: String,
    pub instant: i64,
    pub names: BasisNames,
    pub rows: Vec<Row>,
}

/// Every row's basis, under a format tag.
pub fn basis_report(
    snap: &Snapshot,
    report: &Report,
    names: &BasisNames,
) -> Result<BasisReport, String> {
    Ok(BasisReport {
        format: BASIS_FORMAT.to_string(),
        instant: snap.instant,
        names: names.clone(),
        rows: basis(snap, report, names)?,
    })
}

/// The basis of every result in `report`, which must have been decided over
/// `snap`. An `Err` when it was not, or when `names` do not name an evidence
/// kind of the snapshot's schema.
pub fn basis(snap: &Snapshot, report: &Report, names: &BasisNames) -> Result<Vec<Row>, String> {
    if report.format != REPORT_FORMAT {
        return Err(format!("the report's format is not {REPORT_FORMAT}"));
    }
    if report.instant != snap.instant {
        return Err(format!(
            "the report was decided at {}, the snapshot is at {}",
            report.instant, snap.instant
        ));
    }
    let kinds = evidence_kinds(snap, names)?;
    report
        .results
        .iter()
        .map(|r| row(snap, report, names, &kinds, r))
        .collect()
}

/// The snapshot's evidence kinds: the one `names` gives, and each
/// `<evidence>-<asset kind>`.
fn evidence_kinds<'s>(snap: &'s Snapshot, n: &BasisNames) -> Result<BTreeSet<&'s str>, String> {
    let prefix = format!("{}-", n.evidence);
    let kinds: BTreeSet<&str> = snap
        .kinds
        .keys()
        .map(String::as_str)
        .filter(|k| *k == n.evidence || k.starts_with(&prefix))
        .collect();
    if kinds.is_empty() {
        return Err(format!(
            "the snapshot declares no kind {:?} or {prefix}… to read evidence from",
            n.evidence
        ));
    }
    for k in &kinds {
        check_names(snap, k, n)?;
    }
    Ok(kinds)
}

/// The names must be the schema's: a misspelt kind or attribute would make
/// every row `stated`, silently.
fn check_names(snap: &Snapshot, kind: &str, n: &BasisNames) -> Result<(), String> {
    let k = &snap.kinds[kind];
    let attrs = [
        (Some(&n.method), Ty::Sym),
        (Some(&n.collected_at), Ty::Int),
        (n.verified.as_ref(), Ty::Bool),
    ];
    for (a, ty) in attrs {
        let Some(a) = a else { continue };
        if k.attrs.get(a) != Some(&ty) {
            return Err(format!("the kind {kind:?} has no {ty} attribute {a:?}"));
        }
    }
    if let Some(a) = &n.asserted_by {
        if k.attrs.get(a).is_some_and(|t| *t != Ty::Sym) {
            return Err(format!("the kind {kind:?}'s attribute {a:?} is not a sym"));
        }
    }
    if let Some(m) = n.measured.iter().find(|m| n.documented.contains(m)) {
        return Err(format!(
            "the method {m:?} is named both measured and documented"
        ));
    }
    Ok(())
}

fn row(
    snap: &Snapshot,
    report: &Report,
    names: &BasisNames,
    kinds: &BTreeSet<&str>,
    r: &Result1,
) -> Result<Row, String> {
    let mut row = Row {
        id: r.id.clone(),
        verdict: r.verdict,
        class: Class::Undecided,
        picked: None,
        objects: Vec::new(),
        evidence: Vec::new(),
        oldest_age: None,
        newest_age: None,
        closures: Vec::new(),
    };
    let Some(cert) = rechecked(snap, r).map_err(|e| format!("{}: {e}", r.id))? else {
        return Ok(row);
    };
    row.picked = picked(report, r, cert).map_err(|e| format!("{}: {e}", r.id))?;
    let mut w = Walk {
        snap,
        seen: BTreeSet::new(),
        out: Vec::new(),
    };
    w.cert(cert);
    row.objects = w.out;
    row.evidence = row
        .objects
        .iter()
        .filter_map(|id| snap.lookup(id))
        .filter(|&i| kinds.contains(snap.objects[i].kind.as_str()))
        .map(|i| record(snap, names, i))
        .collect();
    let ages = || row.evidence.iter().filter_map(|e| e.age);
    row.oldest_age = ages().max();
    row.newest_age = ages().min();
    row.class = row
        .evidence
        .iter()
        .map(|e| e.weight)
        .max()
        .unwrap_or(Class::Stated);
    row.closures = r
        .closures
        .iter()
        .map(|k| closure_use(snap, k).map_err(|e| format!("{}: {e}", r.id)))
        .collect::<Result<_, _>>()?;
    Ok(row)
}

/// A closure claim the kernel accepted, with its age.
fn closure_use(snap: &Snapshot, kind: &str) -> Result<ClosureUse, String> {
    let c = snap
        .closed
        .get(kind)
        .ok_or(format!("the kind {kind:?} is not closed"))?;
    Ok(ClosureUse {
        kind: kind.to_string(),
        as_of: c.as_of,
        age: snap
            .instant
            .checked_sub(c.as_of)
            .ok_or(format!("the closure of {kind:?} has no age"))?,
        basis: c.basis.clone(),
    })
}

/// A pass's or fail's certificate, once the kernel accepts it again over
/// `snap` and it relied on exactly the closure claims the report lists.
/// `None` for any other verdict.
fn rechecked<'r>(snap: &Snapshot, r: &'r Result1) -> Result<Option<&'r Cert>, String> {
    let claim = match r.verdict {
        Verdict::Pass => true,
        Verdict::Fail => false,
        _ => return Ok(None),
    };
    let (Some(f), Some(c)) = (&r.formula, &r.certificate) else {
        return Err("a decided verdict without its formula and certificate".to_string());
    };
    if r.formula_sha256.as_deref() != Some(f.hash().as_str()) {
        return Err("the formula does not have the hash the report gives".to_string());
    }
    // Any closure age: the report does not carry the catalogue's policy, and
    // the ages are reported instead. (A claim dated after the instant is
    // still refused.)
    let policy = Policy {
        max_closure_age: i64::MAX,
    };
    let acc = check(snap, policy, f, claim, c).map_err(|e| {
        format!("the certificate does not prove the verdict over this snapshot: {e}")
    })?;
    if acc.closures.iter().ne(r.closures.iter()) {
        return Err("the report lists other closure claims than the certificate uses".to_string());
    }
    Ok(Some(c))
}

/// For a passing "any of" group, the alternative its `or` picks. The
/// group's formula is the `or` of the alternatives that have a formula, in
/// order (`report::decide_group`), so an alternative with none shifts the
/// index; the picked formula must be that alternative's.
fn picked(report: &Report, r: &Result1, cert: &Cert) -> Result<Option<String>, String> {
    if r.any_of.is_empty() || r.verdict != Verdict::Pass {
        return Ok(None);
    }
    let (Some(Formula::Or { ps }), Cert::Pick { i, .. }) = (&r.formula, cert) else {
        return Err("a passing group whose proof does not pick an alternative".to_string());
    };
    let mut with_formula = Vec::new();
    for id in &r.any_of {
        let alt = report
            .results
            .iter()
            .find(|x| &x.id == id)
            .ok_or(format!("its alternative {id:?} is not in the report"))?;
        if let Some(f) = &alt.formula {
            with_formula.push((id, f));
        }
    }
    match with_formula.get(*i) {
        Some((id, f)) if ps.get(*i) == Some(*f) => Ok(Some((*id).clone())),
        _ => Err(format!(
            "the alternative picked, at {i}, is not one of {:?}",
            r.any_of
        )),
    }
}

fn record(snap: &Snapshot, names: &BasisNames, i: usize) -> Record {
    let o = &snap.objects[i];
    let method = match o.cell(&names.method) {
        Cell::Known(Val::Sym(s)) => Some(s),
        _ => None,
    };
    let verified = names.verified.as_ref().and_then(|v| match o.cell(v) {
        Cell::Known(Val::Bool(b)) => Some(b),
        _ => None,
    });
    let age = match o.cell(&names.collected_at) {
        Cell::Known(Val::Int(t)) => snap.instant.checked_sub(t),
        _ => None,
    };
    let modelled = |a: &&String| snap.kinds[o.kind.as_str()].attrs.contains_key(*a);
    let (asserted_by, anonymous) = match names.asserted_by.as_ref().filter(modelled) {
        Some(a) => match o.cell(a) {
            // Spelt out, as a hand-written snapshot may, it is unknown too.
            Cell::Known(Val::Sym(s)) => (Some(s.clone()), s == UNKNOWN),
            Cell::Unknown => (Some(UNKNOWN.to_string()), true),
            _ => (None, false),
        },
        None => (None, false),
    };
    let trusted = (names.verified.is_none() || verified == Some(true)) && !anonymous;
    let weight = match &method {
        Some(m) if trusted && names.measured.contains(m) => Class::Measured,
        Some(m) if trusted && names.documented.contains(m) => Class::Documented,
        _ => Class::Stated,
    };
    Record {
        id: o.id.clone(),
        method,
        verified,
        asserted_by,
        age,
        weight,
    }
}

/// Collects the basis of a certificate the kernel has accepted.
struct Walk<'a> {
    snap: &'a Snapshot,
    seen: BTreeSet<String>,
    out: Vec<String>,
}

impl Walk<'_> {
    fn add(&mut self, id: &str) {
        if self.seen.insert(id.to_string()) {
            self.out.push(id.to_string());
        }
    }

    fn cert(&mut self, c: &Cert) {
        match c {
            Cert::Atom => {}
            Cert::Not { p } | Cert::Pick { p, .. } | Cert::ImpLeft { p } | Cert::ImpRight { p } => {
                self.cert(p)
            }
            Cert::All { ps } => ps.iter().for_each(|p| self.cert(p)),
            Cert::ImpBoth { a, b } => {
                self.cert(a);
                self.cert(b);
            }
            Cert::Witness { id, p } => {
                self.add(id);
                self.cert(p);
            }
            Cert::AtLeastTrue { items } => self.items(items, true),
            Cert::Each { items } => self.items(items, false),
            Cert::AtLeastFalse { excluded } => self.items(excluded, false),
            Cert::NoPathTrue {
                src_out,
                blocked,
                dst_out,
                ..
            } => {
                self.items(src_out, false);
                blocked.iter().for_each(|b| self.cert(&b.p));
                self.items(dst_out, false);
            }
            Cert::NoPathFalse {
                edges,
                src,
                dst,
                clear,
            } => {
                self.path(edges);
                self.cert(src);
                self.cert(dst);
                clear.iter().flatten().for_each(|c| self.cert(c));
            }
        }
    }

    fn items(&mut self, items: &[Item], basis: bool) {
        for it in items {
            if basis {
                self.add(&it.id);
            }
            self.cert(&it.p);
        }
    }

    /// A path's first object, then each edge and the object it enters.
    fn path(&mut self, edges: &[String]) {
        for (k, id) in edges.iter().enumerate() {
            // The kernel accepted the path: every edge exists and has ends.
            let Some((a, b)) = self.snap.lookup(id).and_then(|e| self.snap.objects[e].ends) else {
                continue;
            };
            if k == 0 {
                let first = self.snap.objects[a].id.clone();
                self.add(&first);
            }
            self.add(id);
            let next = self.snap.objects[b].id.clone();
            self.add(&next);
        }
    }
}
