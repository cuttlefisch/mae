//! `floor_model/1` (ADR-121 D16, read by ADR-122's floors view): a map
//! type's floors, the nodes on them, the off-stack tied groups and the links
//! that tie them in. Pure: it reads the nodes it is given, through the one
//! resolver (D10) for anything outside a KB, and never a store.
//!
//! The contract is the FROZEN `docs/verification/fixtures/floor-model/
//! floor_model.schema.json`; D16's own fields (`type`, `facet`, `crossing`,
//! `overlays`, `covered_by`, a tie link's `origin`) ride along as fields a
//! reader ignores. Every golden is validated against that schema.
//!
//! What is derived, and from what:
//! - **floors**: the values of the vocabulary `:MAP_FACET:` names, in
//!   `:ORDER:`; each its value note's page.
//! - **nodes**: the map KB's nodes whose kind implies a floor (`:FACET_<F>:`).
//!   `label` is the title, `page` the node itself, `quantity` a `:GROUP_OF:`
//!   kind's one `int` property (2 or more), `proposed` per D15.
//! - **anchors / unanchored**: each node's edges of a `:PLACEMENT: true`
//!   relation. A target in the model anchors it; one that resolves
//!   `unresolvable` sets `some_hidden` and lists nothing; any other is
//!   unanchored, named as written.
//! - **regions**: nodes of a kind marked `:REGION: <relation>`, never floor
//!   nodes; members are what the relation names among model nodes, all on
//!   one floor.
//! - **links**: edges of a relation the map type declares between two model
//!   nodes, one per `(from, to, rel)`.
//! - **tied / tie_links / covered_by**: each tied KB the caller passes (it
//!   passes only those the reader may read), whose type is `:MAP: tied`,
//!   `:TIES_TO:` this type and version, and declares `:MAP_GROUP:` and
//!   `:COVERS:`. Its `:COVERS:` path, under `:COVERS_ORIGINS:`, from each of
//!   its nodes reaches map nodes: those are its tie links, `via` the nodes in
//!   between. Only that path ties; a passing mention never does (D16).
//! - **ambiguous**: a covering tie whose target is held in two or more KBs,
//!   or is an anchor two or more nodes of one KB claim, is not drawn and is
//!   listed here (D10's no-pick rule); never silently dropped.
//! - **some_hidden**: any edge from a node in the model resolves
//!   `unresolvable` (D10). No count, no floor.
//! - **ports / port_links / port_conflicts**: the port tables a kind marks
//!   `:PORTS:` (Amendment 1, E3; Amendment 3, E7–E11); see [`ports`].
//! - **members / modules / inventory_errors**: stacks, slots and what the
//!   inventory's tables say that cannot stand (Amendment 3, E8–E9); see
//!   [`inventory`]. A stack is anchored over its members.
//! - **status / use / state / sources**: one `:STATUS:` split into the
//!   contract's fields, and each cited source's `:EVIDENCE:` (E11); see
//!   [`status`].
//!
//! Fields the frozen schema has and no declaration yet derives (`columns`,
//! `aspects`, a floor's `placement`, `people`) are absent: nothing here
//! infers them from content (D16).

use std::collections::{BTreeMap, BTreeSet};

use mae_kbtypes::{
    key_matches, resolve_value, KbType, Kind, MapRole, ValueMatch, ValueType, VocabValue,
};
use serde::Serialize;

use crate::resolve::{Resolution, Resolver};
use crate::traverse::{walk, EdgeIndex, Limits, PathSpec, TypedEdge};
use crate::Node;

#[path = "floor_ports.rs"]
pub mod ports;
pub use ports::{PortAttr, PortConflict, PortEnd, PortLink, PortRow};
#[path = "floor_address.rs"]
pub mod address;
#[path = "floor_cabling.rs"]
pub mod cabling;
#[path = "floor_cluster.rs"]
mod cluster;
#[path = "floor_elevation.rs"]
pub mod elevation;
#[path = "floor_iface.rs"]
pub mod iface;
#[path = "floor_inventory.rs"]
pub mod inventory;
#[path = "floor_status.rs"]
pub mod status;
pub use address::AddressConflict;
pub use cabling::PanelUse;
pub use elevation::{Elevation, Position, PositionConflict, PositionError, PositionErrorReason};
pub use iface::{IfType, LinkKind};
pub use inventory::{InventoryError, ModuleRow, ModuleState};
pub use status::{Evidence, NodeState, RowStatus, SourceInfo, Use};

/// The contract's version key.
pub const FLOOR_MODEL_SCHEMA: &str = "floor_model/1";

