//! Closure claims for assembled evidence (ADR-123 D7).
//!
//! "No record shows X" is a fail only if someone looked for X: a complete
//! log of captures that never listed backup jobs says nothing about backup
//! jobs. So an evidence kind is closed only where a capture declares that
//! it enumerated: `complete_for: [{"claim": C, "over": K}]` says the
//! collector read claim C for every object of map kind K at its source, not
//! only the ones it reported. An object of K with no record of C is then a
//! reading, not a gap.
//!
//! The kernel closes a whole kind, so evidence is one kind per asset kind
//! and claim (`evidence-vm/version`): closing version must not close backup
//! records too. A pair (K, C) is closed, as of the end of the newest
//! declaring capture's reading (its `collected_at`, or its last record of
//! the pair if later), only when all of these hold:
//! - every newest declaring capture is **clean**: its `manifest.json`
//!   verifies, no file in its folder is outside every manifest, every one
//!   of its records became verified evidence, and its own `unresolved` list
//!   is empty;
//! - no record of the pair from another capture was collected after that
//!   time (a later record **voids** the closure: what the complete reading
//!   saw is no longer the latest word);
//! - no capture holds a part that could not be read (a capture refused
//!   whole, a record refused or unresolved, ids it could not parse, a
//!   refused declaration) unless every such part is dated no later than
//!   that time: what could not be read may be a later record of the pair;
//! - nothing in the store may be a capture that could not be read as one (a
//!   `manifest.json` that is not a regular file, a link to a folder);
//! - that time is not after the snapshot's instant, nor older than the
//!   claim's `max_age` when the registry gives one (an absence ages like a
//!   reading; the catalogue's `max_closure_age` still bounds every closure).
//!
//! A closed pair's basis is an `assembly-check` object recording when, how
//! many map objects were in scope and how many had a verified record, the
//! captures relied on with their `manifest.json` hashes, and the map's hash.
//! A declared pair that is not closed is logged with its reason, and stays
//! open: a missing record is then unknown, never a fail.
//!
//! This module decides nothing else and does no I/O.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{json, Value as Json};

use crate::assemble::EVIDENCE_KIND_PREFIX;

/// The kind of a closure's basis object.
pub const CHECK_KIND: &str = "assembly-check";

/// The attributes of [`CHECK_KIND`], and their types.
pub(crate) const CHECK_ATTRS: [(&str, &str); 7] = [
    ("at", "int"),
    ("asset_kind", "sym"),
    ("claim", "sym"),
    ("captures", "sym"),
    ("in_scope", "int"),
    ("with_record", "int"),
    ("map_sha256", "sym"),
];

/// The evidence kind of an asset kind and a claim.
pub fn evidence_kind(asset_kind: &str, claim: &str) -> String {
    format!("{EVIDENCE_KIND_PREFIX}{asset_kind}/{claim}")
}

/// One asset kind and one claim.
pub(crate) type Pair = (String, String);

/// What one capture offers towards closing.
pub(crate) struct CaptureFacts {
    pub label: String,
    /// Its own `collected_at`; every capture that declares completeness has one.
    pub at: Option<i64>,
    pub complete_for: BTreeSet<Pair>,
    /// Why it cannot support a closure, if it cannot.
    pub unclean: Option<String>,
    pub manifest_sha256: String,
    pub trouble: Trouble,
}

/// How late the parts of a capture that could not be read may be dated.
/// Such a part may be a record of any pair, so it voids every closure it
/// could postdate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// Every part was read.
    #[default]
    None,
    /// The latest such part is dated this.
    Until(i64),
    /// Some such part has no date that can be read.
    Unknown,
}

impl Trouble {
    /// Add a part that could not be read, dated `at` if its date is known.
    pub fn add(&mut self, at: Option<i64>) {
        *self = match (*self, at) {
            (Trouble::Unknown, _) | (_, None) => Trouble::Unknown,
            (Trouble::None, Some(t)) => Trouble::Until(t),
            (Trouble::Until(u), Some(t)) => Trouble::Until(u.max(t)),
        };
    }

    /// Whether it may be later than `t`.
    fn after(self, t: i64) -> bool {
        match self {
            Trouble::None => false,
            Trouble::Until(u) => u > t,
            Trouble::Unknown => true,
        }
    }
}

/// One evidence record, as closing needs it.
pub(crate) struct Reading {
    pub pair: Pair,
    pub asset: String,
    pub at: i64,
    pub capture: String,
    pub verified: bool,
}

/// A pair closed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Closed {
    pub kind: String,
    pub as_of: i64,
    pub captures: Vec<String>,
    pub in_scope: usize,
    pub with_record: usize,
}

/// A declared pair left open, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotClosed {
    pub kind: String,
    pub reason: String,
}

/// What closing adds to the snapshot and the log.
#[derive(Default)]
pub(crate) struct Closures {
    /// Closure claims for the snapshot's `closed`.
    pub claims: Vec<Json>,
    /// Their basis objects.
    pub checks: Vec<Json>,
    /// Every declared pair, closed or not: its kind is declared even with no
    /// record, so a closed empty kind makes "has a record" fail.
    pub declared: BTreeSet<Pair>,
    pub closed: Vec<Closed>,
    pub not_closed: Vec<NotClosed>,
}

