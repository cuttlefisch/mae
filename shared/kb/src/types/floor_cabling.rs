//! Patch panels and cable labels (ADR-121 Amendment 3, E10).
//!
//! A connection stays written end to end, as whoever patched it knows it.
//! A row's `patch` may link to the panel's node, with `patch_port` its
//! position; a `patch` written as text stays text. The model derives each
//! panel's uses from the connections that name it, the reverse of tracing a
//! path through the panel: one fact still states one connection.
//!
//! - **A shared position:** two connections through one `(panel,
//!   patch_port)`. That is a port conflict at the panel's position
//!   (`patch-port-shared`) listing both, neither drawn: nothing is picked.
//! - **A shared cable label:** the rows naming one `cable` must be the ends
//!   of one connection. When no connection has them all, each is named
//!   (`cable-shared`).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::inventory::InventoryError;
use super::ports::{PortEnd, PortLink, PortRow, Tables};

/// One connection through a panel, at a position when one is stated.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PanelUse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch_port: Option<String>,
    pub a: PortEnd,
    pub b: PortEnd,
}

/// What E10 finds in the links.
pub(super) struct Cabling {
    /// Each panel's uses, in position order.
    pub panels: BTreeMap<String, Vec<PanelUse>>,
    /// Each position two or more connections pass through (the panel and
    /// its position as an end), with those links' indexes.
    pub shared: BTreeMap<PortEnd, BTreeSet<usize>>,
}

fn end(node: &str, port: &str) -> PortEnd {
    PortEnd {
        node: node.to_string(),
        port: Some(port.to_string()),
    }
}

/// Each row by its end; a name stated twice in one table is no one row.
fn rows(t: &Tables) -> BTreeMap<PortEnd, Option<&PortRow>> {
    let mut out: BTreeMap<PortEnd, Option<&PortRow>> = BTreeMap::new();
    for (node, rows) in t {
        for r in rows {
            out.entry(end(node, &r.port))
                .and_modify(|x| *x = None)
                .or_insert(Some(r));
        }
    }
    out
}

/// Panel uses and shared positions over `links`, and a `cable-shared`
/// error for each row of a label no one link has all of.
pub(super) fn cabling(t: &Tables, links: &[PortLink], errors: &mut Vec<InventoryError>) -> Cabling {
    let rows = rows(t);
    let mut panels: BTreeMap<String, BTreeSet<PanelUse>> = BTreeMap::new();
    let mut through: BTreeMap<PortEnd, BTreeSet<usize>> = BTreeMap::new();
    let mut at: BTreeMap<&PortEnd, BTreeSet<usize>> = BTreeMap::new();
    for (i, l) in links.iter().enumerate() {
        let mut positions: BTreeSet<(&str, Option<&str>)> = BTreeSet::new();
        for e in [&l.a, &l.b] {
            at.entry(e).or_default().insert(i);
            if let Some(Some(r)) = rows.get(e) {
                if let Some(p) = &r.panel {
                    positions.insert((p.as_str(), r.patch_port.as_deref()));
                }
            }
        }
        for (panel, pp) in positions {
            panels
                .entry(panel.to_string())
                .or_default()
                .insert(PanelUse {
                    patch_port: pp.map(str::to_string),
                    a: l.a.clone(),
                    b: l.b.clone(),
                });
            if let Some(pp) = pp {
                through.entry(end(panel, pp)).or_default().insert(i);
            }
        }
    }
    let mut labels: BTreeMap<&str, Vec<(&PortEnd, BTreeSet<usize>)>> = BTreeMap::new();
    for (e, r) in &rows {
        if let Some(label) = r.and_then(|r| r.cable.as_deref()) {
            let mine = at.get(e).cloned().unwrap_or_default();
            labels.entry(label).or_default().push((e, mine));
        }
    }
    for (label, ends) in labels.into_iter().filter(|(_, e)| e.len() > 1) {
        let mut common = ends[0].1.clone();
        for (_, mine) in &ends[1..] {
            common.retain(|i| mine.contains(i));
        }
        if common.is_empty() {
            for (e, _) in ends {
                errors.push(InventoryError::new(
                    &e.node,
                    e.port.as_deref(),
                    "cable-shared",
                    Some(label),
                ));
            }
        }
    }
    Cabling {
        panels: panels
            .into_iter()
            .map(|(p, uses)| (p, uses.into_iter().collect()))
            .collect(),
        shared: through.into_iter().filter(|(_, ls)| ls.len() > 1).collect(),
    }
}

#[cfg(test)]
#[path = "floor_cabling_tests.rs"]
mod tests;
