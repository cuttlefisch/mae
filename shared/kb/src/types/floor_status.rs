//! Status and provenance (ADR-121 Amendment 3, E11).
//!
//! Only in a map type that declares `:INVENTORY_STATUS: <property>` (D16:
//! another type's `status` may be a vocabulary of its own, resolved by its
//! own rules), a node states one value of that property, and the model
//! splits it into the fields
//! `floor_model/1` already has, so a reader that predates E11 keeps working:
//! lifecycle values go to the node's `status` (whose enum the view's parse
//! holds to), `spare` and `template` to a new `use`, and `offline` (on
//! record, not running) to the existing `state` as declared, not observed.
//!
//! A source node states its `:EVIDENCE:`: how sure the facts it backs are.
//! Provisional is evidence, never a status.

use serde::Serialize;

/// Where a node is in its life (the contract's existing enum).
pub const LIFECYCLE: [&str; 5] = ["planned", "transitional", "active", "retiring", "retired"];

/// What a node in service is for, when it is not ordinary use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    Spare,
    Template,
}

/// Where each source of truth places a node (the contract's `state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct NodeState {
    pub declared: bool,
    pub observed: bool,
}

/// One `:STATUS:` value, split into the model's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub status: Option<&'static str>,
    pub use_: Option<Use>,
    pub state: Option<NodeState>,
}

/// The fields `:STATUS: v` sets, or `None` when `v` is no value of the
/// vocabulary.
pub fn node_status(v: &str) -> Option<Status> {
    let v = v.trim().to_ascii_lowercase();
    let mut s = Status::default();
    match v.as_str() {
        "decommissioned" => s.status = Some("retired"),
        "spare" => s.use_ = Some(Use::Spare),
        "template" => s.use_ = Some(Use::Template),
        "offline" => {
            s.state = Some(NodeState {
                declared: true,
                observed: false,
            })
        }
        _ => s.status = Some(*LIFECYCLE.iter().find(|l| **l == v)?),
    }
    Some(s)
}

/// A port row's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RowStatus {
    Active,
    Planned,
    Disabled,
    /// Connected to something not recorded.
    InUse,
}

impl RowStatus {
    pub fn parse(v: &str) -> Option<RowStatus> {
        match v.trim().to_ascii_lowercase().as_str() {
            "active" => Some(RowStatus::Active),
            "planned" => Some(RowStatus::Planned),
            "disabled" => Some(RowStatus::Disabled),
            "in-use" => Some(RowStatus::InUse),
            _ => None,
        }
    }
}

/// How sure the facts a source backs are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Evidence {
    /// Read from the device.
    Live,
    Datasheet,
    /// A note or a cabling sheet.
    Record,
    /// Known to be in flux.
    Provisional,
}

impl Evidence {
    pub fn parse(v: &str) -> Option<Evidence> {
        match v.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Evidence::Live),
            "datasheet" => Some(Evidence::Datasheet),
            "record" => Some(Evidence::Record),
            "provisional" => Some(Evidence::Provisional),
            _ => None,
        }
    }
}

/// A source a row cites: its title, its evidence and its page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceInfo {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
    pub page: super::Page,
}

fn prop<'n>(node: &'n crate::Node, key: &str) -> Option<&'n str> {
    node.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
}

/// Each model node's status, when the type declares which property holds
/// it, and the sources the rows cite.
pub(super) fn derive(map: &super::KbNodes<'_>, model: &mut super::FloorModel) {
    let by_id: std::collections::BTreeMap<&str, &crate::Node> =
        map.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut errors = Vec::new();
    let key = super::prop(map.ty, "INVENTORY_STATUS");
    for n in &mut model.nodes {
        let Some(v) = key.and_then(|k| by_id.get(n.id.as_str()).and_then(|x| prop(x, k))) else {
            continue;
        };
        match node_status(v) {
            Some(s) => {
                n.status = s.status;
                n.use_ = s.use_;
                n.state = s.state;
            }
            None => errors.push(super::InventoryError::new(
                &n.id,
                None,
                "unknown-status",
                Some(v),
            )),
        }
    }
    let rows = model.ports.values().flatten();
    let cited: std::collections::BTreeSet<&String> = rows
        .flat_map(|r| [r.source.as_ref(), r.model_source.as_ref()])
        .chain(model.nodes.iter().map(|n| n.source.as_ref()))
        .flatten()
        .collect();
    for id in cited {
        let Some(node) = by_id.get(id.as_str()) else {
            continue;
        };
        let evidence = prop(node, "EVIDENCE").and_then(|v| {
            let e = Evidence::parse(v);
            if e.is_none() {
                errors.push(super::InventoryError::new(
                    id,
                    None,
                    "unknown-evidence",
                    Some(v),
                ));
            }
            e
        });
        let info = SourceInfo {
            label: super::label(node),
            evidence,
            page: super::page(map.kb, id),
        };
        model.sources.insert(id.clone(), info);
    }
    model.inventory_errors.extend(errors);
}

#[cfg(test)]
#[path = "floor_status_tests.rs"]
mod tests;
