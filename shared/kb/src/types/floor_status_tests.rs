//! E11's split: every authored value lands in exactly one of the contract's
//! fields, lifecycle values only in the enum the view already accepts.

use super::{node_status, Evidence, NodeState, RowStatus, Use, LIFECYCLE};

#[test]
fn each_status_value_sets_exactly_one_field() {
    let values = [
        "planned",
        "transitional",
        "active",
        "retiring",
        "retired",
        "decommissioned",
        "spare",
        "template",
        "offline",
    ];
    for v in values {
        let s = node_status(&format!(" {} ", v.to_uppercase())).unwrap_or_else(|| panic!("{v}"));
        let set = [s.status.is_some(), s.use_.is_some(), s.state.is_some()];
        assert_eq!(set.iter().filter(|x| **x).count(), 1, "{v}: {s:?}");
        if let Some(l) = s.status {
            assert!(
                LIFECYCLE.contains(&l),
                "{v} -> {l}: outside the view's enum"
            );
        }
    }
    assert_eq!(
        node_status("decommissioned").unwrap().status,
        Some("retired")
    );
    assert_eq!(node_status("spare").unwrap().use_, Some(Use::Spare));
    assert_eq!(node_status("template").unwrap().use_, Some(Use::Template));
    assert_eq!(
        node_status("offline").unwrap().state,
        Some(NodeState {
            declared: true,
            observed: false
        })
    );
}

#[test]
fn provisional_and_other_strangers_are_no_status() {
    for v in ["provisional", "", "live", "spares", "in-use", "on loan"] {
        assert_eq!(node_status(v), None, "{v:?}");
    }
}

#[test]
fn row_statuses_and_evidence_parse_their_own_vocabulary_only() {
    assert_eq!(RowStatus::parse("In-Use"), Some(RowStatus::InUse));
    assert_eq!(serde_json::to_value(RowStatus::InUse).unwrap(), "in-use");
    assert_eq!(RowStatus::parse("spare"), None);
    assert_eq!(
        Evidence::parse(" PROVISIONAL "),
        Some(Evidence::Provisional)
    );
    assert_eq!(Evidence::parse("active"), None);
}