/// Who the model is for (D15, ADR-113 Amendment 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// An editor: proposed nodes shown, marked; rejected ones left out.
    Editor,
    /// A reader of the published view: neither.
    Published,
}

/// One KB's id (its declared identity, as the resolver names it), its type
/// and the nodes the reader may read.
pub struct KbNodes<'a> {
    pub kb: &'a str,
    pub ty: &'a KbType,
    pub nodes: &'a [Node],
}

/// Why no model is derived: a declaration error (D16), said as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapRefusal {
    /// The type has no `:MAP:`, or is tied, not in a map.
    NotAMap { ty: String, why: String },
    /// `:MAP_FACET:` is missing or names no ordered vocabulary.
    Facet { ty: String, why: String },
    /// A floor value has no `:ORDER:`.
    FloorOrder { value: String },
}

impl std::fmt::Display for MapRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapRefusal::NotAMap { ty, why } | MapRefusal::Facet { ty, why } => {
                write!(f, "{ty}: no map view: {why}")
            }
            MapRefusal::FloorOrder { value } => write!(f, "floor {value} has no :ORDER:"),
        }
    }
}

/// Something left out of the model, and why (a tied KB that does not tie
/// in, a kind whose floor value resolves to nothing). The model is still
/// derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapNote {
    pub subject: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FloorModel {
    pub schema: &'static str,
    pub kb: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub facet: String,
    pub floors: Vec<Floor>,
    pub nodes: Vec<MapNode>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub anchors: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ModelLink>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tied: Vec<TiedGroup>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tie_links: Vec<TieLink>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub covered_by: BTreeMap<String, Vec<Coverer>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub crossing: Vec<Crossing>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overlays: Vec<Overlay>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unanchored: Vec<Unanchored>,
    /// Ties whose target resolves to more than one place: left out, and
    /// reported here (D10's no-pick rule). Absent when there are none, so
    /// a model without one reads as `floor_model/1` always has.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ambiguous: Vec<AmbiguousTarget>,
    /// Each model node's port rows, in table order (Amendment 1, E3).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ports: BTreeMap<String, Vec<PortRow>>,
    /// One per connection the port tables state, whichever side states it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub port_links: Vec<PortLink>,
    /// Ports two tables disagree about: never drawn, never picked (D10).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub port_conflicts: Vec<PortConflict>,
    /// Runs of Us two or more items of one rack claim: none of them is drawn
    /// at a U (Amendment 2, E6).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub position_conflicts: Vec<PositionConflict>,
    /// Positions and heights that are not drawn, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub position_errors: Vec<PositionError>,
    /// Each stack's members (Amendment 3, E8).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub members: BTreeMap<String, Vec<String>>,
    /// Each node's slots, stated or from its model (E9).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, Vec<ModuleRow>>,
    /// The sources rows cite, with their evidence (E11).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, SourceInfo>,
    /// Each patch panel's uses, by panel (E10).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub panels: BTreeMap<String, Vec<PanelUse>>,
    /// Addresses two interfaces in one subnet hold (E12).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub address_conflicts: Vec<AddressConflict>,
    /// What the inventory's tables say that cannot stand (E7–E12).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inventory_errors: Vec<InventoryError>,
    pub some_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page {
    pub kb: String,
    pub node_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Floor {
    pub id: String,
    pub label: String,
    pub order: i64,
    pub page: Page,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub floor: String,
    pub facets: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub proposed: bool,
    /// Outside the organisation's own estate, from its kind's
    /// `:EXTERNAL: true` (a provider's datacentre, an employee's home holding
    /// a backup copy, the Internet): drawn apart from the stack, not on it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    pub page: Page,
    /// Where it sits in the rack it rests on (Amendment 2, E6).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    /// Its height, when its kind lays its contents out by U.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elevation: Option<Elevation>,
    /// Its lifecycle, from `:STATUS:` (E11; the contract's enum).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<&'static str>,
    /// `spare` or `template`, from `:STATUS:` (E11).
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub use_: Option<Use>,
    /// Declared but not observed, from `:STATUS: offline` (E11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<NodeState>,
    /// The source node its own `:SOURCE:` names, ported or not (E11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Region {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub floor: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ModelLink {
    pub from: String,
    pub to: String,
    pub rel: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TiedGroup {
    pub kb: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub group: String,
    pub covers: String,
    pub nodes: Vec<TiedNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TiedNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub facets: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub proposed: bool,
    pub page: Page,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct TieLink {
    pub src_kb: String,
    pub src: String,
    pub dst: String,
    pub rel: &'static str,
    pub origin: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Coverer {
    pub src_kb: String,
    pub src: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Crossing {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inverse: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overlay {
    pub name: String,
    pub kinds: Vec<String>,
    pub relations: Vec<String>,
}

/// A covering tie whose target is held in two or more KBs (`kbs`), or is an
/// anchor two or more nodes of one KB claim (`kbs` that one KB, `nodes` the
/// claimants). The tie is not drawn; nothing is picked.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AmbiguousTarget {
    pub src_kb: String,
    pub src: String,
    /// The target as written.
    pub target: String,
    pub kbs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Unanchored {
    pub node: String,
    pub host: String,
}

/// One edge as a node's text derives it, with the KB a `?kb=` qualifies
/// its target by.
struct NodeEdge {
    edge: TypedEdge,
    kb: Option<String>,
}

/// A node's edges: the body and continuation links, then the property ones,
/// exactly as the store derives and stores them.
fn node_edges(node: &Node) -> Vec<NodeEdge> {
    let rows = crate::CozoKbStore::derived_links_full(node)
        .into_iter()
        .chain(crate::CozoKbStore::derived_prop_links(node).edges);
    rows.map(|r| NodeEdge {
        kb: r
            .attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("kb"))
            .map(|(_, v)| v.clone()),
        edge: TypedEdge {
            src: node.id.clone(),
            dst: r.dst,
            rel: r.rel_type,
            origin: r.origin.to_string(),
        },
    })
    .collect()
}

/// Whether two relation names are one relation: D5.5's match key (`-` is
/// `_`), so a drawer key `:HOSTED_ON:` is the declared `hosted-on`.
fn same_rel(a: &str, b: &str) -> bool {
    crate::rel_match_key(a.trim()) == crate::rel_match_key(b.trim())
}

fn prop<'a>(ty: &'a KbType, key: &str) -> Option<&'a str> {
    ty.props
        .iter()
        .find(|p| p.key.eq_ignore_ascii_case(key))
        .map(|p| p.value.trim())
}

fn is_true(v: Option<&mae_kbtypes::Prop>) -> bool {
    v.is_some_and(|p| p.value.trim().eq_ignore_ascii_case("true"))
}

/// D15's lifecycle as the node carries it.
fn proposal(node: &Node) -> Option<String> {
    node.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("proposal"))
        .map(|(_, v)| v.trim().to_ascii_lowercase())
}

/// Whether `node` is in the model for `audience`, and marked proposed.
fn admitted(node: &Node, audience: Audience) -> Option<bool> {
    match (proposal(node).as_deref(), audience) {
        (Some("rejected"), _) => None,
        (Some("proposed"), Audience::Published) => None,
        (Some("proposed"), Audience::Editor) => Some(true),
        _ => Some(false),
    }
}

fn kind_of<'a>(ty: &'a KbType, node: &Node) -> Option<&'a Kind> {
    ty.kinds
        .iter()
        .find(|k| k.vocabulary.is_none() && key_matches(&k.decl.name, node.kind_str()))
}

fn page(kb: &str, id: &str) -> Page {
    Page {
        kb: kb.to_string(),
        node_id: id.to_string(),
    }
}

fn label(node: &Node) -> String {
    if node.title.trim().is_empty() {
        node.id.clone()
    } else {
        node.title.clone()
    }
}

/// The map facet and its floors, or why there is no map.
/// A vocabulary's values (D4): its type note's child headlines, then every
/// node of the KB that carries `:KIND: <vocabulary>` (a value outside the
/// type note), accepted ones only; the type note's own come first.
fn vocab_values(vocab: &Kind, nodes: &[Node]) -> Vec<VocabValue> {
    let mut values = vocab.values.clone();
    for n in nodes {
        let accepted = proposal(n).is_none_or(|p| p == "accepted");
        if !accepted
            || !key_matches(&vocab.decl.name, n.kind_str())
            || values.iter().any(|v| v.id == n.id)
        {
            continue;
        }
        let order = n
            .properties
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("order"))
            .and_then(|(_, v)| v.trim().parse::<i64>().ok());
        values.push(VocabValue {
            id: n.id.clone(),
            label: label(n),
            order,
            aliases: n.aliases.clone(),
            span: Default::default(),
        });
    }
    values
}

