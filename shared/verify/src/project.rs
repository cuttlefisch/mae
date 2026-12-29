//! Projection of knowledge-base nodes into a snapshot (ADR-123 D10).
//!
//! A **mapping** (`maeverify-map/1`) says, as data, which nodes are objects
//! of which kind, which property holds which attribute, and which links are
//! edges. The projection only copies what the nodes say; every rule that
//! judges the evidence stays a formula.
//!
//! @ai-caution: [soundness] Information lost here may only make a verdict
//! unknown, never flip it. So a value that does not parse is left unknown, an
//! edge that cannot be placed is dropped only from a kind left open, and a
//! closure claim is dropped (the kind stays open) whenever the projection
//! cannot stand behind it. Never "repair" a value or guess an end.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::model::{nfc, Snapshot, Ty, SNAPSHOT_FORMAT};

pub const MAP_FORMAT: &str = "maeverify-map/1";
pub const NODES_FORMAT: &str = "maeverify-kbnodes/1";
pub const PROJECTION_FORMAT: &str = "maeverify-projection/1";

/// How nodes become a snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub format: String,
    /// The offset of the zone the KB's dates are written in. Required when
    /// any attribute or closure reads a date: an org timestamp has no zone,
    /// and a silent default would shift every freshness check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utc_offset_minutes: Option<i64>,
    /// Object kinds and node-backed relation kinds.
    pub kinds: BTreeMap<String, KindMap>,
    /// Relation kinds whose edges are the KB's links.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, LinkMap>,
    /// The kinds the mapping claims complete, each on a basis of nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<ClosureMap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindMap {
    pub select: Select,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, AttrMap>,
    /// A node-backed relation: the end kinds, and the properties naming the
    /// end nodes. All four or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_property: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_property: Option<String>,
}

/// Which nodes are of a kind: a tag, a property equal to a value, or the
/// node's kind **as written** (ADR-114 D1). Never the store's kind enum,
/// which reads a domain kind (`vm`) back as `note`: a node whose written
/// kind the reader does not know has no `kind`, and `Kind` never selects it.
/// A node that silently fell out of a kind is a missing object, so the
/// projection names every kind that selected nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Select {
    Tag(String),
    Property { key: String, equals: String },
    Kind(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttrMap {
    #[serde(rename = "type")]
    pub ty: String,
    pub property: String,
    /// `date`: an `int` written as an org date (`2026-12-01`,
    /// `<2026-12-01 Tue 10:30>`), read as unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// A table from written values to values; anything else is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<BTreeMap<String, Json>>,
    /// Written values that mean "known absent" (`null`) for this attribute
    /// only: a word that is null for one attribute can be a real symbol of
    /// another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub null: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkMap {
    pub rel: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosureMap {
    pub kind: String,
    pub basis: Vec<String>,
    /// The basis nodes' property holding when the claim was established; the
    /// oldest of them is the claim's `as_of`.
    pub as_of_property: String,
    /// The basis nodes' property holding how many objects of the kind they
    /// found. Required: a node whose selector was mistyped leaves its kind
    /// without a trace, and only a count the basis states can notice.
    pub count_property: String,
}

/// The nodes of one KB, as an adapter read them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KbNodes {
    pub format: String,
    pub nodes: Vec<KbNode>,
    /// Why the adapter could not read the whole KB, if it could not. Any
    /// entry drops every closure claim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KbNode {
    pub id: String,
    /// The node's kind as written, when the reader knows it (ADR-114 D1);
    /// absent when it does not, as for a store row written before the
    /// written kind was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<KbLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KbLink {
    pub dst: String,
    pub rel: String,
}

/// What a projection produced, and everything it did not take.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Projection {
    pub format: String,
    pub snapshot: Json,
    pub diagnostics: Vec<Diagnostic>,
    pub closures_dropped: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// The node, or for a closure the kind, it is about.
    pub subject: String,
    pub what: String,
}

fn diag(subject: &str, what: impl Into<String>) -> Diagnostic {
    Diagnostic {
        subject: subject.to_string(),
        what: what.into(),
    }
}

