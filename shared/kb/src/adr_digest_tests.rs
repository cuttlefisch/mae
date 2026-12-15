use super::*;
use crate::NodeKind;

fn node(body: &str) -> Node {
    let mut n = Node::new("concept:adr-001-x", "X", NodeKind::Concept, body);
    n.tags = vec!["adr".into(), "accepted".into()];
    n
}

fn link(dst: &str, rel: &str) -> Link {
    Link {
        src: "concept:adr-001-x".into(),
        dst: dst.into(),
        rel_type: rel.into(),
        display: Some(dst.into()),
        weight: 1.0,
        confidence: 1.0,
    }
}

#[test]
fn what_records_the_build_is_not_in_the_record() {
    let mut a = node("body");
    let mut b = node("body");
    // Properties inserted in opposite orders; different build times.
    a.properties.insert("adr_number".into(), "1".into());
    a.properties.insert("adr_status".into(), "Accepted".into());
    b.properties.insert("adr_status".into(), "Accepted".into());
    b.properties.insert("adr_number".into(), "1".into());
    a.created_at = Some(1_765_670_400);
    b.created_at = Some(1_765_670_406);
    b.crdt_doc = Some(vec![1, 2, 3]);
    b.source_version = Some(7);
    let la = [
        link("concept:adr-002-y", "extends"),
        link("concept:adr-003-z", "relates_to"),
    ];
    let lb = [
        link("concept:adr-003-z", "relates_to"),
        link("concept:adr-002-y", "extends"),
    ];
    assert_eq!(canonical_record(&a, &la), canonical_record(&b, &lb));
}

#[test]
fn what_a_reader_gets_is_in_the_record() {
    let base = canonical_record(&node("body"), &[link("concept:adr-002-y", "extends")]);
    let mut changes: Vec<Value> = Vec::new();
    changes.push(canonical_record(
        &node("body."),
        &[link("concept:adr-002-y", "extends")],
    ));
    let mut retitled = node("body");
    retitled.title = "Y".into();
    changes.push(canonical_record(
        &retitled,
        &[link("concept:adr-002-y", "extends")],
    ));
    let mut retagged = node("body");
    retagged.tags.push("superseded".into());
    changes.push(canonical_record(
        &retagged,
        &[link("concept:adr-002-y", "extends")],
    ));
    let mut status = node("body");
    status
        .properties
        .insert("adr_status".into(), "Superseded".into());
    changes.push(canonical_record(
        &status,
        &[link("concept:adr-002-y", "extends")],
    ));
    changes.push(canonical_record(
        &node("body"),
        &[link("concept:adr-002-y", "supersedes")],
    ));
    changes.push(canonical_record(&node("body"), &[]));
    for (i, c) in changes.iter().enumerate() {
        assert_ne!(*c, base, "change {i} left the record unchanged");
    }
}

#[test]
fn a_diff_names_each_node_that_changed_came_or_went() {
    let h = MANIFEST_HEADER;
    let committed =
        format!("{h}\naaa  concept:adr-001-x\nbbb  concept:adr-002-y\nccc  concept:adr-003-z\n");
    let fresh =
        format!("{h}\naaa  concept:adr-001-x\nbbX  concept:adr-002-y\nddd  concept:adr-004-w\n");
    assert_eq!(
        manifest_diff(&committed, &fresh),
        [
            "changed: concept:adr-002-y",
            "removed: concept:adr-003-z",
            "added: concept:adr-004-w",
        ]
    );
    assert!(manifest_diff(&committed, &committed).is_empty());
    let other_format = committed.replace("v1", "v2");
    assert_eq!(
        manifest_diff(&other_format, &committed),
        ["the digest's format changed"]
    );
}