type Floors = (String, Vec<Floor>, Vec<VocabValue>);

fn floors(ty: &KbType, kb: &str, nodes: &[Node]) -> Result<Floors, MapRefusal> {
    let refuse = |why: &str| MapRefusal::NotAMap {
        ty: ty.id.clone(),
        why: why.to_string(),
    };
    match ty.map {
        Some(MapRole::In) => {}
        Some(MapRole::Tied) => return Err(refuse("a tied type is drawn beside a map, not as one")),
        None => {
            return Err(refuse(
                "no :MAP: declaration: a declaration error, never inferred from content (D16)",
            ))
        }
    }
    let facet_err = |why: &str| MapRefusal::Facet {
        ty: ty.id.clone(),
        why: why.to_string(),
    };
    let facet = prop(ty, "MAP_FACET").ok_or_else(|| facet_err("no :MAP_FACET:"))?;
    let vocab = ty
        .kinds
        .iter()
        .find(|k| k.vocabulary.is_some() && key_matches(&k.decl.name, facet))
        .filter(|k| k.ordered_facet)
        .ok_or_else(|| facet_err("the facet is not an ordered vocabulary of this type"))?;
    let values = vocab_values(vocab, nodes);
    let mut out = Vec::new();
    for v in &values {
        let order = v.order.ok_or_else(|| MapRefusal::FloorOrder {
            value: v.id.clone(),
        })?;
        out.push(Floor {
            id: v.id.clone(),
            label: v.label.clone(),
            order,
            page: page(kb, &v.id),
        });
    }
    out.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    Ok((facet.to_ascii_lowercase(), out, values))
}

