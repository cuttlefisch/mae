//! `floor_model/1`'s rack elevation fields (ADR-121 Amendment 2, E6): a
//! node's `position` in the rack it rests on, the rack's `elevation`, and
//! the `position_conflicts` and `position_errors` between them. All are
//! absent when there is nothing to say, so a model without racks is
//! unchanged.
//!
//! - **Declared, never inferred (D16).** A kind marked `:ELEVATION: <KEY>`
//!   lays its contents out by U. `<KEY>` is the drawer property its contents
//!   state their position in. Its height is its own `:ELEVATION_HEIGHT:`
//!   property, else the type's `:ELEVATION_UNITS:` default. A kind without
//!   `:ELEVATION:` keeps the grid.
//! - **position**: read only for a node whose ONE anchor is a node of an
//!   elevation kind. It is U spans (`U16-15`, `U28, 25, 22, 14`), `shelf`,
//!   `shelf` on one span (`shelf U17-15`), or `free-standing`. No position
//!   is normal: the item is unstated, never an error.
//! - **position_conflicts**: two or more claimants of one U in one rack,
//!   whatever floor each is on. A claimant is an item on Us, or a shelf: every
//!   item stating the same shelf span is that one shelf, so they share it.
//!   One entry per maximal run of Us with the same claimants, naming every
//!   item involved. Every item keeps its stated position and none is picked:
//!   the view draws none of them at a U (D10).
//! - **position_errors**: a position or height that cannot be read, a U
//!   outside the rack, an item repeating a U, or a position stated with no
//!   elevation to be in. The item is drawn as unstated, and the error names
//!   it.
//!
//! Everything is computed over the model's own nodes, so nothing the reader
//! cannot see is named.

use std::collections::{BTreeMap, BTreeSet};

use mae_kbtypes::Kind;
use serde::Serialize;

use super::{kind_of, FloorModel, KbNodes};
use crate::Node;

/// The tallest rack the model draws. Every standard height (up to 58U)
/// fits, with margin; anything taller is a typo, and would stretch the slab
/// without bound.
pub const MAX_UNITS: u32 = 100;

/// Where an item sits in its rack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "mount", rename_all = "kebab-case")]
pub enum Position {
    /// On Us: `[low, high]` spans, sorted, never overlapping.
    U { u: Vec<[u32; 2]> },
    /// On a shelf: on no U (`u` empty), or on the shelf occupying one span.
    Shelf {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        u: Vec<[u32; 2]>,
    },
    /// Beside or under the rack, on no U.
    FreeStanding,
}

/// A rack's height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Elevation {
    pub units: u32,
}

/// A run of Us two or more items claim.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PositionConflict {
    #[serde(rename = "in")]
    pub rack: String,
    pub u: [u32; 2],
    pub claims: Vec<String>,
}

/// Why a position or a height is not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PositionErrorReason {
    /// Not U spans, `shelf` or `free-standing`.
    Unreadable,
    /// A U below 1 or above the rack's height.
    OutOfRange,
    /// One item names a U twice.
    RepeatsU,
    /// A position on an item not resting on exactly one elevation.
    NotInElevation,
    /// A rack whose height is unreadable, or out of 1..=MAX_UNITS.
    UnreadableHeight,
    /// A rack with no height and no declared default.
    NoHeight,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PositionError {
    pub node: String,
    pub reason: PositionErrorReason,
}

/// Parse a written position. The grammar, case- and space-insensitive:
/// `free-standing` | `shelf` [ITEM] | ITEM (`,` ITEM)*, where ITEM is `[U]N`
/// or `[U]N-[U]M` (a hyphen or an en dash, either order). A shelf takes one
/// span at most. Spans come back sorted. `0` is out of range; anything else
/// unreadable is `Unreadable`.
pub fn parse_position(text: &str) -> Result<Position, PositionErrorReason> {
    let t = text.trim().to_lowercase();
    if t == "free-standing" {
        return Ok(Position::FreeStanding);
    }
    if let Some(rest) = t.strip_prefix("shelf") {
        if rest.is_empty() {
            return Ok(Position::Shelf { u: Vec::new() });
        }
        if !rest.starts_with(char::is_whitespace) {
            return Err(PositionErrorReason::Unreadable);
        }
        let u = spans(rest)?;
        if u.len() != 1 {
            return Err(PositionErrorReason::Unreadable);
        }
        return Ok(Position::Shelf { u });
    }
    Ok(Position::U { u: spans(&t)? })
}

