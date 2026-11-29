//! ADR-114 D1/D3, stage A3: the store row keeps a node's kind as written
//! (`nodes.kind_written`) and its caseless key (`nodes.kind_key`), so a
//! domain kind survives a restart of a KB whose store is its truth.

use super::*;

/// The `nodes` write an older binary runs, copied from `db.rs` as it stood
/// before the kind columns. It must keep working on a migrated store.
const OLD_NODE_PUT_SCRIPT: &str = r#"?[id, title, kind, body, tags_json, todo_state, priority, source, source_version,
                aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee, due_date, sprint,
                created_at, updated_at] <- [[
                $id, $title, $kind, $body, '[]', '', '', '', 0,
                '[]', '{}', $crdt, false,
                '', '', 0, '',
                0, 0
            ]]
            :put nodes {
                id => title, kind, body, tags_json, todo_state, priority, source, source_version,
                aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee, due_date, sprint,
                created_at, updated_at
            }"#;

fn old_put(store: &CozoKbStore, id: &str, kind: &str, body: &str) {
    store
        .run_mut_params(
            OLD_NODE_PUT_SCRIPT,
            BTreeMap::from([
                ("id".to_string(), DataValue::from(id)),
                ("title".to_string(), DataValue::from(id)),
                ("kind".to_string(), DataValue::from(kind)),
                ("body".to_string(), DataValue::from(body)),
                ("crdt".to_string(), DataValue::Bytes(vec![])),
            ]),
        )
        .unwrap();
}

/// `(kind, kind_written, kind_key)` of a row, as stored.
fn kind_cols(store: &CozoKbStore, id: &str) -> (String, String, String) {
    let r = &store
        .run_immut_params(
            "?[kind, kind_written, kind_key] := *nodes{id: $id, kind, kind_written, kind_key}",
            BTreeMap::from([("id".to_string(), DataValue::from(id))]),
        )
        .unwrap()
        .rows[0];
    let s = |i: usize| r[i].get_str().unwrap().to_string();
    (s(0), s(1), s(2))
}

/// The 19 columns a store had before the kind columns, for every row.
fn pre_kind_rows(store: &CozoKbStore) -> Vec<Vec<DataValue>> {
    store
        .run_immut(
            "?[id, title, kind, body, tags_json, todo_state, priority, source, source_version, \
             aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee, due_date, \
             sprint, created_at, updated_at] := *nodes{id, title, kind, body, tags_json, todo_state, \
             priority, source, source_version, aliases_json, properties_json, crdt_doc, has_crdt, \
             origin_instance, assignee, due_date, sprint, created_at, updated_at} :order id",
        )
        .unwrap()
        .rows
}

#[test]
fn a_written_kind_survives_a_reopen_and_groups_by_its_caseless_key() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        for (id, kind) in [
            ("p", "procedimiento"),
            ("t", "Task"),
            ("s", "Straße-Plan"),
            ("c", "concept"),
        ] {
            store
                .insert_node(&Node::new(id, id, NodeKind::Note, "Body.\n").with_kind_written(kind))
                .unwrap();
        }
        store
            .insert_node(&Node::new("u", "u", NodeKind::Concept, "Body.\n"))
            .unwrap();
    }
    let store = CozoKbStore::open(&path).unwrap();
    for (id, kind) in [
        ("p", "procedimiento"),
        ("t", "Task"),
        ("s", "Straße-Plan"),
        ("c", "concept"),
    ] {
        assert_eq!(
            store.get_node(id).unwrap().unwrap().kind_str(),
            kind,
            "{id}"
        );
        let loaded = store
            .load_all()
            .unwrap()
            .into_iter()
            .find(|n| n.id == id)
            .unwrap();
        assert_eq!(loaded.kind_str(), kind, "{id} through load_all");
    }
    // The enum column keeps its meaning for every existing query.
    assert_eq!(
        kind_cols(&store, "t").0,
        "note",
        "`Task` is not the enum's `task`"
    );
    assert_eq!(kind_cols(&store, "c").0, "concept");
    // The caseless key: full case folding, not lowercasing (ß is ss).
    assert_eq!(kind_cols(&store, "t").2, "task");
    assert_eq!(kind_cols(&store, "s").2, "strasse-plan");
    // A node whose kind was never written stays unknown, keyed by its enum.
    assert_eq!(
        kind_cols(&store, "u"),
        ("concept".into(), "".into(), "concept".into())
    );
    assert_eq!(store.get_node("u").unwrap().unwrap().kind_written, None);
}