/// Project `nodes` through `map` at `instant` (unix seconds, an input).
/// `Err` is a mapping or input that cannot be used; a value or an edge that
/// cannot be read is a diagnostic, never an error.
pub fn project(nodes: &KbNodes, map: &Mapping, instant: i64) -> Result<Projection, String> {
    check_mapping(map)?;
    if nodes.format != NODES_FORMAT {
        return Err(format!("the nodes' format is not {NODES_FORMAT}"));
    }
    let by_id = index_nodes(&nodes.nodes)?;
    let kind_of = classify(&nodes.nodes, map)?;
    let mut out = Builder::default();
    out.ambiguous_selectors(&nodes.nodes, map);
    out.unselected(&nodes.nodes, map, &kind_of);
    for n in &nodes.nodes {
        let Some(kind) = kind_of.get(n.id.as_str()) else {
            continue;
        };
        out.node(n, kind, &map.kinds[*kind], map, &kind_of);
    }
    for n in &nodes.nodes {
        out.links(n, map, &kind_of, &by_id);
    }
    if let Some(id) = out.collisions.first() {
        return Err(format!("the edge id {id:?} is already a node's"));
    }
    let closed = out.closures(map, &nodes.incomplete, &by_id);
    let snapshot = json!({
        "format": SNAPSHOT_FORMAT,
        "instant": instant,
        "schema": schema(map),
        "closed": closed,
        "objects": out.objects.into_values().collect::<Vec<_>>(),
    });
    Snapshot::from_value(&snapshot).map_err(|e| format!("the projected snapshot: {e}"))?;
    Ok(Projection {
        format: PROJECTION_FORMAT.into(),
        snapshot,
        diagnostics: out.diagnostics,
        closures_dropped: out.dropped,
    })
}

// ---------------------------------------------------------------------------
// The mapping
// ---------------------------------------------------------------------------

fn check_mapping(map: &Mapping) -> Result<(), String> {
    if map.format != MAP_FORMAT {
        return Err(format!("the mapping's format is not {MAP_FORMAT}"));
    }
    if let Some(o) = map.utc_offset_minutes {
        if !(-12 * 60..=14 * 60).contains(&o) {
            return Err(format!(
                "utc_offset_minutes {o} is not a UTC offset (-720..=840)"
            ));
        }
    }
    for (name, k) in &map.kinds {
        check_kind(map, name, k)?;
    }
    for (name, l) in &map.links {
        if map.kinds.contains_key(name) {
            return Err(format!("{name:?} is both a kind and a link kind"));
        }
        for end in [&l.from, &l.to] {
            entity_kind(map, end).map_err(|e| format!("link kind {name:?}: {e}"))?;
        }
    }
    let mut joins = BTreeSet::new();
    for (name, l) in &map.links {
        if !joins.insert((&l.rel, &l.from, &l.to)) {
            return Err(format!("link kind {name:?} repeats another's rel and ends"));
        }
    }
    let mut seen = BTreeSet::new();
    for c in &map.closed {
        if !map.kinds.contains_key(&c.kind) && !map.links.contains_key(&c.kind) {
            return Err(format!("a closure names the undeclared kind {:?}", c.kind));
        }
        if !seen.insert(&c.kind) {
            return Err(format!("the kind {:?} is closed twice", c.kind));
        }
        if c.basis.is_empty() {
            return Err(format!("the closure of {:?} has no basis", c.kind));
        }
    }
    Ok(())
}

fn check_kind(map: &Mapping, name: &str, k: &KindMap) -> Result<(), String> {
    let ends = [&k.from, &k.to, &k.from_property, &k.to_property];
    let set = ends.iter().filter(|e| e.is_some()).count();
    if set != 0 && set != 4 {
        return Err(format!(
            "kind {name:?} needs from, to, from_property and to_property, or none"
        ));
    }
    for end in [&k.from, &k.to].into_iter().flatten() {
        entity_kind(map, end).map_err(|e| format!("kind {name:?}: {e}"))?;
    }
    for (attr, a) in &k.attrs {
        check_attr(map, a).map_err(|e| format!("{name}.{attr}: {e}"))?;
    }
    Ok(())
}

