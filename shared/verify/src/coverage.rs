//! What a catalogue covers, and whether the records it names exist
//! (ADR-123 D7).
//!
//! A verdict says whether a requirement holds; coverage says how much of a
//! catalogue the verdicts can speak for. A requirement is:
//! - **checked** when it has a formula (or is an "any of" group), so the
//!   kernel decides it;
//! - **evidence only** when it has no formula but lists the records that
//!   show it is done (`evidence`, below): a person reads them;
//! - **uncovered** when it has neither.
//!
//! A requirement's `evidence` lists what a procedure must leave behind:
//!
//! ```json
//! {"procedure": "proc.backup-restore", "step": "restore test",
//!  "kind": "evidence-vm/restored", "where": {"method": "observed"},
//!  "max_age": 15724800}
//! ```
//!
//! `procedure` and `step` are labels; the procedure, when named, must be a
//! map object. `kind` is the record kind (or a kind family,
//! `crate::family`), and `where` keeps only records whose attributes are
//! those symbols. An entry with no `kind` is a step that names no record
//! yet, and is reported as a gap.
//!
//! Against a snapshot, a record **counts** when it is verified (if its kind
//! models `verified`) and dated no later than the instant by its
//! `dated_by` attribute (default `collected_at`). Each entry is then
//! `present`, `stale` (its newest counting record is older than `max_age`),
//! `unusable` (records exist, none counts), `missing` (no record),
//! `undated` (`max_age` is set but the kind has no such integer attribute)
//! or `unknown-kind` (the snapshot declares no such kind). Coverage decides
//! no requirement: a present record may still fail a formula, and a
//! missing one is not a fail of anything but the procedure that should
//! have left it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{Cell, Snapshot, Ty, Val};
use crate::report::{check_catalogue, Catalogue, Requirement};

/// The format tag of a coverage report.
pub const COVERAGE_FORMAT: &str = "maeverify-coverage/1";

/// One record a requirement's procedure must leave behind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceNeed {
    /// The procedure whose run leaves it: a map object id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedure: Option<String>,
    /// The step of that procedure, as people name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// The kind of the record, or a kind family. Absent: no record yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Only records whose attributes are these symbols.
    #[serde(default, rename = "where", skip_serializing_if = "BTreeMap::is_empty")]
    pub where_: BTreeMap<String, String>,
    /// How old the newest counting record may be, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<i64>,
    /// The integer attribute that dates a record; `collected_at` if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dated_by: Option<String>,
}

/// Where a requirement stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    Checked,
    EvidenceOnly,
    Uncovered,
}

/// What a snapshot holds for one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// The entry names no record kind.
    NoKind,
    UnknownKind,
    Undated,
    Missing,
    /// Records exist and none counts: unverified, dated after the instant,
    /// or undated where an age is asked for.
    Unusable,
    Stale,
    Present,
}

/// One entry, and what the snapshot holds for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedRow {
    pub need: EvidenceNeed,
    /// Absent without a snapshot, except `no-kind`, known from the
    /// catalogue alone.
    pub status: Option<Status>,
    /// The kinds read: the family's members, or the kind.
    pub kinds: Vec<String>,
    /// Records of those kinds that pass `where`.
    pub records: usize,
    /// Of those, the ones that count.
    pub counting: usize,
    /// Records dated after the instant, which count for nothing.
    pub future: usize,
    /// The instant minus the newest counting record's date.
    pub newest_age: Option<i64>,
    /// Whether the named procedure is a map object; absent without a
    /// snapshot or a procedure.
    pub procedure_in_map: Option<bool>,
}

/// One requirement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementRow {
    pub id: String,
    pub standing: Standing,
    pub evidence: Vec<NeedRow>,
}

/// Counts over the requirements that apply.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub requirements: usize,
    pub checked: usize,
    pub evidence_only: usize,
    pub uncovered: usize,
    /// Entries by status; empty without a snapshot except `no-kind`.
    pub entries: BTreeMap<String, usize>,
}

/// A coverage report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub format: String,
    /// The level reported; absent, every requirement.
    pub level: Option<String>,
    /// The snapshot's instant, when one was given.
    pub instant: Option<i64>,
    pub summary: Summary,
    pub requirements: Vec<RequirementRow>,
}

impl Coverage {
    /// Whether anything is short: an uncovered requirement, or an entry
    /// that is not `present` (or, without a snapshot, names no kind).
    pub fn has_gaps(&self) -> bool {
        self.summary.uncovered > 0
            || self
                .requirements
                .iter()
                .flat_map(|r| &r.evidence)
                .any(|n| n.status.is_some_and(|s| s != Status::Present))
    }

    /// One line for a person: never "compliant".
    pub fn headline(&self) -> String {
        let s = &self.summary;
        format!(
            "{} of {} applicable requirements machine-checked; {} more have evidence listed; {} have neither",
            s.checked, s.requirements, s.evidence_only, s.uncovered
        )
    }
}

