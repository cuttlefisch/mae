//! Duplicate addresses (ADR-121 Amendment 3, E12).
//!
//! Addresses stay text on rows (`ip`), with the row's `subnet` link. One
//! address on rows of two different interfaces within one subnet is listed,
//! like a conflict: every row holding it, none picked. Rows of one node
//! joined by `lag` or `parent` are one interface (a bridge and its NIC, a
//! bond and its members), so an address they share is no duplicate. A row
//! naming no subnet is compared with nothing: its subnet is not known. An
//! `ip` cell may hold several addresses, split on commas and spaces; a
//! prefix length (`/24`) is not part of the address.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::ports::{PortAttr, PortEnd, PortRow, Tables};

/// One address held by more than one interface in a subnet.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AddressConflict {
    pub subnet: String,
    pub ip: String,
    /// Every row holding it, in order.
    pub rows: Vec<PortEnd>,
}

/// The addresses an `ip` cell holds, normalised.
fn addresses(cell: &str) -> impl Iterator<Item = String> + '_ {
    cell.split(|c: char| c == ',' || c.is_whitespace())
        .map(|a| a.split('/').next().unwrap_or("").trim())
        .filter(|a| !a.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Each row's interface: rows joined by `lag` or `parent` share one, named
/// by the smallest port in it.
fn interfaces(rows: &[PortRow]) -> BTreeMap<&str, &str> {
    let names: BTreeSet<&str> = rows.iter().map(|r| r.port.as_str()).collect();
    let mut up: BTreeMap<&str, &str> = names.iter().map(|n| (*n, *n)).collect();
    fn root<'a>(up: &BTreeMap<&'a str, &'a str>, mut n: &'a str) -> &'a str {
        while up[n] != n {
            n = up[n];
        }
        n
    }
    for r in rows {
        for col in ["lag", "parent"] {
            let Some(other) = r.text(col).map(str::trim).filter(|o| names.contains(o)) else {
                continue;
            };
            let (a, b) = (root(&up, &r.port), root(&up, other));
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            up.insert(hi, lo);
        }
    }
    names.iter().map(|n| (*n, root(&up, n))).collect()
}

/// Who holds one address: each interface (node, its root port), with its
/// rows.
type Holders<'a> = BTreeMap<(&'a str, &'a str), Vec<&'a str>>;

/// Every address two interfaces in one subnet hold.
pub(super) fn duplicates(t: &Tables) -> Vec<AddressConflict> {
    // (subnet, address) -> interface (node, root port) -> the rows
    let mut held: BTreeMap<(String, String), Holders<'_>> = BTreeMap::new();
    for (node, rows) in t {
        let iface = interfaces(rows);
        for r in rows {
            let (Some(ip), Some(PortAttr::Ids(subnets))) = (r.text("ip"), r.attrs.get("subnet"))
            else {
                continue;
            };
            for a in addresses(ip) {
                for s in subnets {
                    held.entry((s.clone(), a.clone()))
                        .or_default()
                        .entry((node.as_str(), iface[r.port.as_str()]))
                        .or_default()
                        .push(&r.port);
                }
            }
        }
    }
    held.into_iter()
        .filter(|(_, by)| by.len() > 1)
        .map(|((subnet, ip), by)| {
            let mut rows: Vec<PortEnd> = by
                .into_iter()
                .flat_map(|((node, _), ports)| {
                    ports.into_iter().map(move |p| PortEnd {
                        node: node.to_string(),
                        port: Some(p.to_string()),
                    })
                })
                .collect();
            rows.sort();
            rows.dedup();
            AddressConflict { subnet, ip, rows }
        })
        .collect()
}

#[cfg(test)]
#[path = "floor_address_tests.rs"]
mod tests;
