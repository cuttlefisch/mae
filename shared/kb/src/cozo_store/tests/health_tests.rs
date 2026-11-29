use super::*;

#[test]
fn health_report_counts() {
    let (_tmp, store) = make_store();
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, "See [[b]]"))
        .unwrap();
    store
        .insert_node(&Node::new("b", "B", NodeKind::Concept, ""))
        .unwrap();
    store
        .insert_node(&Node::new("c", "C", NodeKind::Note, ""))
        .unwrap();

    let report = store.health_report().unwrap();
    assert_eq!(report.total_nodes, 3);
    assert!(report.total_links >= 1);
    assert_eq!(report.orphan_ids.len(), 1); // "c" has no links
    assert!(report.by_kind.get("note").copied().unwrap_or(0) >= 2);
    assert!(report.by_kind.get("concept").copied().unwrap_or(0) >= 1);
}

#[test]
fn health_report_typed_links_not_orphans() {
    let (_tmp, store) = make_store();
    store
        .insert_node(&Node::new(
            "lesson:nav",
            "Navigation",
            NodeKind::Lesson,
            "body",
        ))
        .unwrap();
    store
        .insert_node(&Node::new(
            "concept:buffer",
            "Buffer",
            NodeKind::Concept,
            "body",
        ))
        .unwrap();
    // Add a typed link — lesson teaches concept
    store
        .add_typed_link("lesson:nav", "concept:buffer", "teaches", 1.0)
        .unwrap();

    let report = store.health_report().unwrap();
    assert_eq!(report.total_nodes, 2);
    assert!(report.total_links >= 1);
    // Neither should be orphan since they have a typed link between them
    assert!(
        report.orphan_ids.is_empty(),
        "nodes with typed links should not be orphans: {:?}",
        report.orphan_ids
    );
    // Verify namespace counts
    assert_eq!(
        report.namespace_counts.get("lesson").copied().unwrap_or(0),
        1
    );
    assert_eq!(
        report.namespace_counts.get("concept").copied().unwrap_or(0),
        1
    );
    // Verify rel_type counts
    assert_eq!(report.by_rel_type.get("teaches").copied().unwrap_or(0), 1);
}

#[test]
fn health_report_broken_links_with_details() {
    let (_tmp, store) = make_store();
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, ""))
        .unwrap();
    // Add a link to a non-existent node
    store
        .add_typed_link("a", "concept:missing", "references", 1.0)
        .unwrap();

    let report = store.health_report().unwrap();
    assert_eq!(report.broken_links.len(), 1);
    assert_eq!(report.broken_links[0].source, "a");
    assert_eq!(report.broken_links[0].target, "concept:missing");
    assert_eq!(report.broken_links[0].rel_type, "references");
}

#[test]
fn health_report_hub_nodes_ranked() {
    let (_tmp, store) = make_store();
    store
        .insert_node(&Node::new("hub", "Hub", NodeKind::Concept, ""))
        .unwrap();
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, ""))
        .unwrap();
    store
        .insert_node(&Node::new("b", "B", NodeKind::Note, ""))
        .unwrap();
    store
        .insert_node(&Node::new("c", "C", NodeKind::Note, ""))
        .unwrap();
    // All nodes link to "hub"
    store.add_typed_link("a", "hub", "references", 1.0).unwrap();
    store.add_typed_link("b", "hub", "references", 1.0).unwrap();
    store.add_typed_link("c", "hub", "references", 1.0).unwrap();

    let report = store.health_report().unwrap();
    assert!(!report.hub_nodes.is_empty());
    assert_eq!(report.hub_nodes[0].0, "hub");
    assert_eq!(report.hub_nodes[0].1, 3);
}

/// Hubs tied on in-degree come back in one order, ties by id, on every
/// report: the in-degree map's iteration order is arbitrary, and a count-only
/// sort let it pick which tied nodes made the top 10.
#[test]
fn tied_hubs_are_ranked_by_id_on_every_report() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    // Fifteen targets with in-degree 1, two with 2: the top 10 is the two,
    // then the eight smallest of the fifteen.
    let ids: Vec<String> = (0..15).map(|i| format!("t:{:02}", 14 - i)).collect();
    let mut body = String::new();
    for id in &ids {
        body.push_str(&format!("[[id:{id}][x]] "));
        store
            .insert_node(&Node::new(id, "T", NodeKind::Note, ""))
            .unwrap();
    }
    store
        .insert_node(&Node::new("src:a", "A", NodeKind::Note, &body))
        .unwrap();
    store
        .insert_node(&Node::new(
            "src:b",
            "B",
            NodeKind::Note,
            "[[id:t:13][x]] [[id:t:07][x]]",
        ))
        .unwrap();
    let mut want: Vec<(String, usize)> = vec![("t:07".into(), 2), ("t:13".into(), 2)];
    want.extend(
        [
            "t:00", "t:01", "t:02", "t:03", "t:04", "t:05", "t:06", "t:08",
        ]
        .map(|i| (i.to_string(), 1)),
    );
    for _ in 0..20 {
        assert_eq!(store.health_report().unwrap().hub_nodes, want);
    }
}