/// The floor each floor kind's implied facet value resolves to.
fn floor_kinds<'a>(
    ty: &'a KbType,
    facet: &str,
    values: &[VocabValue],
    notes: &mut Vec<MapNote>,
) -> Vec<(&'a Kind, String)> {
    let mut out = Vec::new();
    for k in ty.kinds.iter().filter(|k| k.vocabulary.is_none()) {
        let Some((_, v)) = k.implied_facets.iter().find(|(f, _)| key_matches(f, facet)) else {
            continue;
        };
        match resolve_value(values, v) {
            ValueMatch::Value(value) => out.push((k, value.id.clone())),
            _ => notes.push(MapNote {
                subject: k.decl.name.clone(),
                why: format!("its floor {v:?} is no value of the facet"),
            }),
        }
    }
    out
}

/// Whether a kind declares its nodes outside the estate: `:EXTERNAL: true`,
/// any case. Any other value, or none, is not external: the flag is on the
/// kind so that no node of it can forget it.
fn external(kind: &Kind) -> bool {
    kind.decl
        .get("EXTERNAL")
        .is_some_and(|p| p.value.trim().eq_ignore_ascii_case("true"))
}

/// A `:GROUP_OF:` kind's count: its one `int` property, when 2 or more.
fn quantity(kind: &Kind, node: &Node) -> Option<i64> {
    kind.decl.get("GROUP_OF")?;
    let mut ints = kind.properties.iter().filter(|p| p.value == ValueType::Int);
    let key = ints.next()?;
    if ints.next().is_some() {
        return None;
    }
    node.properties
        .iter()
        .find(|(k, _)| key_matches(&key.key, k))
        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        .filter(|n| *n >= 2)
}

/// The resolver's answer for an edge of a node in `kb`.
fn resolve(r: &Resolver<'_>, kb: &str, e: &NodeEdge) -> Resolution {
    r.resolve(kb, &e.edge.dst, e.kb.as_deref())
}

/// Everything the map KB contributes, built before the tied KBs.
struct MapPart {
    nodes: Vec<MapNode>,
    regions: Vec<Region>,
    /// Model node id -> floor.
    floor_of: BTreeMap<String, String>,
    edges: Vec<NodeEdge>,
    /// Map-KB nodes this audience may not see (proposed for a published
    /// reader, rejected for anyone): never named, not even as a placement
    /// target.
    excluded: BTreeSet<String>,
    /// Every admitted region node, drawn or not: a placement target that
    /// is one places a node in it, never unanchored (E12).
    region_ids: BTreeSet<String>,
}

