//! `floor_model/1`'s port fields (ADR-121 Amendment 1, E1–E3): `ports`,
//! `port_links` and `port_conflicts`, from the record table each model node's
//! kind marks `:PORTS: <table>`, read once by [`crate::types::record_table`].
//! All three are absent when empty, so a model without ports is unchanged.
//!
//! - **ports**: every row with a `port`, in table order. `peer` and every
//!   column the kind's schema types `ref(…)` are given as node ids; any other
//!   column is text. An empty cell is unspecified and left out.
//! - **Ids**: only model nodes are named, as `links` names them (a link
//!   qualified to another KB, or to a node outside the model, is not drawn);
//!   one that resolves `unresolvable` sets `some_hidden` (D10) and is never
//!   listed. A peer that is not a model node is therefore no peer here, for
//!   the link, the completion and the conflict rules alike.
//! - **port_links**: one per connection, whichever side or sides state it.
//!   An empty `peer_port` is completed from the peer's ONE row naming this
//!   node back (with an empty `peer_port` or this port); with none, or more
//!   than one, the end stays without a port, never guessed. A link with both
//!   ports has its ends in order; a one-sided one has the stated end first.
//! - **port_conflicts**: `A:p` names `B:q`, and `B`'s one row `q` names peers
//!   that do not include `A` (or only `A`, at a port other than `p`). An
//!   empty peer is unspecified, never a conflict, and `A` among several
//!   peers is a shared port. Every claim touching the contested port `B:q`
//!   is listed under it and none of them is drawn: nothing is picked, not
//!   even by a majority.
//!
//! `lag` and `parent` are given as written: they name a row of the same
//! table, which is D6's `dangling` check to judge, not the model's.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mae_kbtypes::{key_matches, ValueType};
use serde::Serialize;

use super::{kind_of, FloorModel, KbNodes, MapNote, MapPart};
use crate::resolve::{Resolution, Resolver};
use crate::types::record_table::{record_table, CellLink, RecordRow};

/// One row of a node's port table, as the model gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortRow {
    pub port: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub peer: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer_port: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, PortAttr>,
}

/// A cell of a further column: node ids for a `ref(…)` column, else text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PortAttr {
    Text(String),
    Ids(Vec<String>),
}

/// One end of a connection; `port` absent when the end is not known.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PortEnd {
    pub node: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
}

/// A connection, and the nodes whose tables state it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PortLink {
    pub a: PortEnd,
    pub b: PortEnd,
    pub stated_by: Vec<String>,
}

/// A port two tables disagree about, and every claim touching it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PortConflict {
    pub node: String,
    pub port: String,
    pub claims: Vec<PortLink>,
}

impl FloorModel {
    /// How many port rows the model gives (what `max_model_ports` caps).
    pub fn port_rows(&self) -> usize {
        self.ports.values().map(Vec::len).sum()
    }
}

/// What reading one node's cells needs.
struct Cells<'a> {
    kb: &'a str,
    part: &'a MapPart,
    r: &'a Resolver<'a>,
    hidden: bool,
}

impl Cells<'_> {
    /// The model nodes `links` names, each once, in order; an unresolvable
    /// one marks the model `some_hidden` and is never named.
    fn ids(&mut self, links: &[CellLink]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        // beside `out`, so a cell of many links is linear, not quadratic
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for l in links {
            let here = l.kb.as_deref().is_none_or(|k| k == self.kb);
            if here && self.part.floor_of.contains_key(&l.target) {
                if seen.insert(l.target.as_str()) {
                    out.push(l.target.clone());
                }
            } else if self.r.resolve(self.kb, &l.target, l.kb.as_deref())
                == Resolution::Unresolvable
            {
                self.hidden = true;
            }
        }
        out
    }

    fn row(&mut self, row: &RecordRow, refs: &[&str], keys: &[&str]) -> Option<PortRow> {
        let port = row.text("port")?.to_string();
        let peer = row.get("peer").map_or(Vec::new(), |c| self.ids(&c.links));
        let mut attrs = BTreeMap::new();
        for (col, cell) in &row.cells {
            if ["port", "peer", "peer_port"]
                .iter()
                .any(|k| key_matches(k, col))
            {
                continue;
            }
            let key = keys.iter().find(|k| key_matches(k, col)).copied();
            let key = key.unwrap_or(col).to_string();
            if refs.iter().any(|k| key_matches(k, col)) {
                let ids = self.ids(&cell.links);
                if !ids.is_empty() {
                    attrs.entry(key).or_insert(PortAttr::Ids(ids));
                }
            } else if !cell.text.is_empty() {
                attrs
                    .entry(key)
                    .or_insert(PortAttr::Text(cell.text.clone()));
            }
        }
        Some(PortRow {
            port,
            peer,
            peer_port: row.text("peer_port").map(str::to_string),
            attrs,
        })
    }
}