fn entity_kind(map: &Mapping, end: &str) -> Result<(), String> {
    match map.kinds.get(end) {
        None => Err(format!("the end {end:?} is not a declared kind")),
        Some(k) if k.from.is_some() => Err(format!("the end {end:?} is a relation kind")),
        Some(_) => Ok(()),
    }
}

fn check_attr(map: &Mapping, a: &AttrMap) -> Result<(), String> {
    let ty = Ty::parse(&a.ty).ok_or("the type is not bool|int|sym")?;
    match a.format.as_deref() {
        None => {}
        Some("date") if ty == Ty::Int && map.utc_offset_minutes.is_none() => {
            return Err("a date needs the mapping's utc_offset_minutes".into());
        }
        Some("date") if ty == Ty::Int => {}
        Some(f) => return Err(format!("the format {f:?} is not date on an int")),
    }
    for (written, v) in a.values.iter().flatten() {
        if typed(v, ty).is_none() {
            return Err(format!("the value for {written:?} is not a {}", a.ty));
        }
    }
    Ok(())
}

/// A JSON value as an attribute value of `ty`, symbols normalised to NFC.
fn typed(v: &Json, ty: Ty) -> Option<Json> {
    match (ty, v) {
        (Ty::Bool, Json::Bool(_)) => Some(v.clone()),
        (Ty::Int, Json::Number(n)) => n.as_i64().map(Json::from),
        (Ty::Sym, Json::String(s)) if !s.is_empty() => Some(Json::String(nfc(s))),
        _ => None,
    }
}

fn schema(map: &Mapping) -> Json {
    let mut kinds = serde_json::Map::new();
    for (name, k) in &map.kinds {
        let attrs: serde_json::Map<String, Json> = k
            .attrs
            .iter()
            .map(|(a, m)| (a.clone(), Json::String(m.ty.clone())))
            .collect();
        let mut d = json!({ "attrs": attrs });
        if let (Some(f), Some(t)) = (&k.from, &k.to) {
            d["from"] = json!(f);
            d["to"] = json!(t);
        }
        kinds.insert(name.clone(), d);
    }
    for (name, l) in &map.links {
        kinds.insert(
            name.clone(),
            json!({"attrs": {}, "from": l.from, "to": l.to}),
        );
    }
    json!({ "kinds": kinds })
}

// ---------------------------------------------------------------------------
// Nodes
// ---------------------------------------------------------------------------

fn index_nodes(nodes: &[KbNode]) -> Result<BTreeMap<&str, &KbNode>, String> {
    let mut by_id = BTreeMap::new();
    for n in nodes {
        if by_id.insert(n.id.as_str(), n).is_some() {
            return Err(format!("the node {:?} is listed twice", n.id));
        }
    }
    Ok(by_id)
}

/// Each node's kind. A node two kinds select is refused: placing it in
/// either would be a guess.
fn classify<'a>(
    nodes: &'a [KbNode],
    map: &'a Mapping,
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let mut kind_of = BTreeMap::new();
    for n in nodes {
        let hits: Vec<&str> = map
            .kinds
            .iter()
            .filter(|(_, k)| selects(&k.select, n))
            .map(|(name, _)| name.as_str())
            .collect();
        match hits.as_slice() {
            [] => {}
            [k] => {
                kind_of.insert(n.id.as_str(), *k);
            }
            many => {
                return Err(format!(
                    "the node {:?} is selected by the kinds {}",
                    n.id,
                    many.join(", ")
                ))
            }
        }
    }
    Ok(kind_of)
}

fn selects(s: &Select, n: &KbNode) -> bool {
    match s {
        Select::Tag(t) => n.tags.iter().any(|x| x == t),
        Select::Kind(k) => n.kind.as_deref() == Some(k.as_str()),
        Select::Property { key, equals } => {
            matches!(property(n, key), Lookup::Value(v) if v == equals.trim())
        }
    }
}

enum Lookup<'a> {
    Absent,
    Value(&'a str),
    /// Two keys that differ only in case: org reads keys case-insensitively.
    Ambiguous,
}

