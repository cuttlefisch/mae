//! Stacks, hardware models, modules and the inventory's checks (ADR-121
//! Amendment 3, E8 and E9). Every name is declared by the type, never
//! assumed (D16):
//!
//! - **A stack** is a node of a kind declaring `:MEMBERS: <relation>`. Its
//!   members are the model nodes that relation names from the stack, or
//!   that its `:INVERSE:` names from the member. A node claimed by two
//!   stacks is in neither, and is named (`member-of-two-stacks`).
//! - **A hardware model** is a node whose kind has `:PORTS:` (and may have
//!   `:MODULES:`) but no floor. A node names its model through a relation
//!   declared `:TEMPLATE: true`; naming two is `two-models`, and neither is
//!   used. The model's rows a node does not state are added, marked
//!   `from: "model"`; a row on a slot the node states `empty` is not. A row
//!   the node states keeps every cell it states and takes the rest (type,
//!   module, combo, text cells, and on a stack its member) from the model's
//!   row of that name. Peers and link-typed cells are never taken from a
//!   model; a model's row cites the model's source, not the node's.
//! - **A stack's members' models** fill the stack's one table: `{member}` in
//!   a model's port, slot and text cells becomes the member's
//!   `:STACK_POSITION:`, and each row's `member` is that member. A member's
//!   model fills its stack's table, never the member's own. A member with
//!   no position (`no-stack-position`), or one another member already holds
//!   (`stack-position-taken`), adds nothing; a stated row naming another
//!   member than its position gives is `member-mismatch`. A model whose
//!   names hold `{member}` fills a node outside a stack only at the node's
//!   own `:STACK_POSITION:` (a standalone unit of a stackable model); with
//!   none it gets no rows (`model-needs-stack`), never a guessed position. A
//!   node two stacks claim gets no rows at all. A member's model whose names
//!   do not hold `{member}` would collide with its fellow members'
//!   (`model-names-no-member`).
//! - **What a stated row takes from its model** is named: `filled` lists
//!   the columns, and `model_source` is the model's source, so the
//!   datasheet a cell came from stays cited beside the row's own source.
//! - **Modules** are a node's `:MODULES:` record table: `slot` (required),
//!   `type`, `state` (`fitted` | `empty` | `unknown`), `serial`, `parent`.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::ports::{read_table, Cells, PortAttr, PortRow, Table};
use super::{is_true, kind_of, node_edges, same_rel, KbNodes, MapNote, MapPart};
use crate::types::record_table::record_table;
use crate::Node;

/// Something the inventory's tables say that cannot stand: named, never
/// guessed around.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct InventoryError {
    pub node: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    pub reason: &'static str,
    /// The value as written, where one is at fault.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl InventoryError {
    pub fn new(node: &str, port: Option<&str>, reason: &'static str, value: Option<&str>) -> Self {
        InventoryError {
            node: node.to_string(),
            port: port.map(str::to_string),
            reason,
            value: value.map(str::to_string),
        }
    }
}

/// Whether a slot holds a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleState {
    Fitted,
    Empty,
    Unknown,
}

/// One row of a node's `modules` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleRow {
    pub slot: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<ModuleState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<&'static str>,
}

/// A hardware model's rows.
pub(super) struct Template {
    ports: Table,
    modules: Vec<ModuleRow>,
    /// Whether its names hold `{member}`: then it fills only a stack.
    staged: bool,
}

fn prop<'n>(node: &'n Node, key: &str) -> Option<&'n str> {
    node.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
}