/// One or more ITEMs, comma-separated: sorted, disjoint spans.
fn spans(t: &str) -> Result<Vec<[u32; 2]>, PositionErrorReason> {
    let mut spans = Vec::new();
    for item in t.split(',') {
        let parts: Vec<&str> = item.split(['-', '\u{2013}']).collect();
        let us = parts
            .iter()
            .map(|p| unit(p))
            .collect::<Result<Vec<u32>, _>>()?;
        let [a, b] = match us[..] {
            [a] => [a, a],
            [a, b] => [a, b],
            _ => return Err(PositionErrorReason::Unreadable),
        };
        if a == 0 || b == 0 {
            return Err(PositionErrorReason::OutOfRange);
        }
        spans.push([a.min(b), a.max(b)]);
    }
    spans.sort();
    if spans.windows(2).any(|w| w[1][0] <= w[0][1]) {
        return Err(PositionErrorReason::RepeatsU);
    }
    Ok(spans)
}

/// One U number: an optional `U`, then one to three digits.
fn unit(p: &str) -> Result<u32, PositionErrorReason> {
    let p = p.trim();
    let p = p.strip_prefix('u').unwrap_or(p).trim();
    if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PositionErrorReason::Unreadable);
    }
    p.parse().map_err(|_| PositionErrorReason::Unreadable)
}

/// Parse a written height: an integer in 1..=MAX_UNITS.
pub fn parse_units(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.is_empty() || t.len() > 3 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().filter(|u| (1..=MAX_UNITS).contains(u))
}

/// What an elevation kind declares.
struct Decl<'a> {
    position_key: &'a str,
    height_key: Option<&'a str>,
}

fn decl(kind: &Kind) -> Option<Decl<'_>> {
    let key = kind.decl.get("ELEVATION")?.value.trim();
    (!key.is_empty()).then(|| Decl {
        position_key: key,
        height_key: kind
            .decl
            .get("ELEVATION_HEIGHT")
            .map(|p| p.value.trim())
            .filter(|k| !k.is_empty()),
    })
}

fn property<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    node.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// Each elevation node's height and the key its contents state their position
/// in, and every position key declared; a height not read is an error.
fn heights<'a>(
    map: &'a KbNodes<'_>,
    by_id: &BTreeMap<&'a str, &'a Node>,
    errors: &mut BTreeSet<PositionError>,
) -> (BTreeMap<&'a str, (u32, &'a str)>, BTreeSet<&'a str>) {
    let default = super::prop(map.ty, "ELEVATION_UNITS");
    let mut racks = BTreeMap::new();
    let mut position_keys = BTreeSet::new();
    for (id, node) in by_id {
        let Some(d) = kind_of(map.ty, node).and_then(decl) else {
            continue;
        };
        position_keys.insert(d.position_key);
        let own = d.height_key.and_then(|k| property(node, k));
        let units = match (own, default) {
            (Some(v), _) | (None, Some(v)) => {
                parse_units(v).ok_or(PositionErrorReason::UnreadableHeight)
            }
            (None, None) => Err(PositionErrorReason::NoHeight),
        };
        match units {
            Ok(units) => {
                racks.insert(*id, (units, d.position_key));
            }
            Err(reason) => {
                errors.insert(PositionError {
                    node: id.to_string(),
                    reason,
                });
            }
        }
    }
    (racks, position_keys)
}