/// The inputs closing reads besides the captures.
pub(crate) struct Scope<'a> {
    pub instant: i64,
    pub map_sha256: &'a str,
    /// How many map objects each asset kind has.
    pub in_scope: &'a BTreeMap<String, usize>,
    /// Each claim's `max_age`, where the registry gives one.
    pub max_age: &'a BTreeMap<String, i64>,
    /// How many things in the store may be a capture but could not be read.
    pub unread: usize,
    /// How many hidden folders hold a capture not yet published.
    pub unpublished: usize,
}

pub(crate) fn closures(scope: &Scope, captures: &[CaptureFacts], readings: &[Reading]) -> Closures {
    let mut out = Closures::default();
    let pairs: BTreeSet<&Pair> = captures.iter().flat_map(|c| &c.complete_for).collect();
    for pair in pairs {
        out.declared.insert(pair.clone());
        let kind = evidence_kind(&pair.0, &pair.1);
        match close(scope, pair, captures, readings) {
            Ok((claim, check, closed)) => {
                out.claims.push(claim);
                out.checks.push(check);
                out.closed.push(closed);
            }
            Err(reason) => out.not_closed.push(NotClosed { kind, reason }),
        }
    }
    out
}

/// One pair's closure claim, its basis object and its log entry, or why not.
fn close(
    scope: &Scope,
    pair: &Pair,
    captures: &[CaptureFacts],
    readings: &[Reading],
) -> Result<(Json, Json, Closed), String> {
    let declaring: Vec<&CaptureFacts> = captures
        .iter()
        .filter(|c| c.complete_for.contains(pair))
        .collect();
    let started = declaring
        .iter()
        .filter_map(|c| c.at)
        .max()
        .ok_or("no capture declaring it states its collected_at")?;
    let newest: Vec<&CaptureFacts> = declaring
        .into_iter()
        .filter(|c| c.at == Some(started))
        .collect();
    let of_pair = || readings.iter().filter(|r| &r.pair == pair);
    let own = |r: &&Reading| newest.iter().any(|c| c.label == r.capture);
    // A read takes time: the complete reading ends with its own last record.
    let as_of = of_pair()
        .filter(own)
        .map(|r| r.at)
        .chain([started])
        .max()
        .unwrap_or(started);
    if let Some((c, why)) = newest
        .iter()
        .find_map(|c| c.unclean.as_ref().map(|w| (c, w)))
    {
        return Err(format!(
            "the newest capture complete for it, {}, is not clean: {why}",
            c.label
        ));
    }
    // The complete reading's own records are no later than `as_of`, so a
    // later record is always another capture's.
    if let Some(r) = of_pair().filter(|r| r.at > as_of).max_by_key(|r| r.at) {
        return Err(format!(
            "voided by a newer record in capture {}, collected after the complete reading of {}",
            r.capture, newest[0].label
        ));
    }
    if scope.unread > 0 {
        return Err(format!(
            "voided: {} thing(s) in the store may be a capture but could not be read as one",
            scope.unread
        ));
    }
    if scope.unpublished > 0 {
        return Err(format!(
            "voided: {} hidden folder(s) in the store hold a capture not yet published",
            scope.unpublished
        ));
    }
    if let Some(c) = captures.iter().find(|c| c.trouble.after(as_of)) {
        return Err(format!(
            "voided by capture {}: a part of it that could not be read may be later than the complete reading of {}",
            c.label, newest[0].label
        ));
    }
    if as_of > scope.instant {
        return Err("its complete reading is dated after the snapshot's instant".to_string());
    }
    if let Some(max) = scope.max_age.get(&pair.1) {
        let age = scope.instant - as_of;
        if age > *max {
            return Err(format!(
                "its complete reading is {age} s old, older than the claim's max_age of {max} s"
            ));
        }
    }
    Ok(closed_at(scope, pair, &newest, readings, as_of))
}

/// A closed pair's claim, basis object and log entry, as of `as_of`, on the
/// newest complete readings.
fn closed_at(
    scope: &Scope,
    pair: &Pair,
    newest: &[&CaptureFacts],
    readings: &[Reading],
    as_of: i64,
) -> (Json, Json, Closed) {
    let in_scope = scope.in_scope.get(&pair.0).copied().unwrap_or(0);
    let with_record = readings
        .iter()
        .filter(|r| &r.pair == pair)
        .filter(|r| r.verified)
        .map(|r| r.asset.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    let labels: Vec<String> = newest.iter().map(|c| c.label.clone()).collect();
    let relied: Vec<String> = newest
        .iter()
        .map(|c| format!("{}@{}", c.label, c.manifest_sha256))
        .collect();
    let id = format!("{CHECK_KIND}:{}/{}", pair.0, pair.1);
    let kind = evidence_kind(&pair.0, &pair.1);
    let check = json!({"id": id, "kind": CHECK_KIND, "attrs": {
        "at": as_of, "asset_kind": pair.0, "claim": pair.1, "captures": relied.join(" "),
        "in_scope": in_scope, "with_record": with_record, "map_sha256": scope.map_sha256,
    }});
    let claim = json!({"kind": kind, "basis": [id], "as_of": as_of});
    let closed = Closed {
        kind,
        as_of,
        captures: labels,
        in_scope,
        with_record,
    };
    (claim, check, closed)
}