/// A node's `:MODULES:` table, or none when its kind declares none.
fn module_rows(
    node: &Node,
    map: &KbNodes<'_>,
    errors: &mut Vec<InventoryError>,
    notes: &mut Vec<MapNote>,
) -> Option<Vec<ModuleRow>> {
    let name = kind_of(map.ty, node)?
        .decl
        .get("MODULES")?
        .value
        .trim()
        .to_string();
    let table = match record_table(&node.body, &name) {
        Ok(t) => t?,
        Err(e) => {
            notes.push(MapNote {
                subject: node.id.clone(),
                why: format!("its modules are not read: {e}"),
            });
            return None;
        }
    };
    let mut out = Vec::new();
    for row in &table.rows {
        let Some(slot) = row.text("slot") else {
            continue;
        };
        let text = |c: &str| row.text(c).map(|s| s.trim().to_string());
        let state = row
            .text("state")
            .map(|s| match s.trim().to_ascii_lowercase().as_str() {
                "fitted" => Some(ModuleState::Fitted),
                "empty" => Some(ModuleState::Empty),
                "unknown" => Some(ModuleState::Unknown),
                _ => None,
            });
        if let Some(None) = state {
            errors.push(InventoryError::new(
                &node.id,
                None,
                "unknown-module-state",
                row.text("state"),
            ));
        }
        out.push(ModuleRow {
            slot: slot.trim().to_string(),
            ty: text("type"),
            state: state.flatten(),
            serial: text("serial"),
            parent: text("parent"),
            from: None,
        });
    }
    Some(out)
}

/// Every model node's stated modules, by node.
pub(super) fn modules(
    map: &KbNodes<'_>,
    part: &MapPart,
    errors: &mut Vec<InventoryError>,
    notes: &mut Vec<MapNote>,
) -> BTreeMap<String, Vec<ModuleRow>> {
    let mut out = BTreeMap::new();
    for node in map
        .nodes
        .iter()
        .filter(|n| part.floor_of.contains_key(&n.id))
    {
        if let Some(m) = module_rows(node, map, errors, notes) {
            out.entry(node.id.clone()).or_insert(m);
        }
    }
    out
}

/// Every hardware model: an admitted node off the floors whose kind has
/// `:PORTS:` or `:MODULES:`.
pub(super) fn templates(
    map: &KbNodes<'_>,
    part: &MapPart,
    cells: &mut Cells<'_>,
    notes: &mut Vec<MapNote>,
) -> BTreeMap<String, Template> {
    let mut out = BTreeMap::new();
    for node in map.nodes {
        if part.floor_of.contains_key(&node.id)
            || part.excluded.contains(&node.id)
            || out.contains_key(&node.id)
        {
            continue;
        }
        let mut errors = Vec::new();
        let modules = module_rows(node, map, &mut errors, notes);
        let ports = read_table(node, map.ty, cells, notes);
        cells.errors.extend(errors);
        if ports.is_none() && modules.is_none() {
            continue;
        }
        let mut ports = ports.unwrap_or_else(Table::empty);
        for r in &mut ports.rows {
            r.peer.clear();
            r.peer_port = None;
            r.member = None;
            r.attrs.retain(|_, a| matches!(a, PortAttr::Text(_)));
            if r.source.is_none() {
                r.source = ports.source.clone();
            }
        }
        ports.source = None;
        let modules = modules.unwrap_or_default();
        let held = |t: &str| t.contains("{member}");
        let staged = ports.rows.iter().any(|r| {
            held(&r.port)
                || r.module.as_deref().is_some_and(held)
                || r.combo.as_deref().is_some_and(held)
                || r.attrs
                    .values()
                    .any(|a| matches!(a, PortAttr::Text(t) if held(t)))
        }) || modules
            .iter()
            .any(|m| held(&m.slot) || m.parent.as_deref().is_some_and(held));
        out.insert(
            node.id.clone(),
            Template {
                ports,
                modules,
                staged,
            },
        );
    }
    out
}