fn property<'a>(n: &'a KbNode, key: &str) -> Lookup<'a> {
    let mut hits = n
        .properties
        .iter()
        .filter(|(k, _)| k.to_lowercase() == key.to_lowercase());
    match (hits.next(), hits.next()) {
        (None, _) => Lookup::Absent,
        (Some((_, v)), None) => Lookup::Value(v.trim()),
        (Some(_), Some(_)) => Lookup::Ambiguous,
    }
}

// ---------------------------------------------------------------------------
// Building the snapshot
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Builder {
    /// Keyed by id, so the snapshot lists objects in a fixed order.
    objects: BTreeMap<String, Json>,
    diagnostics: Vec<Diagnostic>,
    dropped: Vec<Diagnostic>,
    /// Relation kinds that lost an edge: they cannot be claimed closed.
    lost_edge: BTreeSet<String>,
    /// Edge ids that are already another object's.
    collisions: Vec<String>,
}

impl Builder {
    fn node(
        &mut self,
        n: &KbNode,
        kind: &str,
        k: &KindMap,
        map: &Mapping,
        kind_of: &BTreeMap<&str, &str>,
    ) {
        let mut attrs = serde_json::Map::new();
        for (name, a) in &k.attrs {
            if let Some(v) = self.attr(n, name, a, map) {
                attrs.insert(name.clone(), v);
            }
        }
        let mut o = json!({"id": n.id, "kind": kind, "attrs": attrs});
        if let (Some(fk), Some(tk), Some(fp), Some(tp)) =
            (&k.from, &k.to, &k.from_property, &k.to_property)
        {
            let ends = (self.end(n, fp, fk, kind_of), self.end(n, tp, tk, kind_of));
            let (Some(f), Some(t)) = ends else {
                self.lost_edge.insert(kind.to_string());
                return;
            };
            o["from"] = json!(f);
            o["to"] = json!(t);
        }
        self.objects.insert(n.id.clone(), o);
    }

    /// One attribute: absent stays unknown (no entry), a null word is
    /// `null`, and a value that does not read is unknown with a diagnostic.
    fn attr(&mut self, n: &KbNode, name: &str, a: &AttrMap, map: &Mapping) -> Option<Json> {
        let raw = match property(n, &a.property) {
            Lookup::Absent => return None,
            Lookup::Ambiguous => {
                self.note(&n.id, format!("{name}: {:?} is set twice", a.property));
                return None;
            }
            Lookup::Value(v) => v,
        };
        if a.null.iter().any(|w| w.trim() == raw) {
            return Some(Json::Null);
        }
        let v = read_value(raw, a, map.utc_offset_minutes);
        if v.is_none() {
            self.note(&n.id, format!("{name}: {raw:?} is not a {}", a.ty));
        }
        v
    }

    /// The node an end property names, if it is a node of the end kind.
    fn end(
        &mut self,
        n: &KbNode,
        prop: &str,
        want: &str,
        kind_of: &BTreeMap<&str, &str>,
    ) -> Option<String> {
        let id = match property(n, prop) {
            Lookup::Value(v) => link_target(v),
            _ => None,
        };
        let Some(id) = id else {
            self.note(&n.id, format!("{prop} does not name one node"));
            return None;
        };
        if kind_of.get(id.as_str()) != Some(&want) {
            self.note(&n.id, format!("{prop} names {id:?}, which is not a {want}"));
            return None;
        }
        Some(id)
    }

    fn links(
        &mut self,
        n: &KbNode,
        map: &Mapping,
        kind_of: &BTreeMap<&str, &str>,
        by_id: &BTreeMap<&str, &KbNode>,
    ) {
        for l in &n.links {
            let kinds: Vec<&String> = map
                .links
                .iter()
                .filter(|(_, m)| m.rel == l.rel)
                .map(|(name, _)| name)
                .collect();
            if kinds.is_empty() {
                continue;
            }
            let ends = (kind_of.get(n.id.as_str()), kind_of.get(l.dst.as_str()));
            let placed = kinds.iter().find(|k| {
                let m = &map.links[k.as_str()];
                ends == (Some(&m.from.as_str()), Some(&m.to.as_str()))
            });
            match placed {
                Some(k) => self.edge(k, &n.id, &l.dst),
                None => self.lose_link(n, l, &kinds, by_id),
            }
        }
    }

