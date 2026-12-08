//! Who asserted a record, through which account, from which document, and
//! where records disagree (ADR-123 D7).
//!
//! A record may name:
//! - `asserted_by` (or `asserted_by_ref`): the person or system whose
//!   statement it is, a map object. For a record read out of a document it
//!   is the document's author, not whoever fetched it. A document's own
//!   author field is often empty or wrong, so `"unknown"` is allowed. The
//!   snapshot then leaves the attribute out, which the kernel reads as
//!   unknown: two such records never count as two asserters, and neither
//!   ever weighs more than `stated` (`crate::basis`);
//! - `collector_account` (or `collector_account_ref`): the technical
//!   account the read ran under, a map object;
//! - `document`: the file, in the capture, the record was read out of. It
//!   is checked like the record's own file, and its hash is recorded.
//!
//! A capture may give `asserted_by` and `collector_account` for all its
//! records. Each must name exactly one map entity, or the record is
//! unresolved. Trust in an asserter is the catalogue's, written over these
//! attributes. Independence is counted with `at-least`'s distinct key: two
//! records by one asserter are one source, as are two through one account,
//! and a requirement may ask for both counts.
//!
//! **Contradictions.** The log lists every asset and claim whose records
//! disagree (one value said to hold and not to hold, or two values said to
//! hold), with each record's method, asserter, verification and date: a
//! stated record against a measured one is the case a review most needs.
//! Dates are shown, never used to dismiss one side: a value that changed
//! between two readings is listed too. So is a claim that may rightly hold
//! two values (a machine on two networks), unless the claim registry
//! declares it `"values": "many"` (the VLANs a trunk allows): then only one
//! value said both to hold and not to hold is listed. That is declared per
//! claim, so an access port's single VLAN, a claim of its own, still lists
//! two. Every record stays evidence either way: the list is for review, and
//! decides nothing.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;

use crate::assemble::{resolve_one, MapIndex};

/// What `asserted_by` says when the author cannot be known.
pub const UNKNOWN: &str = "unknown";

/// One record in a disagreement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Said {
    pub id: String,
    pub holds: bool,
    pub value: Option<String>,
    pub method: Option<String>,
    pub asserted_by: Option<String>,
    pub verified: bool,
    pub collected_at: i64,
}

/// An asset and claim whose records disagree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Contradiction {
    pub asset: String,
    pub claim: String,
    /// Every record of the pair, oldest first.
    pub records: Vec<Said>,
}

/// Every asset and claim among `evidence` whose records disagree. A claim
/// in `many` may hold several values at once.
pub(crate) fn contradictions(evidence: &[Json], many: &BTreeSet<&str>) -> Vec<Contradiction> {
    let mut by_pair: BTreeMap<(String, String), Vec<Said>> = BTreeMap::new();
    for e in evidence {
        let a = &e["attrs"];
        let s = |k: &str| a[k].as_str().map(str::to_string);
        // A missing asserter is an unknown one; null is none named.
        let asserted_by = match a.get("asserted_by") {
            None => Some(UNKNOWN.to_string()),
            Some(v) => v.as_str().map(str::to_string),
        };
        let said = Said {
            id: s_of(e, "id"),
            holds: a["holds"].as_bool().unwrap_or(false),
            value: s("value"),
            method: s("method"),
            asserted_by,
            verified: a["verified"].as_bool() == Some(true),
            collected_at: a["collected_at"].as_i64().unwrap_or_default(),
        };
        let key = (s_of(e, "to"), s("claim").unwrap_or_default());
        by_pair.entry(key).or_default().push(said);
    }
    by_pair
        .into_iter()
        .filter(|((_, claim), rs)| disagree(rs, many.contains(claim.as_str())))
        .map(|((asset, claim), mut records)| {
            records.sort_by(|x, y| (x.collected_at, &x.id).cmp(&(y.collected_at, &y.id)));
            Contradiction {
                asset,
                claim,
                records,
            }
        })
        .collect()
}

/// Whether records of one asset and claim disagree: one value said to
/// hold and not to hold, or, unless the claim has `many` values, two values
/// said to hold. "Is 8.0" and "is not 7.0" agree, as do "is not 10" and
/// "is not 20".
fn disagree(rs: &[Said], many: bool) -> bool {
    let holding: BTreeSet<&Option<String>> =
        rs.iter().filter(|r| r.holds).map(|r| &r.value).collect();
    (!many && holding.len() > 1) || rs.iter().any(|r| !r.holds && holding.contains(&r.value))
}

fn s_of(e: &Json, k: &str) -> String {
    e[k].as_str().unwrap_or_default().to_string()
}

/// A lookup's result: the value, or what was looked up and how many map
/// entities it matched.
pub(crate) type Resolved<T> = Result<T, (String, usize)>;

/// A record's provenance, resolved.
pub(crate) struct Provenance {
    pub asserted_by: Option<String>,
    pub account: Option<String>,
    /// Why its document does not verify, if it names one that does not.
    pub doc_why: Option<String>,
    pub doc_sha: Option<String>,
}

/// A party a record names (`direct` or `by_ref`), or its capture's
/// `default`: a map entity, or for `asserted_by` [`UNKNOWN`]. `None`
/// when none is named.
pub(crate) fn party(
    map: &MapIndex,
    direct: &Option<String>,
    by_ref: &Option<BTreeMap<String, String>>,
    default: &Option<String>,
    what: &str,
) -> Result<Resolved<Option<String>>, String> {
    let direct = if direct.is_none() && by_ref.is_none() {
        default
    } else {
        direct
    };
    if direct.is_none() && by_ref.is_none() {
        return Ok(Ok(None));
    }
    if direct.as_deref() == Some(UNKNOWN) && by_ref.is_none() {
        if what != "asserted_by" {
            return Err(format!("its {what} cannot be {UNKNOWN:?}"));
        }
        // A map object of that name would make the word mean two things.
        if map.entity(UNKNOWN).is_ok() {
            return Err(format!("the map has an object named {UNKNOWN:?}"));
        }
        return Ok(Ok(Some(UNKNOWN.to_string())));
    }
    Ok(resolve_one(map, direct, by_ref, what)?.map(Some))
}
