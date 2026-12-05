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
//!
//! Amendment 3 (E7–E11) reads six reserved columns out of `attrs` into the
//! row: `type` (resolved, see [`super::iface`]), `status`, `source` (the
//! row's own, else its node's `:SOURCE:`), `member`, `module` and `combo`;
//! adds the rows a node's hardware model gives (`from: "model"`, see
//! [`super::inventory`]); gives each link its `kind` and the `sources` its
//! stating rows cite; and lists a combo pair both of whose rows carry a
//! peer as a conflict (`reason: "combo-both-used"`). E10 reads `patch`
//! (when it links: the row's `panel`), `patch_port` and `cable`, and hands
//! the links to [`super::cabling`]: a panel position two connections pass
//! through is a conflict (`patch-port-shared`) at that position.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mae_kbtypes::{key_matches, ValueType};
use serde::Serialize;

use super::cabling;
use super::iface::{link_kind, resolve_types, IfType, LinkKind, TypeInput};
use super::inventory::{self, InventoryError};
use super::status::RowStatus;
use super::{kind_of, node_edges, same_rel, FloorModel, KbNodes, MapNote, MapPart};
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
    /// Stated, or inferred where the table leaves no doubt (E7).
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<IfType>,
    /// The type's IANA ifType name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iftype: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RowStatus>,
    /// The source node backing the row: its own `source`, else its node's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The stack member a physical row is on (E8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// The slot of the node's `modules` the row is on (E9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// The other row of a combo (dual-personality) pair (E9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combo: Option<String>,
    /// `"model"` for a row only the node's hardware model gives (E9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<&'static str>,
    /// The columns a stated row took from its model, in name order (E9).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filled: Vec<String>,
    /// The model's source, when the row took cells from it (E9, E11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<String>,
    /// The patch panel node a `patch` cell links to (E10); a `patch`
    /// written as text stays a text attribute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    /// The row's position on its panel (E10).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch_port: Option<String>,
    /// The label on the row's cable (E10).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cable: Option<String>,
}

impl PortRow {
    pub fn new(port: &str) -> Self {
        PortRow {
            port: port.to_string(),
            peer: Vec::new(),
            peer_port: None,
            attrs: BTreeMap::new(),
            ty: None,
            iftype: None,
            status: None,
            source: None,
            member: None,
            module: None,
            combo: None,
            from: None,
            filled: Vec::new(),
            model_source: None,
            panel: None,
            patch_port: None,
            cable: None,
        }
    }

    /// A text attribute's value.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.attrs.get(key) {
            Some(PortAttr::Text(t)) => Some(t.as_str()),
            _ => None,
        }
    }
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
    /// From the two ends' types (E7); a logical link is never a cable.
    pub kind: LinkKind,
    /// The sources the stating rows cite; empty (absent) is unsourced (E11).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A port two tables disagree about, and every claim touching it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PortConflict {
    pub node: String,
    pub port: String,
    pub claims: Vec<PortLink>,
    /// Absent when two tables disagree about the port; `combo-both-used`
    /// when both rows of a combo pair carry a peer (E9), and then each half
    /// lists the claims on both.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

impl FloorModel {
    /// How many port rows the model gives (what `max_model_ports` caps).
    pub fn port_rows(&self) -> usize {
        self.ports.values().map(Vec::len).sum()
    }
}

/// Columns read into the row itself, never into `attrs`.
const RESERVED: [&str; 11] = [
    "port",
    "peer",
    "peer_port",
    "type",
    "status",
    "source",
    "member",
    "module",
    "combo",
    "patch_port",
    "cable",
];

/// What reading the map's cells needs, and what reading them found.
pub(super) struct Cells<'a> {
    kb: &'a str,
    part: &'a MapPart,
    r: &'a Resolver<'a>,
    /// Admitted map-KB nodes, on a floor or not: what a `source` names.
    known: BTreeSet<&'a str>,
    pub(super) hidden: bool,
    pub(super) errors: Vec<InventoryError>,
}

impl<'a> Cells<'a> {
    pub(super) fn new(map: &'a KbNodes<'a>, part: &'a MapPart, r: &'a Resolver<'a>) -> Self {
        let known = map
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .filter(|id| !part.excluded.contains(*id))
            .collect();
        Cells {
            kb: map.kb,
            part,
            r,
            known,
            hidden: false,
            errors: Vec::new(),
        }
    }

    pub(super) fn error(
        &mut self,
        node: &str,
        port: Option<&str>,
        reason: &'static str,
        value: Option<&str>,
    ) {
        self.errors
            .push(InventoryError::new(node, port, reason, value));
    }