    fn edge(&mut self, kind: &str, src: &str, dst: &str) {
        let id = format!("{kind}:{src}->{dst}");
        let o = json!({"id": id, "kind": kind, "attrs": {}, "from": src, "to": dst});
        match self.objects.get(&id) {
            None => {
                self.objects.insert(id, o);
            }
            Some(prev) if *prev == o => {}
            Some(_) => self.collisions.push(id),
        }
    }

    /// A link of a mapped `rel` whose ends are not the kinds any link kind
    /// with that `rel` joins: every such kind lost an edge.
    fn lose_link(
        &mut self,
        n: &KbNode,
        l: &KbLink,
        kinds: &[&String],
        by_id: &BTreeMap<&str, &KbNode>,
    ) {
        let why = if by_id.contains_key(l.dst.as_str()) {
            "joins kinds no link kind with that rel joins"
        } else {
            "points at a node that does not exist"
        };
        self.note(&n.id, format!("the {} link to {:?} {why}", l.rel, l.dst));
        for k in kinds {
            self.lost_edge.insert((*k).clone());
        }
    }

    /// A selector key set twice selects nothing: say so, since the node then
    /// leaves its kind (the closure count is what keeps that sound).
    fn ambiguous_selectors(&mut self, nodes: &[KbNode], map: &Mapping) {
        for n in nodes {
            for (kind, k) in &map.kinds {
                if let Select::Property { key, .. } = &k.select {
                    if matches!(property(n, key), Lookup::Ambiguous) {
                        self.note(&n.id, format!("{key:?} is set twice; not a {kind}"));
                    }
                }
            }
        }
    }

    /// A kind that selected no node is said, by kind: an empty kind and a
    /// selector that matches nothing read alike in every verdict. So is
    /// every node a `Kind` selector cannot see, its written kind unknown.
    fn unselected(&mut self, nodes: &[KbNode], map: &Mapping, kind_of: &BTreeMap<&str, &str>) {
        let chosen: BTreeSet<&str> = kind_of.values().copied().collect();
        for kind in map.kinds.keys() {
            if !chosen.contains(kind.as_str()) {
                self.note(kind, "the kind's selector chose no node".into());
            }
        }
        if map
            .kinds
            .values()
            .any(|k| matches!(k.select, Select::Kind(_)))
        {
            for n in nodes.iter().filter(|n| n.kind.is_none()) {
                self.note(
                    &n.id,
                    "its kind as written is not known; no kind selector chooses it".into(),
                );
            }
        }
    }

    fn note(&mut self, subject: &str, what: String) {
        self.diagnostics.push(diag(subject, what));
    }

    fn closures(
        &mut self,
        map: &Mapping,
        incomplete: &[String],
        by_id: &BTreeMap<&str, &KbNode>,
    ) -> Vec<Json> {
        let mut out = Vec::new();
        for c in &map.closed {
            match self.closure(c, map, incomplete, by_id) {
                Ok(as_of) => out.push(json!({"kind": c.kind, "basis": c.basis, "as_of": as_of})),
                Err(why) => self.dropped.push(diag(&c.kind, why)),
            }
        }
        out
    }

    fn closure(
        &self,
        c: &ClosureMap,
        map: &Mapping,
        incomplete: &[String],
        by_id: &BTreeMap<&str, &KbNode>,
    ) -> Result<i64, String> {
        if let Some(why) = incomplete.first() {
            return Err(format!("the KB was not read whole: {why}"));
        }
        if self.lost_edge.contains(&c.kind) {
            return Err("an edge of this kind could not be placed".into());
        }
        let have = self
            .objects
            .values()
            .filter(|o| o["kind"] == c.kind.as_str())
            .count() as i64;
        let mut as_of = i64::MAX;
        for b in &c.basis {
            let node = by_id
                .get(b.as_str())
                .filter(|_| self.objects.contains_key(b.as_str()))
                .ok_or_else(|| format!("the basis {b:?} is not a projected node"))?;
            let read = |key: &str, f: &dyn Fn(&str) -> Option<i64>| {
                match property(node, key) {
                    Lookup::Value(v) => f(v),
                    _ => None,
                }
                .ok_or_else(|| format!("the basis {b:?} has no readable {key}"))
            };
            let at = read(&c.as_of_property, &|v| read_time(v, map.utc_offset_minutes))?;
            let said = read(&c.count_property, &|v| v.parse::<i64>().ok())?;
            if said != have {
                return Err(format!(
                    "the basis {b:?} counted {said}, the projection has {have}"
                ));
            }
            as_of = as_of.min(at);
        }
        Ok(as_of)
    }
}