/// The model a node names through a `:TEMPLATE: true` relation; two is an
/// error and neither is used.
fn model_of<'t>(
    node: &Node,
    map: &KbNodes<'_>,
    templates: &'t BTreeMap<String, Template>,
    errors: &mut Vec<InventoryError>,
) -> Option<(&'t str, &'t Template)> {
    let rels: Vec<&str> = map
        .ty
        .relations
        .iter()
        .filter(|r| is_true(r.decl.get("TEMPLATE")))
        .map(|r| r.decl.name.as_str())
        .collect();
    let named: BTreeSet<String> = node_edges(node)
        .into_iter()
        .filter(|e| e.kb.as_deref().is_none_or(|k| k == map.kb))
        .filter(|e| rels.iter().any(|r| same_rel(r, &e.edge.rel)))
        .map(|e| e.edge.dst)
        .collect();
    if named.len() > 1 {
        errors.push(InventoryError::new(&node.id, None, "two-models", None));
        return None;
    }
    templates
        .get_key_value(named.iter().next()?)
        .map(|(k, t)| (k.as_str(), t))
}

/// What one expansion renames and marks.
struct Fill<'a> {
    member: Option<&'a str>,
    position: Option<&'a str>,
}

impl Fill<'_> {
    fn name(&self, s: &str) -> String {
        match self.position {
            Some(p) => s.replace("{member}", p),
            None => s.to_string(),
        }
    }

    /// A model's text cell (`lag`, `parent`, …), renamed like its port.
    fn attr(&self, a: &PortAttr) -> PortAttr {
        match a {
            PortAttr::Text(t) => PortAttr::Text(self.name(t)),
            other => other.clone(),
        }
    }
}

/// Complete a stated row from its model's row `r`: each cell the row leaves
/// blank is taken, and named in `filled`, with the model's source as
/// `model_source`. `ty` is the row's blank stated type and the model's.
fn complete(
    row: &mut PortRow,
    r: &PortRow,
    f: &Fill<'_>,
    module: Option<String>,
    combo: Option<String>,
    ty: Option<(&mut Option<String>, &Option<String>)>,
) {
    let mut filled: BTreeSet<String> = BTreeSet::new();
    if row.module.is_none() && module.is_some() {
        row.module = module;
        filled.insert("module".into());
    }
    if row.combo.is_none() && combo.is_some() {
        row.combo = combo;
        filled.insert("combo".into());
    }
    for (k, v) in &r.attrs {
        if !row.attrs.contains_key(k) {
            row.attrs.insert(k.clone(), f.attr(v));
            filled.insert(k.clone());
        }
    }
    if let Some((own, model)) = ty {
        if model.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            filled.insert("type".into());
        }
        own.clone_from(model);
    }
    if !filled.is_empty() {
        row.filled = filled.into_iter().collect();
        row.model_source.clone_from(&r.source);
    }
}

/// Add the rows of `tpl` that `table` and `mods` do not state, and complete
/// the ones they do.
fn fill(
    tpl: &Template,
    f: &Fill<'_>,
    node: &str,
    table: &mut Table,
    mods: &mut Vec<ModuleRow>,
    errors: &mut Vec<InventoryError>,
) {
    let empty: BTreeSet<String> = mods
        .iter()
        .filter(|m| m.state == Some(ModuleState::Empty))
        .map(|m| m.slot.clone())
        .collect();
    let mut stated: BTreeMap<String, usize> = BTreeMap::new();
    for (i, r) in table.rows.iter().enumerate() {
        stated.entry(r.port.clone()).or_insert(i);
    }
    for (r, s) in tpl.ports.rows.iter().zip(&tpl.ports.stated) {
        let port = f.name(&r.port);
        let module = r.module.as_deref().map(|m| f.name(m));
        let combo = r.combo.as_deref().map(|c| f.name(c));
        if let Some(&i) = stated.get(&port) {
            let row = &mut table.rows[i];
            if let (Some(m), Some(want)) = (&row.member, f.member) {
                if m != want {
                    errors.push(InventoryError::new(
                        node,
                        Some(&port),
                        "member-mismatch",
                        Some(m),
                    ));
                }
            }
            row.member = row.member.take().or(f.member.map(str::to_string));
            let own = &mut table.stated[i];
            let own = own
                .as_deref()
                .is_none_or(|t| t.trim().is_empty())
                .then_some(own);
            complete(row, r, f, module, combo, own.map(|o| (o, s)));
            continue;
        }
        if module.as_ref().is_some_and(|m| empty.contains(m)) {
            continue;
        }
        let mut row = PortRow {
            port,
            module,
            combo,
            ..r.clone()
        };
        row.attrs = r
            .attrs
            .iter()
            .map(|(k, v)| (k.clone(), f.attr(v)))
            .collect();
        row.member = f.member.map(str::to_string);
        row.from = Some("model");
        table.rows.push(row);
        table.stated.push(s.clone());
    }
    let slots: BTreeSet<String> = mods.iter().map(|m| m.slot.clone()).collect();
    for m in &tpl.modules {
        let slot = f.name(&m.slot);
        if !slots.contains(&slot) {
            mods.push(ModuleRow {
                slot,
                parent: m.parent.as_deref().map(|p| f.name(p)),
                from: Some("model"),
                ..m.clone()
            });
        }
    }
}