/// Every model node's port rows; a `:PORTS:` that names no record table of
/// the kind, or a table that cannot be read, is a note.
fn tables(
    map: &KbNodes<'_>,
    part: &MapPart,
    r: &Resolver<'_>,
    notes: &mut Vec<MapNote>,
) -> (BTreeMap<String, Vec<PortRow>>, bool) {
    let mut cells = Cells {
        kb: map.kb,
        part,
        r,
        hidden: false,
    };
    let mut out = BTreeMap::new();
    for node in map.nodes {
        if !part.floor_of.contains_key(&node.id) || out.contains_key(&node.id) {
            continue;
        }
        let Some(kind) = kind_of(map.ty, node) else {
            continue;
        };
        let Some(name) = kind.decl.get("PORTS").map(|p| p.value.trim()) else {
            continue;
        };
        let mut note = |why: String| {
            notes.push(MapNote {
                subject: node.id.clone(),
                why,
            })
        };
        let Some(schema) = kind
            .record_tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
        else {
            note(format!(
                "its kind's :PORTS: {name:?} names no record table of the kind"
            ));
            continue;
        };
        let table = match record_table(&node.body, name) {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => {
                note(format!("its ports are not read: {e}"));
                continue;
            }
        };
        let keys: Vec<&str> = schema.rows.iter().map(|c| c.key.as_str()).collect();
        let refs: Vec<&str> = schema
            .rows
            .iter()
            .filter(|c| matches!(c.value, ValueType::Ref(_)))
            .map(|c| c.key.as_str())
            .collect();
        let rows: Vec<PortRow> = table
            .rows
            .iter()
            .filter_map(|row| cells.row(row, &refs, &keys))
            .collect();
        if !rows.is_empty() {
            out.insert(node.id.clone(), rows);
        }
    }
    (out, cells.hidden)
}

type Tables = BTreeMap<String, Vec<PortRow>>;

/// None, one, or more than one: all the rules below need to know.
enum Few<'a, T> {
    One(&'a T),
    Many,
}

// By hand: a derive would require `T: Copy`, and only the reference is copied.
impl<T> Clone for Few<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Few<'_, T> {}

fn add<'a, K: std::hash::Hash + Eq, T>(m: &mut HashMap<K, Few<'a, T>>, k: K, v: &'a T) {
    m.entry(k)
        .and_modify(|f| *f = Few::Many)
        .or_insert(Few::One(v));
}

/// Every table indexed once, so each statement is answered by lookups rather
/// than a scan of the peer's table: one note's table of many rows naming one
/// peer would otherwise cost the square of its size before `max_model_ports`
/// could refuse the answer.
struct Index<'a> {
    /// `(node, port)`: the rows of that name.
    named: HashMap<(&'a str, &'a str), Few<'a, PortRow>>,
    /// `(b, a, b's peer_port)`: `b`'s rows naming `a` with that `peer_port`.
    naming: HashMap<(&'a str, &'a str, Option<&'a str>), Few<'a, PortRow>>,
}

impl<'a> Index<'a> {
    fn of(t: &'a Tables) -> Self {
        let mut named = HashMap::new();
        let mut naming = HashMap::new();
        for (b, rows) in t {
            for r in rows {
                add(&mut named, (b.as_str(), r.port.as_str()), r);
                for a in &r.peer {
                    add(
                        &mut naming,
                        (b.as_str(), a.as_str(), r.peer_port.as_deref()),
                        r,
                    );
                }
            }
        }
        Index { named, naming }
    }