fn map_part(
    map: &KbNodes<'_>,
    kinds: &[(&Kind, String)],
    facet: &str,
    audience: Audience,
) -> MapPart {
    let mut part = MapPart {
        nodes: Vec::new(),
        regions: Vec::new(),
        floor_of: BTreeMap::new(),
        edges: Vec::new(),
        excluded: BTreeSet::new(),
        region_ids: BTreeSet::new(),
    };
    let mut region_nodes = Vec::new();
    for node in map.nodes {
        let Some(proposed) = admitted(node, audience) else {
            part.excluded.insert(node.id.clone());
            continue;
        };
        let Some(kind) = kind_of(map.ty, node) else {
            continue;
        };
        // Only a node in the model contributes edges (`some_hidden` counts
        // links from nodes in the model, D16).
        if kind.decl.get("REGION").is_some() {
            part.edges.extend(node_edges(node));
            region_nodes.push((node, kind));
            part.region_ids.insert(node.id.clone());
            continue;
        }
        let Some((_, floor)) = kinds.iter().find(|(k, _)| std::ptr::eq(*k, kind)) else {
            continue;
        };
        part.edges.extend(node_edges(node));
        part.floor_of.insert(node.id.clone(), floor.clone());
        part.nodes
            .push(map_node(map.kb, node, kind, facet, floor, proposed));
    }
    part.regions = regions(map.kb, &region_nodes, &part.floor_of);
    part.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    part
}

fn map_node(
    kb: &str,
    node: &Node,
    kind: &Kind,
    facet: &str,
    floor: &str,
    proposed: bool,
) -> MapNode {
    let mut facets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (f, v) in &kind.implied_facets {
        let f = f.to_ascii_lowercase();
        let v = if f == facet {
            floor.to_string()
        } else {
            v.clone()
        };
        facets.entry(f).or_default().push(v);
    }
    MapNode {
        id: node.id.clone(),
        kind: node.kind_str().to_string(),
        label: label(node),
        floor: floor.to_string(),
        facets,
        quantity: quantity(kind, node),
        proposed,
        external: external(kind),
        page: page(kb, &node.id),
        position: None,
        elevation: None,
        status: None,
        use_: None,
        state: None,
        source: None,
    }
}