/// Derive the elevation fields into `model`, once its `anchors` and `nodes`
/// are set. `floor_of` names the model's nodes.
pub(super) fn derive(
    map: &KbNodes<'_>,
    floor_of: &BTreeMap<String, String>,
    model: &mut FloorModel,
) {
    let by_id: BTreeMap<&str, &Node> = map
        .nodes
        .iter()
        .filter(|n| floor_of.contains_key(&n.id))
        .map(|n| (n.id.as_str(), n))
        .collect();
    let mut errors = BTreeSet::new();
    let (racks, position_keys) = heights(map, &by_id, &mut errors);
    let mut elevations = BTreeMap::new();
    for (id, (units, _)) in &racks {
        elevations.insert(id.to_string(), Elevation { units: *units });
    }
    // Each item's position, and the Us each claimant takes per rack.
    let mut positions = BTreeMap::new();
    let mut claims = Claims::default();
    for (id, node) in &by_id {
        let anchors = model.anchors.get(*id).map(Vec::as_slice).unwrap_or(&[]);
        let rack = match anchors {
            [one] => racks.get_key_value(one.as_str()),
            _ => None,
        };
        let Some((rack, (units, key))) = rack else {
            if position_keys.iter().any(|k| property(node, k).is_some()) {
                errors.insert(PositionError {
                    node: id.to_string(),
                    reason: PositionErrorReason::NotInElevation,
                });
            }
            continue;
        };
        let Some(text) = property(node, key) else {
            continue;
        };
        let pos = match parse_position(text) {
            Ok(Position::U { u } | Position::Shelf { u }) if u.iter().any(|s| s[1] > *units) => {
                Err(PositionErrorReason::OutOfRange)
            }
            other => other,
        };
        match pos {
            Ok(pos) => {
                claims.add(rack, id, &pos);
                positions.insert(id.to_string(), pos);
            }
            Err(reason) => {
                errors.insert(PositionError {
                    node: id.to_string(),
                    reason,
                });
            }
        }
    }
    model.position_conflicts = conflicts(&claims.per_rack, &claims.shelves);
    model.position_errors = errors.into_iter().collect();
    for n in &mut model.nodes {
        n.position = positions.remove(&n.id);
        n.elevation = elevations.remove(&n.id);
    }
}

/// What takes a U: one item, or one shelf (every item stating its span).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Claimant<'a> {
    Item(&'a str),
    Shelf([u32; 2]),
}

type Shelves<'a> = BTreeMap<(&'a str, [u32; 2]), BTreeSet<&'a str>>;

/// The Us each claimant takes, per rack, and who stands on each shelf.
#[derive(Default)]
struct Claims<'a> {
    per_rack: BTreeMap<&'a str, BTreeMap<u32, BTreeSet<Claimant<'a>>>>,
    shelves: Shelves<'a>,
}

impl<'a> Claims<'a> {
    fn add(&mut self, rack: &'a str, id: &'a str, pos: &Position) {
        let (who, u) = match pos {
            Position::U { u } => (Claimant::Item(id), u.as_slice()),
            Position::Shelf { u } if !u.is_empty() => {
                self.shelves.entry((rack, u[0])).or_default().insert(id);
                (Claimant::Shelf(u[0]), u.as_slice())
            }
            _ => return,
        };
        let rack_claims = self.per_rack.entry(rack).or_default();
        for s in u {
            for n in s[0]..=s[1] {
                rack_claims.entry(n).or_default().insert(who);
            }
        }
    }
}

/// Maximal runs of consecutive Us with one set of two or more claimants,
/// each naming every item those claimants stand for.
fn conflicts(
    claims: &BTreeMap<&str, BTreeMap<u32, BTreeSet<Claimant<'_>>>>,
    shelves: &Shelves<'_>,
) -> Vec<PositionConflict> {
    let mut out = Vec::new();
    for (rack, us) in claims {
        let mut run: Option<PositionConflict> = None;
        for (u, who) in us.iter().filter(|(_, w)| w.len() > 1) {
            let who: BTreeSet<&str> = who
                .iter()
                .flat_map(|c| match c {
                    Claimant::Item(id) => vec![*id],
                    Claimant::Shelf(s) => shelves[&(*rack, *s)].iter().copied().collect(),
                })
                .collect();
            let who: Vec<String> = who.iter().map(|s| s.to_string()).collect();
            match &mut run {
                Some(r) if r.u[1] + 1 == *u && r.claims == who => r.u[1] = *u,
                _ => {
                    out.extend(run.take());
                    run = Some(PositionConflict {
                        rack: rack.to_string(),
                        u: [*u, *u],
                        claims: who,
                    });
                }
            }
        }
        out.extend(run);
    }
    out.sort();
    out
}

#[cfg(test)]
#[path = "floor_elevation_tests.rs"]
mod tests;