    /// The port `b`'s one row naming `a` back at `p` (or at no port) gives;
    /// none when no row, or more than one, could be it.
    fn completion(&self, a: &str, p: &str, b: &str) -> Option<String> {
        let open = self.naming.get(&(b, a, None)).copied();
        let at_p = self.naming.get(&(b, a, Some(p))).copied();
        match (open, at_p) {
            (Some(Few::One(r)), None) | (None, Some(Few::One(r))) => Some(r.port.clone()),
            _ => None,
        }
    }

    /// Whether `a:p → b:q` contests `b:q`: `b` has one row `q`, and it
    /// contradicts the statement.
    fn contested_by(&self, a: &str, p: &str, b: &str, q: &str) -> bool {
        matches!(self.named.get(&(b, q)), Some(Few::One(bq)) if contradicts(bq, a, p))
    }
}

/// Whether `B`'s row `bq` contradicts `A:p → B:q` (see the module doc).
fn contradicts(bq: &PortRow, a: &str, p: &str) -> bool {
    if bq.peer.is_empty() {
        return false;
    }
    match bq.peer.as_slice() {
        [only] if only == a => bq.peer_port.as_deref().is_some_and(|r| r != p),
        peers => !peers.iter().any(|x| x == a),
    }
}

/// A connection's ends in the model's order: both ports known, sorted; else
/// the end with a port first.
fn ends(x: PortEnd, y: PortEnd) -> (PortEnd, PortEnd) {
    if y.port.is_none() || (x.port.is_some() && x <= y) {
        (x, y)
    } else {
        (y, x)
    }
}

/// Each connection, by its two ends, and the nodes that state it.
type Stated = BTreeMap<(PortEnd, PortEnd), BTreeSet<String>>;

/// Every stated connection (merged across the sides that state it) and the
/// contested ports.
fn statements(t: &Tables) -> (Stated, BTreeSet<PortEnd>) {
    let ix = Index::of(t);
    let mut links = Stated::new();
    let mut contested = BTreeSet::new();
    for (a, rows) in t {
        for (row, b) in rows.iter().flat_map(|r| r.peer.iter().map(move |b| (r, b))) {
            let q = match &row.peer_port {
                Some(q) => {
                    if ix.contested_by(a, &row.port, b, q) {
                        contested.insert(end(b, Some(q.clone())));
                    }
                    Some(q.clone())
                }
                None => ix.completion(a, &row.port, b),
            };
            let key = ends(end(a, Some(row.port.clone())), end(b, q));
            links.entry(key).or_default().insert(a.clone());
        }
    }
    (links, contested)
}

fn end(node: &str, port: Option<String>) -> PortEnd {
    PortEnd {
        node: node.to_string(),
        port,
    }
}

/// The port fields, and `some_hidden` from a hidden cell link.
pub(super) fn derive(
    map: &KbNodes<'_>,
    part: &MapPart,
    r: &Resolver<'_>,
    model: &mut FloorModel,
    notes: &mut Vec<MapNote>,
) {
    let (t, hidden) = tables(map, part, r, notes);
    model.some_hidden |= hidden;
    let (stated, contested) = statements(&t);
    let mut conflicts: BTreeMap<PortEnd, BTreeSet<PortLink>> = BTreeMap::new();
    for ((a, b), by) in stated {
        let link = PortLink {
            a,
            b,
            stated_by: by.into_iter().collect(),
        };
        let at: Vec<&PortEnd> = [&link.a, &link.b]
            .into_iter()
            .filter(|e| contested.contains(*e))
            .collect();
        if at.is_empty() {
            model.port_links.push(link);
            continue;
        }
        for e in at {
            conflicts.entry(e.clone()).or_default().insert(link.clone());
        }
    }
    model.port_conflicts = conflicts
        .into_iter()
        .map(|(e, claims)| PortConflict {
            node: e.node,
            port: e.port.unwrap_or_default(),
            claims: claims.into_iter().collect(),
        })
        .collect();
    model.ports = t;
}

#[cfg(test)]
#[path = "floor_ports_tests.rs"]
mod tests;