/// Regions: a `:REGION: <relation>` node's members among model nodes, when
/// they are all on one floor (a region spanning floors is a defect, left out).
fn regions(kb: &str, nodes: &[(&Node, &Kind)], floor_of: &BTreeMap<String, String>) -> Vec<Region> {
    let mut out = Vec::new();
    for (node, kind) in nodes {
        let rel = kind
            .decl
            .get("REGION")
            .map(|p| p.value.trim())
            .unwrap_or("");
        let members: BTreeSet<String> = node_edges(node)
            .into_iter()
            .filter(|e| same_rel(&e.edge.rel, rel) && floor_of.contains_key(&e.edge.dst))
            // A member qualified to another KB is not this KB's node.
            .filter(|e| e.kb.as_deref().is_none_or(|k| k == kb))
            .map(|e| e.edge.dst)
            .collect();
        let floors: BTreeSet<&String> = members.iter().map(|m| &floor_of[m]).collect();
        if floors.len() != 1 {
            continue;
        }
        out.push(Region {
            id: node.id.clone(),
            kind: node.kind_str().to_string(),
            label: label(node),
            floor: floors.into_iter().next().unwrap().clone(),
            members: members.into_iter().collect(),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Derive `map`'s `floor_model/1` for `audience`, with the tied KBs the
/// reader may read, resolving through `resolver` (built under the reader's
/// access predicate).
pub fn floor_model(
    map: &KbNodes<'_>,
    tied: &[KbNodes<'_>],
    resolver: &Resolver<'_>,
    audience: Audience,
) -> Result<(FloorModel, Vec<MapNote>), MapRefusal> {
    let mut notes = Vec::new();
    let (facet, floors, values) = floors(map.ty, map.kb, map.nodes)?;
    let kinds = floor_kinds(map.ty, &facet, &values, &mut notes);
    let part = map_part(map, &kinds, &facet, audience);
    let mut model = FloorModel {
        schema: FLOOR_MODEL_SCHEMA,
        kb: map.kb.to_string(),
        ty: map.ty.id.clone(),
        facet: facet.clone(),
        floors,
        nodes: Vec::new(),
        anchors: BTreeMap::new(),
        regions: Vec::new(),
        links: Vec::new(),
        tied: Vec::new(),
        tie_links: Vec::new(),
        covered_by: BTreeMap::new(),
        crossing: crossing(map.ty),
        overlays: overlays(map.ty),
        unanchored: Vec::new(),
        ambiguous: Vec::new(),
        ports: BTreeMap::new(),
        port_links: Vec::new(),
        port_conflicts: Vec::new(),
        position_conflicts: Vec::new(),
        position_errors: Vec::new(),
        members: BTreeMap::new(),
        modules: BTreeMap::new(),
        sources: BTreeMap::new(),
        panels: BTreeMap::new(),
        address_conflicts: Vec::new(),
        inventory_errors: Vec::new(),
        some_hidden: false,
    };
    placement(map, &part, resolver, &mut model);
    model.links = links(map.ty, &part);
    let stacks = inventory::members(map, &part, &mut model.inventory_errors);
    model.members = stacks.members.clone();
    for (stack, ms) in &model.members {
        let a = model.anchors.entry(stack.clone()).or_default();
        a.extend(ms.iter().cloned());
        a.sort();
        a.dedup();
    }
    let node_sources = ports::derive(map, &part, resolver, &stacks, &mut model, &mut notes);
    for t in tied {
        match tied_group(map, t, &part, &facet, resolver, audience) {
            Ok((group, ties, hidden, ambiguous)) => {
                model.tied.push(group);
                model.tie_links.extend(ties);
                model.ambiguous.extend(ambiguous);
                model.some_hidden |= hidden;
            }
            Err(why) => notes.push(MapNote {
                subject: format!("{} ({})", t.ty.id, t.kb),
                why,
            }),
        }
    }
    model
        .tied
        .sort_by(|a, b| (&a.kb, &a.ty).cmp(&(&b.kb, &b.ty)));
    finish(&mut model, map, &part, resolver);
    model.regions = part.regions.clone();
    cluster::place(map, &part, &mut model);
    model.nodes = part.nodes;
    for n in &mut model.nodes {
        n.source = node_sources.get(&n.id).cloned();
    }
    elevation::derive(map, &part.floor_of, &mut model);
    status::derive(map, &mut model);
    model.inventory_errors.sort();
    model.inventory_errors.dedup();
    Ok((model, notes))
}

/// Anchors and unanchored parts from the `:PLACEMENT: true` relations.
fn placement(map: &KbNodes<'_>, part: &MapPart, r: &Resolver<'_>, model: &mut FloorModel) {
    let placing: Vec<&str> = map
        .ty
        .relations
        .iter()
        .filter(|rel| is_true(rel.decl.get("PLACEMENT")))
        .map(|rel| rel.decl.name.as_str())
        .collect();
    let mut unanchored = BTreeSet::new();
    for e in &part.edges {
        let placed = part.floor_of.contains_key(&e.edge.src)
            && placing.iter().any(|p| same_rel(p, &e.edge.rel));
        if !placed || part.excluded.contains(&e.edge.dst) {
            continue;
        }
        if part.floor_of.contains_key(&e.edge.dst) && e.kb.as_deref().is_none_or(|k| k == map.kb) {
            let a = model.anchors.entry(e.edge.src.clone()).or_default();
            if !a.contains(&e.edge.dst) {
                a.push(e.edge.dst.clone());
                a.sort();
            }
        } else if part.region_ids.contains(&e.edge.dst)
            && e.kb.as_deref().is_none_or(|k| k == map.kb)
        {
            // placed in a region: see `cluster`
        } else if resolve(r, map.kb, e) == Resolution::Unresolvable {
            model.some_hidden = true;
        } else {
            unanchored.insert(Unanchored {
                node: e.edge.src.clone(),
                host: e.edge.dst.clone(),
            });
        }
    }
    model.unanchored = unanchored.into_iter().collect();
}

/// Edges of a declared relation between two model nodes, one per fact,
/// named as the type declares the relation.
fn links(ty: &KbType, part: &MapPart) -> Vec<ModelLink> {
    let declared = |rel: &str| {
        ty.relations
            .iter()
            .find(|r| same_rel(&r.decl.name, rel))
            .map(|r| r.decl.name.clone())
    };
    let set: BTreeSet<ModelLink> = part
        .edges
        .iter()
        .filter(|e| e.kb.is_none())
        .filter(|e| {
            part.floor_of.contains_key(&e.edge.src) && part.floor_of.contains_key(&e.edge.dst)
        })
        .filter_map(|e| {
            Some(ModelLink {
                from: e.edge.src.clone(),
                to: e.edge.dst.clone(),
                rel: declared(&e.edge.rel)?,
            })
        })
        .collect();
    set.into_iter().collect()
}

fn crossing(ty: &KbType) -> Vec<Crossing> {
    let mut v: Vec<Crossing> = ty
        .relations
        .iter()
        .filter(|r| r.decl.get("CROSSES_FACET").is_some())
        .map(|r| Crossing {
            name: r.decl.name.clone(),
            inverse: r.inverse.clone(),
        })
        .collect();
    v.sort();
    v
}

fn overlays(ty: &KbType) -> Vec<Overlay> {
    let mut by: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for r in &ty.relations {
        let Some(name) = r.decl.get("OVERLAY") else {
            continue;
        };
        let e = by.entry(name.value.trim().to_string()).or_default();
        e.0.extend(r.domain.iter().cloned());
        e.1.insert(r.decl.name.clone());
    }
    by.into_iter()
        .map(|(name, (kinds, relations))| Overlay {
            name,
            kinds: kinds.into_iter().collect(),
            relations: relations.into_iter().collect(),
        })
        .collect()
}

/// A `:COVERS:`-style value as a path spec: a written `over …` as is, or a
/// relation list (`has-step, covers`) as a path that may take one hop per
/// relation listed.
fn cover_spec(value: &str, origins: &[String]) -> Result<PathSpec, String> {
    let text = if value.trim_start().to_ascii_lowercase().starts_with("over ") {
        value.to_string()
    } else {
        let n = value
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .count()
            .max(1);
        format!("over {value} depth {n}")
    };
    PathSpec::parse(&text)
        .map(|s| s.with_origins(origins.iter().cloned()))
        .map_err(|e| format!(":COVERS: {value:?}: {}", e.message))
}

/// `:COVERS_ORIGINS:`, the origins a covering path counts (all when absent).
fn cover_origins(ty: &KbType) -> Vec<String> {
    prop(ty, "COVERS_ORIGINS")
        .map(|v| {
            v.split([' ', ','])
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `t` ties into `map`'s type at its version.
fn ties_to(t: &KbType, map: &KbType) -> bool {
    t.ties_to
        .iter()
        .any(|p| p.name == map.id && Some(p.version) == map.version)
}

type TiedResult = Result<(TiedGroup, Vec<TieLink>, bool, Vec<AmbiguousTarget>), String>;

/// One tied KB's group, its tie links, and whether any of its edges hides
/// something; or why it does not tie in.
fn tied_group(
    map: &KbNodes<'_>,
    t: &KbNodes<'_>,
    part: &MapPart,
    facet: &str,
    r: &Resolver<'_>,
    audience: Audience,
) -> TiedResult {
    if t.ty.map != Some(MapRole::Tied) {
        return Err("not declared :MAP: tied".into());
    }
    if !ties_to(t.ty, map.ty) {
        return Err(format!("does not tie to {}", map.ty.id));
    }
    let group = prop(t.ty, "MAP_GROUP").ok_or("no :MAP_GROUP: (the view never infers it)")?;
    let covers = prop(t.ty, "COVERS").ok_or("no :COVERS:")?;
    let spec = cover_spec(covers, &cover_origins(t.ty))?;
    let mut edges = Vec::new();
    let mut members = Vec::new();
    for node in t.nodes {
        let Some(proposed) = admitted(node, audience) else {
            continue;
        };
        let ne = node_edges(node);
        if t.ty
            .kinds
            .iter()
            .any(|k| key_matches(&k.decl.name, node.kind_str()))
        {
            members.push((node, proposed));
        }
        edges.extend(ne);
    }
    // Every qualifier each edge was written with (an edge is one per
    // `(dst, rel, origin)`, so a second one comes from another origin).
    let mut quals: BTreeMap<TypedEdge, BTreeSet<Option<String>>> = BTreeMap::new();
    for e in &edges {
        quals
            .entry(e.edge.clone())
            .or_default()
            .insert(e.kb.clone());
    }
    let ix = EdgeIndex::new(edges.iter().map(|e| e.edge.clone()));
    // Only the group's own nodes are in the model.
    let member_ids: BTreeSet<&str> = members.iter().map(|(n, _)| n.id.as_str()).collect();
    let mut hidden = edges
        .iter()
        .filter(|e| member_ids.contains(e.edge.src.as_str()))
        .any(|e| resolve(r, t.kb, e) == Resolution::Unresolvable);
    let ctx = TieCtx {
        kb: t.kb,
        spec: &spec,
        last_rel: spec.rels.last().map(String::as_str).unwrap_or(""),
        ix: &ix,
        quals: &quals,
        members: &member_ids,
        map_kb: map.kb,
        part,
        r,
    };
    let (mut ties, mut ambiguous) = (BTreeSet::new(), Vec::new());
    let mut nodes = Vec::new();
    for (node, proposed) in members {
        let (mine, h) = ties_of(&ctx, node, &mut ambiguous);
        hidden |= h;
        let mut floors: BTreeSet<String> = BTreeSet::new();
        floors.extend(mine.iter().map(|l| part.floor_of[&l.dst].clone()));
        nodes.push(TiedNode {
            id: node.id.clone(),
            kind: node.kind_str().to_string(),
            label: label(node),
            facets: BTreeMap::from([(facet.to_string(), floors.into_iter().collect())]),
            proposed,
            page: page(t.kb, &node.id),
        });
        ties.extend(mine);
    }
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    let g = TiedGroup {
        kb: t.kb.to_string(),
        ty: t.ty.id.clone(),
        group: group.to_string(),
        covers: covers.to_string(),
        nodes,
    };
    Ok((g, ties.into_iter().collect(), hidden, ambiguous))
}

/// What walking one tied KB's covering paths needs.
struct TieCtx<'a> {
    kb: &'a str,
    spec: &'a PathSpec,
    /// The covering relation itself: the path's last listed relation, the
    /// only one a tie may end on (`has-step, covers` ends on `covers`).
    last_rel: &'a str,
    ix: &'a EdgeIndex,
    quals: &'a BTreeMap<TypedEdge, BTreeSet<Option<String>>>,
    members: &'a BTreeSet<&'a str>,
    map_kb: &'a str,
    part: &'a MapPart,
    r: &'a Resolver<'a>,
}

impl TieCtx<'_> {
    /// Whether every written form of `e` names another KB: a hop that may
    /// not be followed inside this one.
    fn foreign(&self, e: &TypedEdge) -> bool {
        self.quals.get(e).is_some_and(|qs| {
            qs.iter()
                .all(|q| q.as_deref().is_some_and(|k| k != self.kb))
        })
    }
}

/// The tie links from one tied node: every covering path that ends, on the
/// covering relation, at a map node, `via` the nodes between; and whether a
/// member's last hop resolves `unresolvable`.
/// A node's ties and whether any of its covering hops is hidden; the ties
/// whose target resolves to more than one place go to `ambiguous` (reported,
/// never drawn).
fn ties_of(
    c: &TieCtx<'_>,
    node: &Node,
    ambiguous: &mut Vec<AmbiguousTarget>,
) -> (Vec<TieLink>, bool) {
    let Ok(w) = walk(c.ix, c.spec, &node.id, Limits::default()) else {
        return (Vec::new(), false);
    };
    let mut out = Vec::new();
    let mut hidden = false;
    let amb = |kbs: Vec<String>, nodes: Vec<String>| AmbiguousTarget {
        src_kb: c.kb.to_string(),
        src: node.id.clone(),
        target: String::new(),
        kbs,
        nodes,
    };
    for path in &w.paths {
        let (last, between) = path.split_last().expect("a path has an edge");
        if !same_rel(&last.rel, c.last_rel) || between.iter().any(|e| c.foreign(e)) {
            continue;
        }
        let via: Vec<String> = between.iter().map(|e| e.dst.clone()).collect();
        for q in c.quals.get(last).into_iter().flatten() {
            match c.r.resolve(c.kb, &last.dst, q.as_deref()) {
                Resolution::Resolved { kb, id, .. }
                    if kb == c.map_kb && c.part.floor_of.contains_key(&id) =>
                {
                    out.push(TieLink {
                        src_kb: c.kb.to_string(),
                        src: node.id.clone(),
                        dst: id,
                        rel: "covers",
                        origin: last.origin.clone(),
                        via: via.clone(),
                    })
                }
                Resolution::Unresolvable => hidden |= c.members.contains(last.src.as_str()),
                Resolution::Ambiguous { kbs } => ambiguous.push(AmbiguousTarget {
                    target: last.dst.clone(),
                    ..amb(kbs, Vec::new())
                }),
                Resolution::AmbiguousAnchor { kb, nodes } => ambiguous.push(AmbiguousTarget {
                    target: last.dst.clone(),
                    ..amb(vec![kb], nodes)
                }),
                Resolution::Resolved { .. } | Resolution::Dangling => {}
            }
        }
    }
    (out, hidden)
}

/// The reverse index, and `some_hidden` from every edge of a map node.
fn finish(model: &mut FloorModel, map: &KbNodes<'_>, part: &MapPart, r: &Resolver<'_>) {
    model.tie_links.sort();
    model.tie_links.dedup();
    model.ambiguous.sort();
    model.ambiguous.dedup();
    for l in &model.tie_links {
        let c = Coverer {
            src_kb: l.src_kb.clone(),
            src: l.src.clone(),
        };
        let v = model.covered_by.entry(l.dst.clone()).or_default();
        if !v.contains(&c) {
            v.push(c);
            v.sort();
        }
    }
    model.some_hidden |= part
        .edges
        .iter()
        .filter(|e| !(part.floor_of.contains_key(&e.edge.dst) && e.kb.is_none()))
        .any(|e| resolve(r, map.kb, e) == Resolution::Unresolvable);
}

#[cfg(test)]
#[path = "floor_model_tests.rs"]
mod tests;