/// The fills a stack's members' models give its table: each member's model
/// at the member's own position, once per position.
fn member_jobs<'a>(
    ms: &'a [String],
    by_id: &BTreeMap<&str, &'a Node>,
    map: &KbNodes<'_>,
    templates: &'a BTreeMap<String, Template>,
    errors: &mut Vec<InventoryError>,
) -> Vec<(&'a Template, Fill<'a>)> {
    let mut jobs = Vec::new();
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    for m in ms {
        let Some(mn) = by_id.get(m.as_str()) else {
            continue;
        };
        let Some((id, tpl)) = model_of(mn, map, templates, errors) else {
            continue;
        };
        if !tpl.staged {
            errors.push(InventoryError::new(
                m,
                None,
                "model-names-no-member",
                Some(id),
            ));
            continue;
        }
        let Some(position) = prop(mn, "STACK_POSITION") else {
            errors.push(InventoryError::new(m, None, "no-stack-position", None));
            continue;
        };
        if !taken.insert(position) {
            errors.push(InventoryError::new(
                m,
                None,
                "stack-position-taken",
                Some(position),
            ));
            continue;
        }
        jobs.push((
            tpl,
            Fill {
                member: Some(m),
                position: Some(position),
            },
        ));
    }
    jobs
}

/// Fill every model node's table and modules from its model, or a stack's
/// from its members' models.
pub(super) fn expand(
    map: &KbNodes<'_>,
    part: &MapPart,
    stacks: &Stacks,
    templates: &BTreeMap<String, Template>,
    tables: &mut BTreeMap<String, Table>,
    modules: &mut BTreeMap<String, Vec<ModuleRow>>,
    errors: &mut Vec<InventoryError>,
) {
    let by_id: BTreeMap<&str, &Node> = map.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    // A member's model fills its stack's table, never its own.
    let in_stack: BTreeSet<&str> = stacks
        .members
        .values()
        .flatten()
        .map(String::as_str)
        .collect();
    for node in map
        .nodes
        .iter()
        .filter(|n| part.floor_of.contains_key(&n.id))
    {
        let mut jobs: Vec<(&Template, Fill<'_>)> = Vec::new();
        if let Some(ms) = stacks.members.get(&node.id) {
            jobs = member_jobs(ms, &by_id, map, templates, errors);
        } else if in_stack.contains(node.id.as_str()) || stacks.contested.contains(&node.id) {
            continue;
        } else if let Some((id, tpl)) = model_of(node, map, templates, errors) {
            // A standalone unit of a stackable model names its own position;
            // none is never guessed (D16).
            let position = prop(node, "STACK_POSITION").filter(|_| tpl.staged);
            if tpl.staged && position.is_none() {
                errors.push(InventoryError::new(
                    &node.id,
                    None,
                    "model-needs-stack",
                    Some(id),
                ));
                continue;
            }
            jobs.push((
                tpl,
                Fill {
                    member: None,
                    position,
                },
            ));
        }
        if jobs.is_empty() {
            continue;
        }
        let table = tables.entry(node.id.clone()).or_insert_with(Table::empty);
        let mods = modules.entry(node.id.clone()).or_default();
        for (tpl, f) in jobs {
            fill(tpl, &f, &node.id, table, mods, errors);
        }
    }
}

/// Each stack's members, in id order, and the nodes two stacks claim.
#[derive(Debug, Default)]
pub(super) struct Stacks {
    pub(super) members: BTreeMap<String, Vec<String>>,
    /// In neither stack, and given no rows of their own (`member-of-two-stacks`).
    pub(super) contested: BTreeSet<String>,
}

/// Each stack's members, and the nodes claimed by two stacks.
pub(super) fn members(
    map: &KbNodes<'_>,
    part: &MapPart,
    errors: &mut Vec<InventoryError>,
) -> Stacks {
    let mut claims: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in map
        .nodes
        .iter()
        .filter(|n| part.floor_of.contains_key(&n.id))
    {
        let Some(rel) = kind_of(map.ty, node).and_then(|k| k.decl.get("MEMBERS")) else {
            continue;
        };
        let rel = rel.value.trim();
        let inverse = map
            .ty
            .relations
            .iter()
            .find(|r| same_rel(&r.decl.name, rel))
            .and_then(|r| r.inverse.clone());
        let here = |kb: &Option<String>| kb.as_deref().is_none_or(|k| k == map.kb);
        let forward = node_edges(node)
            .into_iter()
            .filter(|e| here(&e.kb) && same_rel(&e.edge.rel, rel))
            .map(|e| e.edge.dst);
        let backward = part
            .edges
            .iter()
            .filter(|e| here(&e.kb) && e.edge.dst == node.id)
            .filter(|e| inverse.as_deref().is_some_and(|i| same_rel(i, &e.edge.rel)))
            .map(|e| e.edge.src.clone());
        for m in forward.chain(backward) {
            if part.floor_of.contains_key(&m) && m != node.id {
                claims.entry(m).or_default().insert(node.id.clone());
            }
        }
    }
    let mut out = Stacks::default();
    for (m, stacks) in claims {
        if stacks.len() > 1 {
            errors.push(InventoryError::new(&m, None, "member-of-two-stacks", None));
            out.contested.insert(m);
            continue;
        }
        out.members
            .entry(stacks.into_iter().next().unwrap())
            .or_default()
            .push(m);
    }
    out
}

/// The row checks E7–E9 declare.
pub(super) fn check(
    tables: &BTreeMap<String, Table>,
    modules: &BTreeMap<String, Vec<ModuleRow>>,
    members: &BTreeMap<String, Vec<String>>,
    errors: &mut Vec<InventoryError>,
) {
    use super::iface::IfType;
    for (node, t) in tables {
        let names: BTreeSet<&str> = t.rows.iter().map(|r| r.port.as_str()).collect();
        let slots: BTreeSet<&str> = modules.get(node).map_or(BTreeSet::new(), |m| {
            m.iter().map(|m| m.slot.as_str()).collect()
        });
        let mine = members.get(node);
        for r in &t.rows {
            let mut err = |reason, value: Option<&str>| {
                errors.push(InventoryError::new(node, Some(&r.port), reason, value))
            };
            if let Some(m) = &r.member {
                if !mine.is_some_and(|ms| ms.contains(m)) {
                    err("member-not-in-stack", Some(m));
                }
                if r.ty.is_some_and(|t| !t.carries_cable()) {
                    err("member-on-logical", None);
                }
            }
            if let Some(s) = r.module.as_deref().filter(|s| !slots.contains(s)) {
                err("module-dangling", Some(s));
            }
            if let Some(c) = r.combo.as_deref().filter(|c| !names.contains(c)) {
                err("combo-dangling", Some(c));
            }
            if !r.peer.is_empty() {
                match r.ty {
                    Some(IfType::Lag) => err("peer-on-lag", None),
                    Some(IfType::Svi) => err("peer-on-svi", None),
                    _ => {}
                }
            }
        }
    }
}