/// The coverage of `cat` at `level` (every requirement if `None`), and,
/// with a snapshot, what it holds for each entry.
pub fn coverage(
    cat: &Catalogue,
    level: Option<&str>,
    snap: Option<&Snapshot>,
) -> Result<Coverage, String> {
    check_catalogue(cat)?;
    let rank = |l: &str| cat.levels.iter().position(|x| x == l);
    let top = match level {
        Some(l) => Some(rank(l).ok_or(format!("the level {l:?} is not declared"))?),
        None => None,
    };
    let mut out = Coverage {
        format: COVERAGE_FORMAT.to_string(),
        level: level.map(str::to_string),
        instant: snap.map(|s| s.instant),
        summary: Summary::default(),
        requirements: Vec::new(),
    };
    for r in &cat.requirements {
        let applies = match (top, &r.level) {
            (Some(t), Some(l)) => rank(l).is_some_and(|i| i <= t),
            _ => true,
        };
        if !applies {
            continue;
        }
        let row = requirement(r, snap)?;
        let s = &mut out.summary;
        s.requirements += 1;
        match row.standing {
            Standing::Checked => s.checked += 1,
            Standing::EvidenceOnly => s.evidence_only += 1,
            Standing::Uncovered => s.uncovered += 1,
        }
        for n in &row.evidence {
            if let Some(st) = n.status {
                *s.entries.entry(status_name(st)).or_default() += 1;
            }
        }
        out.requirements.push(row);
    }
    Ok(out)
}

fn status_name(s: Status) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn requirement(r: &Requirement, snap: Option<&Snapshot>) -> Result<RequirementRow, String> {
    let standing = if r.formula.is_some() || !r.any_of.is_empty() {
        Standing::Checked
    } else if r.evidence.is_empty() {
        Standing::Uncovered
    } else {
        Standing::EvidenceOnly
    };
    let evidence = r
        .evidence
        .iter()
        .map(|n| need(n, snap).map_err(|e| format!("{:?}: {e}", r.id)))
        .collect::<Result<_, _>>()?;
    Ok(RequirementRow {
        id: r.id.clone(),
        standing,
        evidence,
    })
}

fn need(n: &EvidenceNeed, snap: Option<&Snapshot>) -> Result<NeedRow, String> {
    if n.max_age.is_some_and(|a| a <= 0) {
        return Err("an evidence entry's max_age must be positive".to_string());
    }
    if n.kind.as_deref() == Some("") {
        return Err("an evidence entry's kind is empty".to_string());
    }
    let mut row = NeedRow {
        need: n.clone(),
        status: None,
        kinds: Vec::new(),
        records: 0,
        counting: 0,
        future: 0,
        newest_age: None,
        procedure_in_map: None,
    };
    let Some(kind) = &n.kind else {
        row.status = Some(Status::NoKind);
        return Ok(row);
    };
    let Some(snap) = snap else {
        return Ok(row);
    };
    row.procedure_in_map = n.procedure.as_ref().map(|p| snap.lookup(p).is_some());
    row.kinds = if kind.contains(crate::family::FAMILY) {
        crate::family::members(kind, &snap.kinds)
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if snap.kinds.contains_key(kind) {
        vec![kind.clone()]
    } else {
        Vec::new()
    };
    row.status = Some(read(n, snap, &mut row));
    Ok(row)
}

/// Count the records of `row.kinds` and say what they amount to.
fn read(n: &EvidenceNeed, snap: &Snapshot, row: &mut NeedRow) -> Status {
    if row.kinds.is_empty() {
        return Status::UnknownKind;
    }
    let dated_by = n.dated_by.as_deref().unwrap_or("collected_at");
    let dated = |k: &str| snap.kinds[k].attrs.get(dated_by) == Some(&Ty::Int);
    if n.max_age.is_some() && !row.kinds.iter().all(|k| dated(k)) {
        return Status::Undated;
    }
    let mut newest: Option<i64> = None;
    for k in &row.kinds {
        let models_verified = snap.kinds[k].attrs.get("verified") == Some(&Ty::Bool);
        for &i in snap.of_kind(k) {
            let o = &snap.objects[i];
            let matches = n
                .where_
                .iter()
                .all(|(a, v)| o.cell(a) == Cell::Known(Val::Sym(v.clone())));
            if !matches {
                continue;
            }
            row.records += 1;
            if models_verified && o.cell("verified") != Cell::Known(Val::Bool(true)) {
                continue;
            }
            match o.cell(dated_by) {
                Cell::Known(Val::Int(t)) if t > snap.instant => row.future += 1,
                Cell::Known(Val::Int(t)) => {
                    row.counting += 1;
                    newest = newest.max(Some(t));
                }
                // Undated: it counts only where no age is asked for.
                _ if n.max_age.is_none() => row.counting += 1,
                _ => {}
            }
        }
    }
    row.newest_age = newest.map(|t| snap.instant - t);
    match (row.records, row.counting, n.max_age, row.newest_age) {
        (0, ..) => Status::Missing,
        (_, 0, ..) => Status::Unusable,
        (_, _, Some(max), Some(age)) if age > max => Status::Stale,
        _ => Status::Present,
    }
}