// ---------------------------------------------------------------------------
// Reading values
// ---------------------------------------------------------------------------

fn read_value(raw: &str, a: &AttrMap, offset: Option<i64>) -> Option<Json> {
    let ty = Ty::parse(&a.ty)?;
    if let Some(table) = &a.values {
        return table.get(raw).and_then(|v| typed(v, ty));
    }
    match (ty, a.format.as_deref()) {
        (Ty::Int, Some("date")) => read_date(raw, offset?).map(Json::from),
        (Ty::Int, _) => raw.parse::<i64>().ok().map(Json::from),
        (Ty::Bool, _) => match raw {
            "true" => Some(Json::Bool(true)),
            "false" => Some(Json::Bool(false)),
            _ => None,
        },
        (Ty::Sym, _) => typed(&Json::String(raw.to_string()), Ty::Sym),
    }
}

/// A closure's time: an integer, or a date when the mapping has an offset.
fn read_time(raw: &str, offset: Option<i64>) -> Option<i64> {
    raw.parse::<i64>().ok().or_else(|| read_date(raw, offset?))
}

/// An org date or timestamp, `YYYY-MM-DD`, optionally in `<…>` or `[…]`,
/// with a day name and `HH:MM`, at `offset` minutes from UTC. Ranges,
/// repeaters and anything else are not read.
pub fn read_date(raw: &str, offset: i64) -> Option<i64> {
    let inner = match raw.as_bytes() {
        [b'<', .., b'>'] | [b'[', .., b']'] => &raw[1..raw.len() - 1],
        _ => raw,
    };
    let mut parts = inner.split_whitespace();
    let days = civil_days(parts.next()?)?;
    let rest: Vec<&str> = parts.collect();
    let (name, time) = match rest.as_slice() {
        [] => (None, None),
        [t] if clock(t).is_some() => (None, Some(*t)),
        [n] => (Some(*n), None),
        [n, t] => (Some(*n), Some(*t)),
        _ => return None,
    };
    if name.is_some_and(|n| !n.chars().all(|c| c.is_alphabetic() || c == '.')) {
        return None;
    }
    let minutes = match time {
        Some(t) => clock(t)?,
        None => 0,
    };
    days.checked_mul(86_400)?
        .checked_add(minutes.checked_sub(offset)?.checked_mul(60)?)
}

/// `H:MM` or `HH:MM`, ASCII digits only.
fn clock(p: &str) -> Option<i64> {
    let (h, m) = p.split_once(':')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=2).contains(&h.len()) || m.len() != 2 || !digits(h) || !digits(m) {
        return None;
    }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date (Hinnant's algorithm).
pub(crate) fn civil_days(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let shape = b.iter().enumerate().all(|(i, c)| match i {
        4 | 7 => *c == b'-',
        _ => c.is_ascii_digit(),
    });
    if b.len() != 10 || !shape {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let len = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&m) || d < 1 || d > len[(m - 1) as usize] {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// The one node an end property names: a bare id, or one org link
/// (`[[id:X]]`, `[[X][label]]`).
fn link_target(v: &str) -> Option<String> {
    let inner = v.strip_prefix("[[").and_then(|r| r.strip_suffix("]]"));
    let target = match inner {
        Some(i) => i.split_once("][").map_or(i, |(t, _)| t),
        None => v,
    };
    let target = target.strip_prefix("id:").unwrap_or(target).trim();
    let bad = target.is_empty() || target.contains(char::is_whitespace) || target.contains("]");
    (!bad).then(|| target.to_string())
}