    /// The model nodes `links` names (`any`: or any admitted node of the map
    /// KB), each once, in order; an unresolvable one marks the model
    /// `some_hidden` and is never named.
    fn named(&mut self, links: &[CellLink], any: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        // beside `out`, so a cell of many links is linear, not quadratic
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for l in links {
            let here = l.kb.as_deref().is_none_or(|k| k == self.kb);
            let ok = self.part.floor_of.contains_key(&l.target)
                || (any && self.known.contains(l.target.as_str()));
            if here && ok {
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

    fn ids(&mut self, links: &[CellLink]) -> Vec<String> {
        self.named(links, false)
    }

    /// The one node a cell names, or none; more than one is `reason`.
    fn one(
        &mut self,
        at: (&str, &str),
        links: &[CellLink],
        any: bool,
        reason: &'static str,
    ) -> Option<String> {
        let ids = self.named(links, any);
        if ids.len() > 1 {
            self.error(at.0, Some(at.1), reason, None);
            return None;
        }
        ids.into_iter().next()
    }

    /// A node's own `:SOURCE:`, the default for its rows.
    fn node_source(&mut self, node: &crate::Node) -> Option<String> {
        let links: Vec<CellLink> = node_edges(node)
            .into_iter()
            .filter(|e| same_rel(&e.edge.rel, "source"))
            .map(|e| CellLink {
                target: e.edge.dst,
                kb: e.kb,
            })
            .collect();
        let ids = self.named(&links, true);
        if ids.len() > 1 {
            self.error(&node.id, None, "two-sources", None);
            return None;
        }
        ids.into_iter().next()
    }

    /// One row, and its stated `type` cell.
    fn row(
        &mut self,
        node: &str,
        row: &RecordRow,
        refs: &[&str],
        keys: &[&str],
    ) -> Option<(PortRow, Option<String>)> {
        let port = row.text("port")?;
        let mut out = PortRow::new(port);
        out.peer = row.get("peer").map_or(Vec::new(), |c| self.ids(&c.links));
        out.peer_port = row.text("peer_port").map(str::to_string);
        let at = (node, port);
        out.member = row
            .get("member")
            .and_then(|c| self.one(at, &c.links, false, "two-members"));
        out.source = row
            .get("source")
            .and_then(|c| self.one(at, &c.links, true, "two-sources"));
        out.module = row.text("module").map(|s| s.trim().to_string());
        out.combo = row.text("combo").map(|s| s.trim().to_string());
        out.patch_port = row.text("patch_port").map(|s| s.trim().to_string());
        out.cable = row.text("cable").map(|s| s.trim().to_string());
        // A `patch` that links names the panel; one written as text stays text.
        let patch = row.get("patch").filter(|c| !c.links.is_empty());
        if let Some(c) = patch {
            out.panel = self.one(at, &c.links, false, "two-panels");
        }
        if let Some(s) = row.text("status") {
            out.status = RowStatus::parse(s);
            if out.status.is_none() {
                self.error(node, Some(port), "unknown-row-status", Some(s));
            }
        }
        for (col, cell) in &row.cells {
            if RESERVED.iter().any(|k| key_matches(k, col))
                || (patch.is_some() && key_matches("patch", col))
            {
                continue;
            }
            let key = keys.iter().find(|k| key_matches(k, col)).copied();
            let key = key.unwrap_or(col).to_string();
            if refs.iter().any(|k| key_matches(k, col)) {
                let ids = self.ids(&cell.links);
                if !ids.is_empty() {
                    out.attrs.entry(key).or_insert(PortAttr::Ids(ids));
                }
            } else if !cell.text.is_empty() {
                out.attrs
                    .entry(key)
                    .or_insert(PortAttr::Text(cell.text.clone()));
            }
        }
        Some((out, row.text("type").map(str::to_string)))
    }
}

/// One node's port table as read: its rows, each row's stated `type`, and
/// what its kind declares.
pub(super) struct Table {
    pub(super) rows: Vec<PortRow>,
    pub(super) stated: Vec<Option<String>>,
    pub(super) default_type: Option<IfType>,
    pub(super) source: Option<String>,
}

impl Table {
    pub(super) fn empty() -> Self {
        Table {
            rows: Vec::new(),
            stated: Vec::new(),
            default_type: None,
            source: None,
        }
    }
}

/// A node's `:PORTS:` table as read, or `None` when its kind has none; a
/// `:PORTS:` that names no record table of the kind, or a table that cannot
/// be read, is a note.
pub(super) fn read_table(
    node: &crate::Node,
    ty: &mae_kbtypes::KbType,
    cells: &mut Cells<'_>,
    notes: &mut Vec<MapNote>,
) -> Option<Table> {
    let kind = kind_of(ty, node)?;
    let name = kind.decl.get("PORTS").map(|p| p.value.trim())?;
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
        return None;
    };
    let default_type = match kind.decl.get("PORT_TYPE").map(|p| p.value.trim()) {
        None => None,
        Some(v) => {
            let t = IfType::parse(v);
            if t.is_none() {
                note(format!("its kind's :PORT_TYPE: {v:?} is no interface type"));
            }
            t
        }
    };
    let mut table = Table {
        rows: Vec::new(),
        stated: Vec::new(),
        default_type,
        source: cells.node_source(node),
    };
    let body = match record_table(&node.body, name) {
        Ok(b) => b,
        Err(e) => {
            note(format!("its ports are not read: {e}"));
            return Some(table);
        }
    };
    let keys: Vec<&str> = schema.rows.iter().map(|c| c.key.as_str()).collect();
    let refs: Vec<&str> = schema
        .rows
        .iter()
        .filter(|c| matches!(c.value, ValueType::Ref(_)))
        .map(|c| c.key.as_str())
        .collect();
    for row in body.iter().flat_map(|b| b.rows.iter()) {
        if let Some((r, stated)) = cells.row(&node.id, row, &refs, &keys) {
            table.rows.push(r);
            table.stated.push(stated);
        }
    }
    Some(table)
}

/// Every model node's table, by node.
fn tables(
    map: &KbNodes<'_>,
    cells: &mut Cells<'_>,
    notes: &mut Vec<MapNote>,
) -> BTreeMap<String, Table> {
    let mut out = BTreeMap::new();
    for node in map.nodes {
        if !cells.part.floor_of.contains_key(&node.id) || out.contains_key(&node.id) {
            continue;
        }
        if let Some(t) = read_table(node, map.ty, cells, notes) {
            out.insert(node.id.clone(), t);
        }
    }
    out
}

/// Each table's types (E7), the node's source as each row's default, and
/// an error for a stated type that is no value of the vocabulary.
fn settle(tables: &mut BTreeMap<String, Table>, errors: &mut Vec<InventoryError>) {
    for (node, t) in tables.iter_mut() {
        let input: Vec<TypeInput<'_>> = t
            .rows
            .iter()
            .zip(&t.stated)
            .map(|(r, s)| TypeInput {
                port: &r.port,
                stated: s.as_deref(),
                parent: r.text("parent"),
                lag: r.text("lag"),
            })
            .collect();
        let (types, unknown) = resolve_types(&input, t.default_type);
        for i in unknown {
            let stated = t.stated[i].as_deref();
            errors.push(InventoryError::new(
                node,
                Some(&t.rows[i].port),
                "unknown-type",
                stated,
            ));
        }
        for (r, ty) in t.rows.iter_mut().zip(types) {
            r.ty = ty;
            r.iftype = ty.map(IfType::iana);
            if r.source.is_none() {
                r.source = t.source.clone();
            }
        }
    }
}

pub(super) type Tables = BTreeMap<String, Vec<PortRow>>;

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

/// Each end of a combo pair both of whose rows carry a peer, with the
/// other row's end.
fn combo_ends(t: &Tables) -> Vec<(PortEnd, PortEnd)> {
    let mut out = Vec::new();
    for (node, rows) in t {
        let by: HashMap<&str, &PortRow> = rows.iter().map(|r| (r.port.as_str(), r)).collect();
        for r in rows {
            let Some(other) = r.combo.as_deref().and_then(|c| by.get(c)) else {
                continue;
            };
            if !r.peer.is_empty() && !other.peer.is_empty() && other.port != r.port {
                out.push((
                    end(node, Some(r.port.clone())),
                    end(node, Some(other.port.clone())),
                ));
            }
        }
    }
    out
}

/// A link's kind and the sources its stating rows cite.
fn finish_link(ix: &Index<'_>, a: PortEnd, b: PortEnd, by: BTreeSet<String>) -> PortLink {
    let row = |e: &PortEnd| match e
        .port
        .as_deref()
        .map(|p| ix.named.get(&(e.node.as_str(), p)))
    {
        Some(Some(Few::One(r))) => Some(*r),
        _ => None,
    };
    let (ra, rb) = (row(&a), row(&b));
    let kind = link_kind(ra.and_then(|r| r.ty), rb.and_then(|r| r.ty));
    let sources: BTreeSet<String> = [(&a, ra), (&b, rb)]
        .into_iter()
        .filter(|(e, _)| by.contains(&e.node))
        .filter_map(|(_, r)| r.and_then(|r| r.source.clone()))
        .collect();
    PortLink {
        a,
        b,
        stated_by: by.into_iter().collect(),
        kind,
        sources: sources.into_iter().collect(),
    }
}

/// The links and conflicts of the settled tables, and the panels' uses.
fn connect(t: &Tables, model: &mut FloorModel, errors: &mut Vec<InventoryError>) {
    let ix = Index::of(t);
    let (stated, disagree) = statements(t);
    let mut contested: BTreeMap<PortEnd, Option<&'static str>> =
        disagree.into_iter().map(|e| (e, None)).collect();
    let combos = combo_ends(t);
    for (e, _) in &combos {
        contested
            .entry(e.clone())
            .or_insert(Some("combo-both-used"));
    }
    let links: Vec<PortLink> = stated
        .into_iter()
        .map(|((a, b), by)| finish_link(&ix, a, b, by))
        .collect();
    let cab = cabling::cabling(t, &links, errors);
    // A shared panel position contests every connection through it.
    let mut through: BTreeMap<usize, Vec<&PortEnd>> = BTreeMap::new();
    for (pos, ls) in &cab.shared {
        contested
            .entry(pos.clone())
            .or_insert(Some("patch-port-shared"));
        for i in ls {
            through.entry(*i).or_default().push(pos);
        }
    }
    let mut conflicts: BTreeMap<PortEnd, BTreeSet<PortLink>> = BTreeMap::new();
    for (i, link) in links.into_iter().enumerate() {
        let mut at: Vec<&PortEnd> = [&link.a, &link.b]
            .into_iter()
            .filter(|e| contested.contains_key(*e))
            .collect();
        at.extend(through.get(&i).into_iter().flatten().copied());
        if at.is_empty() {
            model.port_links.push(link);
            continue;
        }
        for e in at {
            conflicts.entry(e.clone()).or_default().insert(link.clone());
        }
    }
    // Each half of a pair used twice lists both uses: the port they share
    // is what is contested, and each row has at least one.
    let halves: Vec<(PortEnd, BTreeSet<PortLink>)> = combos
        .iter()
        .filter_map(|(e, other)| Some((e.clone(), conflicts.get(other)?.clone())))
        .collect();
    for (e, claims) in halves {
        conflicts.entry(e).or_default().extend(claims);
    }
    model.port_conflicts = conflicts
        .into_iter()
        .map(|(e, claims)| PortConflict {
            reason: contested.get(&e).copied().flatten(),
            node: e.node,
            port: e.port.unwrap_or_default(),
            claims: claims.into_iter().collect(),
        })
        .collect();
    model.panels = cab.panels;
}

/// The port fields (E1–E3, E7–E11), and `some_hidden` from a hidden cell
/// link. `stacks` is each stack's members (E8). Returns each model node's
/// own `:SOURCE:` (E11), ported or not.
pub(super) fn derive(
    map: &KbNodes<'_>,
    part: &MapPart,
    r: &Resolver<'_>,
    stacks: &inventory::Stacks,
    model: &mut FloorModel,
    notes: &mut Vec<MapNote>,
) -> BTreeMap<String, String> {
    let mut cells = Cells::new(map, part, r);
    let node_sources: BTreeMap<String, String> = map
        .nodes
        .iter()
        .filter(|n| part.floor_of.contains_key(&n.id))
        .filter_map(|n| cells.node_source(n).map(|s| (n.id.clone(), s)))
        .collect();
    let mut tables = tables(map, &mut cells, notes);
    let mut modules = inventory::modules(map, part, &mut cells.errors, notes);
    let templates = inventory::templates(map, part, &mut cells, notes);
    inventory::expand(
        map,
        part,
        stacks,
        &templates,
        &mut tables,
        &mut modules,
        &mut cells.errors,
    );
    settle(&mut tables, &mut cells.errors);
    inventory::check(&tables, &modules, &stacks.members, &mut cells.errors);
    let t: Tables = tables
        .into_iter()
        .filter(|(_, t)| !t.rows.is_empty())
        .map(|(n, t)| (n, t.rows))
        .collect();
    connect(&t, model, &mut cells.errors);
    model.address_conflicts = super::address::duplicates(&t);
    model.some_hidden |= cells.hidden;
    model.inventory_errors.extend(cells.errors);
    model.ports = t;
    model.modules = modules.into_iter().filter(|(_, m)| !m.is_empty()).collect();
    node_sources
}

#[cfg(test)]
#[path = "floor_ports_tests.rs"]
mod tests;