/// A store as a binary before the kind columns left it.
fn write_pre_kind_store(path: &std::path::Path) -> Vec<Vec<DataValue>> {
    let store = CozoKbStore::open(path).unwrap();
    store
        .insert_node(
            &Node::new("a", "Alpha", NodeKind::Concept, "searchable zebra words\n")
                .with_tags(["t1"]),
        )
        .unwrap();
    store
        .insert_node(&Node::new("b", "Beta", NodeKind::Task, "Another body.\n"))
        .unwrap();
    // A node that carries CRDT bytes: the migration must carry them over.
    let mut with_doc = Node::new("d", "Delta", NodeKind::Note, "doc body\n");
    with_doc.crdt_doc = Some(vec![0x01, 0x02, 0x00, 0xff, 0x7f]);
    store.insert_node(&with_doc).unwrap();
    store.run_mut("::fts drop nodes:fts").unwrap();
    store.run_mut("::index drop nodes:kind_key").unwrap();
    store
        .run_mut(
            "?[id, title, kind, body, tags_json, todo_state, priority, source, source_version, \
             aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee, due_date, \
             sprint, created_at, updated_at] := *nodes{id, title, kind, body, tags_json, todo_state, \
             priority, source, source_version, aliases_json, properties_json, crdt_doc, has_crdt, \
             origin_instance, assignee, due_date, sprint, created_at, updated_at} \
             :replace nodes {id: String => title: String, kind: String, body: String, tags_json: String, \
             todo_state: String, priority: String, source: String, source_version: Int, \
             aliases_json: String, properties_json: String, crdt_doc: Bytes, has_crdt: Bool, \
             origin_instance: String, assignee: String, due_date: Int, sprint: String, \
             created_at: Int, updated_at: Int}",
        )
        .unwrap();
    // The FTS index over the old relation, as that binary defined it.
    store
        .run_mut(
            "::fts create nodes:fts { extractor: title ++ '.' ++ body ++ '.' ++ properties_json \
             ++ '.' ++ aliases_json, tokenizer: Simple, filters: [Lowercase] }",
        )
        .unwrap();
    pre_kind_rows(&store)
}

#[test]
fn a_store_made_before_the_kind_columns_gains_them_with_every_row_intact_once() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    let before = write_pre_kind_store(&path);

    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(
        pre_kind_rows(&store),
        before,
        "every column of every row is carried over"
    );
    assert_eq!(
        kind_cols(&store, "a"),
        ("concept".into(), "".into(), "concept".into())
    );
    assert_eq!(
        kind_cols(&store, "b"),
        ("task".into(), "".into(), "task".into())
    );
    let hits: Vec<String> = store
        .fts_search("zebra", 10)
        .unwrap()
        .into_iter()
        .map(|h| h.id)
        .collect();
    assert_eq!(hits, ["a"], "search works over the migrated relation");
    // A write after the migration stores the written kind.
    store
        .insert_node(&Node::new("c", "C", NodeKind::Note, "x\n").with_kind_written("paso"))
        .unwrap();
    drop(store);

    // Idempotent: a second open changes nothing.
    let store = CozoKbStore::open(&path).unwrap();
    let again: Vec<Vec<DataValue>> = pre_kind_rows(&store)
        .into_iter()
        .filter(|r| r[0].get_str() != Some("c"))
        .collect();
    assert_eq!(
        again, before,
        "the migrated rows are unchanged by a second open"
    );
    assert_eq!(
        store.get_node("d").unwrap().unwrap().crdt_doc.as_deref(),
        Some(&[0x01u8, 0x02, 0x00, 0xff, 0x7f][..]),
        "CRDT bytes are carried over"
    );
    assert_eq!(kind_cols(&store, "c").1, "paso");
}

#[test]
fn an_older_binarys_write_works_on_a_migrated_store_and_its_reset_key_heals_on_open() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        store
            .insert_node(
                &Node::new("p", "p", NodeKind::Note, "b\n").with_kind_written("procedimiento"),
            )
            .unwrap();
        // An older binary rewrites the node and writes a new one.
        old_put(&store, "p", "note", "b2\n");
        old_put(&store, "q", "lesson", "b3\n");
        assert_eq!(
            kind_cols(&store, "p"),
            ("note".into(), "".into(), "".into()),
            "reset"
        );
        // An unknown kind reads as the enum, never as an empty kind.
        assert_eq!(store.get_node("p").unwrap().unwrap().kind_str(), "note");
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(
        kind_cols(&store, "p").2,
        "note",
        "the key heals from the enum"
    );
    assert_eq!(kind_cols(&store, "q").2, "lesson");
}

#[test]
fn a_written_kind_that_does_not_resolve_to_the_rows_enum_is_not_believed() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    store
        .insert_node(&Node::new("x", "x", NodeKind::Task, "b\n"))
        .unwrap();
    // A row whose columns disagree: the enum says task, the written kind
    // resolves to note. Never written by MAE; the reader must not trust it.
    store
        .run_mut(
            "?[id, kind_written] <- [['x', 'procedimiento']] :update nodes {id => kind_written}",
        )
        .unwrap();
    let n = store.get_node("x").unwrap().unwrap();
    assert_eq!(n.kind_written, None);
    assert_eq!(
        n.kind_str(),
        "task",
        "the row's enum wins over a written kind that contradicts it"
    );
}

#[test]
fn a_damaged_nodes_relation_is_left_exactly_as_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    let cols_before = {
        let store = CozoKbStore::open(&path).unwrap();
        store.run_mut("::fts drop nodes:fts").unwrap();
        store.run_mut("::index drop nodes:kind_key").unwrap();
        store
            .run_mut(
                r#"?[id, title] <- [["bad", "x"]] :replace nodes {id: String => title: String}"#,
            )
            .unwrap();
        // As fts_migration_tests' damaged store: an index still exists, so the
        // schema's own FTS create short-circuits and only the migrations touch
        // this relation.
        store
            .run_mut("::fts create nodes:fts { extractor: title, tokenizer: Simple, filters: [Lowercase] }")
            .unwrap();
        store.run_immut("::columns nodes").unwrap().rows
    };
    let store = CozoKbStore::open(&path).expect("a damaged store still opens");
    assert_eq!(
        store.run_immut("::columns nodes").unwrap().rows,
        cols_before
    );
    assert_eq!(
        store
            .run_immut("?[id, title] := *nodes{id, title}")
            .unwrap()
            .rows
            .len(),
        1,
        "its row is untouched"
    );
}
