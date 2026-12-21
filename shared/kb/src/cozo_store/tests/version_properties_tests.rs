//! A note's properties are part of what a version keeps (ADR-116: a version
//! records the whole node). A change to properties alone, by an edit or by a
//! reread of the files, keeps the old properties as a version, and a restore
//! brings them back from a version whose hash covers them.

use super::*;
use std::collections::HashMap;

fn with_props(id: &str, props: &[(&str, &str)]) -> Node {
    let mut n = Node::new(id, "Same title", NodeKind::Note, "Same body");
    n.properties = props
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    n
}

/// The property-only change keeps a version holding the old value. Before
/// the fix the trigger compared text, tags, TODO and priority only, so this
/// change left no version at all.
#[test]
fn a_property_only_change_keeps_the_old_properties_as_a_version() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:1", &[("status", "draft"), ("owner", "ana")]))
        .unwrap();
    let snapshotted = store
        .insert_node_with_history(
            &with_props("p:1", &[("status", "final"), ("owner", "ana")]),
            "reread",
        )
        .unwrap();
    assert!(snapshotted, "a property-only change must keep a version");
    let history = store.node_history("p:1", 10).unwrap();
    assert_eq!(history.len(), 1);
    let kept: HashMap<String, String> = serde_json::from_str(&history[0].properties_json).unwrap();
    assert_eq!(kept.get("status").map(String::as_str), Some("draft"));
    assert_eq!(kept.get("owner").map(String::as_str), Some("ana"));

    // A key only dropped is a change too.
    assert!(store
        .insert_node_with_history(&with_props("p:1", &[("status", "final")]), "reread")
        .unwrap());
    // And the same properties again are not.
    assert!(!store
        .insert_node_with_history(&with_props("p:1", &[("status", "final")]), "reread")
        .unwrap());
    assert_eq!(store.node_history("p:1", 10).unwrap().len(), 2);
}

/// A restore brings the properties back from a version whose hash covers them.
#[test]
fn a_restore_brings_the_properties_back() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:2", &[("status", "draft")]))
        .unwrap();
    store
        .insert_node_with_history(
            &with_props("p:2", &[("status", "final"), ("extra", "x")]),
            "edit",
        )
        .unwrap();
    let v = store.node_history("p:2", 10).unwrap()[0].version;
    store.restore_version("p:2", v).unwrap();
    let back = store.get_node("p:2").unwrap().unwrap();
    assert_eq!(
        back.properties,
        HashMap::from([("status".to_string(), "draft".to_string())])
    );
}

/// Tampering with a kept version's properties is caught: the `v2:` hash
/// covers them, so the version fails its check and the restore is refused,
/// leaving the node as it is.
#[test]
fn tampered_properties_fail_the_check_and_the_restore() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:3", &[("status", "draft")]))
        .unwrap();
    store
        .insert_node_with_history(&with_props("p:3", &[("status", "final")]), "edit")
        .unwrap();
    let mut v = store.node_history("p:3", 10).unwrap().remove(0);
    assert!(v.content_hash.starts_with(NodeVersion::HASH_V2));
    assert!(v.verify_integrity());
    v.properties_json = r#"{"status":"approved"}"#.to_string();
    assert!(
        !v.verify_integrity(),
        "a changed property must fail the check"
    );

    store
        .run_mut(&format!(
            r#"?[id, version, properties_json] <- [["p:3", {}, '{{"status":"approved"}}']]
               :update node_versions {{id, version => properties_json}}"#,
            v.version
        ))
        .unwrap();
    let err = store.restore_version("p:3", v.version).unwrap_err();
    assert!(err.to_string().contains("integrity check failed"), "{err}");
    let now = store.get_node("p:3").unwrap().unwrap();
    assert_eq!(
        now.properties.get("status").map(String::as_str),
        Some("final")
    );
}

/// A version kept before properties were versioned (an unprefixed hash over
/// the text fields only) still verifies and restores its text; its stored
/// properties are not covered by its hash, so they are left as they are.
#[test]
fn an_older_version_still_restores_its_text_and_leaves_properties() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:4", &[("status", "now")]))
        .unwrap();
    let old = NodeVersion::compute_hash("Old title", "Old body", "[]", "", "");
    store
        .run_mut(&format!(
            r#"?[id, version, title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at] <- [[
                "p:4", 1, "Old title", "Old body", "[]", "", "", '{{"status":"then"}}', "", "old", "local", "{old}", 0
            ]]
            :put node_versions {{id, version => title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at}}"#
        ))
        .unwrap();
    let v = store.node_history("p:4", 10).unwrap().remove(0);
    assert!(v.verify_integrity(), "an older hash still verifies");
    store.restore_version("p:4", 1).unwrap();
    let back = store.get_node("p:4").unwrap().unwrap();
    assert_eq!(
        (back.title.as_str(), back.body.as_str()),
        ("Old title", "Old body")
    );
    assert_eq!(
        back.properties.get("status").map(String::as_str),
        Some("now")
    );
}

