//! Interface types and link kinds (ADR-121 Amendment 3, E7).
//!
//! A port row's `type` is stated, or inferred only where the table leaves no
//! doubt. E1's `parent` means three things (a subinterface on its port, a
//! bridge over its NIC, a member of a hardware switch), and both of its ends
//! are ambiguous: a port carrying subinterfaces is physical, a switch group
//! named by its members is not. So a row with a `parent`, or named as one,
//! stays unspecified until its type is stated.
//!
//! A connection's `kind` follows from its ends: `physical` when both carry a
//! cable (physical, wireless, mgmt, console), `logical` when either is a
//! logical interface, else `unspecified`. A logical link is never drawn as a
//! cable.

use std::collections::BTreeSet;

use serde::Serialize;

/// A port row's interface type: a closed vocabulary, each with its IANA
/// ifType name (RFC 7224).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IfType {
    Physical,
    Lag,
    Vlan,
    Svi,
    Bridge,
    Tunnel,
    Wireless,
    /// No connector: a VM's NIC, or a device's internal port to its own
    /// hosted apps.
    Virtual,
    Console,
    Mgmt,
}

impl IfType {
    pub const ALL: [IfType; 10] = [
        IfType::Physical,
        IfType::Lag,
        IfType::Vlan,
        IfType::Svi,
        IfType::Bridge,
        IfType::Tunnel,
        IfType::Wireless,
        IfType::Virtual,
        IfType::Console,
        IfType::Mgmt,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IfType::Physical => "physical",
            IfType::Lag => "lag",
            IfType::Vlan => "vlan",
            IfType::Svi => "svi",
            IfType::Bridge => "bridge",
            IfType::Tunnel => "tunnel",
            IfType::Wireless => "wireless",
            IfType::Virtual => "virtual",
            IfType::Console => "console",
            IfType::Mgmt => "mgmt",
        }
    }

    /// The vocabulary value `s` names, case and surrounding space ignored.
    pub fn parse(s: &str) -> Option<IfType> {
        let s = s.trim();
        IfType::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(s))
    }

    /// The IANA ifType name the type maps to.
    pub fn iana(self) -> &'static str {
        match self {
            IfType::Physical | IfType::Mgmt => "ethernetCsmacd",
            IfType::Lag => "ieee8023adLag",
            IfType::Vlan => "l2vlan",
            IfType::Svi => "l3ipvlan",
            IfType::Bridge => "bridge",
            IfType::Tunnel => "tunnel",
            IfType::Wireless => "ieee80211",
            IfType::Virtual => "propVirtual",
            IfType::Console => "rs232",
        }
    }

    /// Whether a cable can end here.
    pub fn carries_cable(self) -> bool {
        matches!(
            self,
            IfType::Physical | IfType::Wireless | IfType::Mgmt | IfType::Console
        )
    }
}

/// What kind of connection a port link is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    Physical,
    Logical,
    Unspecified,
}

/// A connection's kind from its two ends' types (`None`: unspecified, or an
/// end with no known port).
pub fn link_kind(a: Option<IfType>, b: Option<IfType>) -> LinkKind {
    let logical = |t: Option<IfType>| t.is_some_and(|t| !t.carries_cable());
    if logical(a) || logical(b) {
        LinkKind::Logical
    } else if a.is_some_and(IfType::carries_cable) && b.is_some_and(IfType::carries_cable) {
        LinkKind::Physical
    } else {
        LinkKind::Unspecified
    }
}

/// One row as inference sees it.
pub struct TypeInput<'a> {
    pub port: &'a str,
    /// The stated `type` cell, when there is one.
    pub stated: Option<&'a str>,
    pub parent: Option<&'a str>,
    pub lag: Option<&'a str>,
}

/// Each row's type, in order, and the rows whose stated type is no value of
/// the vocabulary (left unspecified). `default` is the kind's declared
/// `:PORT_TYPE:`, which stands for every row that states none.
pub fn resolve_types(
    rows: &[TypeInput<'_>],
    default: Option<IfType>,
) -> (Vec<Option<IfType>>, Vec<usize>) {
    let lags: BTreeSet<&str> = rows.iter().filter_map(|r| r.lag).map(str::trim).collect();
    let parents: BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| r.parent)
        .map(str::trim)
        .collect();
    let mut unknown = Vec::new();
    let types = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            if let Some(s) = r.stated.filter(|s| !s.trim().is_empty()) {
                let t = IfType::parse(s);
                if t.is_none() {
                    unknown.push(i);
                }
                return t;
            }
            if default.is_some() {
                return default;
            }
            if lags.contains(r.port) {
                Some(IfType::Lag)
            } else if r.parent.is_some() || parents.contains(r.port) {
                None
            } else {
                Some(IfType::Physical)
            }
        })
        .collect();
    (types, unknown)
}

#[cfg(test)]
#[path = "floor_iface_tests.rs"]
mod tests;