/// The hash depends on the properties, not on the order a map holds them in.
#[test]
fn the_hash_does_not_depend_on_map_order() {
    let keys: Vec<String> = (0..64).map(|i| format!("k{i:02}")).collect();
    let forward: HashMap<String, String> = keys.iter().map(|k| (k.clone(), k.repeat(2))).collect();
    let mut backward = HashMap::new();
    for k in keys.iter().rev() {
        backward.insert(k.clone(), k.repeat(2));
    }
    let a = NodeVersion::canonical_properties(&forward);
    let b = NodeVersion::canonical_properties(&backward);
    assert_eq!(a, b);
    let h = |p: &str| NodeVersion::compute_hash_v2("t", "b", "[]", "", "", p);
    assert_eq!(h(&a), h(&b));
    let mut changed = forward.clone();
    changed.insert("k00".into(), "other".into());
    assert_ne!(h(&a), h(&NodeVersion::canonical_properties(&changed)));
}

/// A reread of the files that changes a note's properties alone keeps the old
/// ones as a version: the path the measurement on copies found unversioned.
#[test]
fn a_reread_that_changes_only_properties_keeps_a_version() {
    use crate::federation::{import_org_dir_to_store, IngestMode};
    let dir = tempfile::TempDir::new().unwrap();
    let f = dir.path().join("a.org");
    let text =
        |v: &str| format!(":PROPERTIES:\n:ID: p:5\n:STATUS: {v}\n:END:\n#+title: A\n\nBody.\n");
    std::fs::write(&f, text("draft")).unwrap();
    let store = CozoKbStore::open_mem().unwrap();
    import_org_dir_to_store(dir.path(), &store, &IngestMode::Full).unwrap();
    std::fs::write(&f, text("final")).unwrap();
    import_org_dir_to_store(dir.path(), &store, &IngestMode::Full).unwrap();
    let history = store.node_history("p:5", 10).unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    let kept: HashMap<String, String> = serde_json::from_str(&history[0].properties_json).unwrap();
    assert!(kept.values().any(|v| v == "draft"), "{kept:?}");
}

/// Put a version row directly, as storage tampering or an older writer would.
fn put_version(store: &CozoKbStore, id: &str, version: i64, props: &str, hash: &str) {
    let props = props.replace('\'', "\\'");
    store
        .run_mut(&format!(
            r#"?[id, version, title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at] <- [[
                "{id}", {version}, "Same title", "Same body", "[]", "", "", '{props}', "", "put", "local", "{hash}", 0
            ]]
            :put node_versions {{id, version => title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at}}"#
        ))
        .unwrap();
}

/// A downgrade (a `v2:` row's hash rewritten to the older form over the text
/// fields, its properties edited) restores nothing of the edited properties:
/// an older hash never covers them, so the node keeps its own. Known limit:
/// such a row still passes `verify_integrity`, since an older row looks the
/// same; it cannot change a node's properties.
#[test]
fn a_downgraded_version_cannot_restore_edited_properties() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:6", &[("status", "real")]))
        .unwrap();
    let old = NodeVersion::compute_hash("Same title", "Same body", "[]", "", "");
    put_version(&store, "p:6", 1, r#"{"status":"forged"}"#, &old);
    store.restore_version("p:6", 1).unwrap();
    let now = store.get_node("p:6").unwrap().unwrap();
    assert_eq!(
        now.properties.get("status").map(String::as_str),
        Some("real")
    );
}

/// Properties that pass the hash but do not parse as a string map refuse the
/// restore before anything is written: no pre-restore version, node as it was.
#[test]
fn unparsable_properties_refuse_the_restore_before_any_write() {
    let store = CozoKbStore::open_mem().unwrap();
    store
        .insert_node(&with_props("p:7", &[("status", "real")]))
        .unwrap();
    let bad = r#"{"status":7}"#;
    let hash = NodeVersion::compute_hash_v2("Same title", "Same body", "[]", "", "", bad);
    put_version(&store, "p:7", 1, bad, &hash);
    let err = store.restore_version("p:7", 1).unwrap_err();
    assert!(err.to_string().contains("properties"), "{err}");
    assert_eq!(
        store.node_history("p:7", 10).unwrap().len(),
        1,
        "no pre-restore version"
    );
    let now = store.get_node("p:7").unwrap().unwrap();
    assert_eq!(
        now.properties.get("status").map(String::as_str),
        Some("real")
    );
}

/// A `v2:` version with no properties restores none: the restore takes the
/// whole map, so the node's later keys go (kept by the pre-restore version),
/// and the two versions the restore writes come in that order.
#[test]
fn restoring_a_version_without_properties_clears_them_and_keeps_the_order() {
    let store = CozoKbStore::open_mem().unwrap();
    store.insert_node(&with_props("p:8", &[])).unwrap();
    store
        .insert_node_with_history(&with_props("p:8", &[("added", "later")]), "edit")
        .unwrap();
    let v = store.node_history("p:8", 10).unwrap()[0].version;
    store.restore_version("p:8", v).unwrap();
    assert!(store
        .get_node("p:8")
        .unwrap()
        .unwrap()
        .properties
        .is_empty());
    let h = store.node_history("p:8", 10).unwrap();
    let summaries: Vec<&str> = h.iter().map(|v| v.change_summary.as_str()).collect();
    assert_eq!(
        summaries,
        [
            format!("restored to v{v}").as_str(),
            format!("pre-restore to v{v}").as_str(),
            "edit"
        ]
    );
    let pre: HashMap<String, String> = serde_json::from_str(&h[1].properties_json).unwrap();
    assert_eq!(pre.get("added").map(String::as_str), Some("later"));
}
