//! `link_meta` (ADR-121 D5.4): what `links` does not hold about a derived
//! edge (its origin, its byte span, its unrecognised query keys), kept in a
//! sibling relation that `links`' own writers never see.

use super::rederive::DERIVATION_VERSION_KEY;
use super::*;

/// The `links` write an older binary runs, copied from `db.rs` as it stood
/// before ADR-121. It must keep working on a store this binary made.
const OLD_LINK_BULK_SCRIPT: &str = r#"?[src, dst, rel_type, display, weight, confidence, created_at] <- $rows
            :put links {src, dst, rel_type => display, weight, confidence, created_at}"#;

fn store() -> (tempfile::TempDir, CozoKbStore) {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    (tmp, store)
}

/// Every `link_meta` row, read from the relation itself (not through the
/// join `link_meta_from` reads by), so a stale row is visible.
fn raw_meta(store: &CozoKbStore) -> Vec<(String, String, String)> {
    let mut v: Vec<(String, String, String)> = store
        .run_immut("?[src, dst, rel_type] := *link_meta{src, dst, rel_type}")
        .unwrap()
        .rows
        .iter()
        .map(|r| {
            let s = |i: usize| r[i].get_str().unwrap().to_string();
            (s(0), s(1), s(2))
        })
        .collect();
    v.sort();
    v
}

fn raw_links(store: &CozoKbStore) -> Vec<(String, String, String)> {
    let mut v: Vec<(String, String, String)> = store
        .run_immut("?[src, dst, rel_type] := *links{src, dst, rel_type}")
        .unwrap()
        .rows
        .iter()
        .map(|r| {
            let s = |i: usize| r[i].get_str().unwrap().to_string();
            (s(0), s(1), s(2))
        })
        .collect();
    v.sort();
    v
}

fn stamp(store: &CozoKbStore) -> Option<String> {
    store.get_meta(DERIVATION_VERSION_KEY).unwrap()
}

/// Text before the links is multi-byte (a combining accent, a CJK word, an
/// emoji), so a span counted in chars would point at the wrong bytes.
const BODY: &str =
    "Cafe\u{301} 日本語 🦀 needs [[id:pay?rel=depends-on&since=2026-06&by=ana][payments]]\n\
                    and [[id:cat][catalog]].\n";

#[test]
fn link_meta_holds_each_derived_edges_byte_span_origin_and_attrs() {
    let (_t, store) = store();
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, BODY))
        .unwrap();
    let meta = store.link_meta_from("a").unwrap();
    assert_eq!(meta.len(), 2, "{meta:?}");
    for m in &meta {
        assert_eq!(m.origin, "body");
        let (s, e) = m.span.expect("a derived edge has a span");
        let text = &BODY[s..e];
        assert!(
            text.starts_with("[[id:") && text.ends_with("]]"),
            "{text:?}"
        );
        assert!(
            text.contains(&format!("id:{}", m.dst)),
            "{text:?} for {}",
            m.dst
        );
    }
    let pay = meta.iter().find(|m| m.dst == "pay").unwrap();
    assert_eq!(pay.rel_type, "depends-on");
    assert_eq!(
        pay.attrs,
        vec![
            ("since".to_string(), "2026-06".to_string()),
            ("by".to_string(), "ana".to_string())
        ],
        "unrecognised keys, in source order"
    );
    let cat = meta.iter().find(|m| m.dst == "cat").unwrap();
    assert!(cat.attrs.is_empty());
}

#[test]
fn link_meta_follows_the_same_last_wins_collapse_as_links() {
    let (_t, store) = store();
    let body = "[[id:b?w=0.2][first]] then [[id:b?w=0.7][second]]\n";
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, body))
        .unwrap();
    let links = store.links_from("a").unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].weight, 0.7);
    let meta = store.link_meta_from("a").unwrap();
    assert_eq!(meta.len(), 1);
    let (s, e) = meta[0].span.unwrap();
    assert_eq!(
        &body[s..e],
        "[[id:b?w=0.7][second]]",
        "the metadata of the row's own link"
    );
}

#[test]
fn link_display_is_the_description_when_it_differs_from_the_target() {
    let (_t, store) = store();
    let body = "[[id:b][Bee]] and [[id:c]] and [[id:d][d]]\n";
    store
        .insert_node(&Node::new("a", "A", NodeKind::Note, body))
        .unwrap();
    let mut got: Vec<(String, Option<String>)> = store
        .links_from("a")
        .unwrap()
        .into_iter()
        .map(|l| (l.dst, l.display))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            ("b".to_string(), Some("Bee".to_string())),
            ("c".to_string(), None),
            ("d".to_string(), None),
        ]
    );
}

#[test]
fn every_write_path_leaves_link_meta_exactly_the_derived_edges() {
    let (_t, store) = store();
    store
        .insert_node(&Node::new(
            "a",
            "A",
            NodeKind::Note,
            "[[id:b][b]] [[id:c][c]]\n",
        ))
        .unwrap();
    store
        .insert_node(&Node::new("z", "Z", NodeKind::Note, "[[id:a][a]]\n"))
        .unwrap();
    let k = |s: &str, d: &str| (s.to_string(), d.to_string(), "references".to_string());
    assert_eq!(
        raw_meta(&store),
        vec![k("a", "b"), k("a", "c"), k("z", "a")]
    );

    // A rewrite drops c from both relations.
    store
        .update_node(&Node::new("a", "A", NodeKind::Note, "[[id:b][b]]\n"))
        .unwrap();
    assert_eq!(raw_meta(&store), vec![k("a", "b"), k("z", "a")]);

    // remove_link drops it from both.
    store.remove_link("a", "b").unwrap();
    assert_eq!(raw_meta(&store), vec![k("z", "a")]);

    // delete_node drops the node's outgoing rows from both.
    store.delete_node("z").unwrap();
    assert!(raw_meta(&store).is_empty());
    assert!(raw_links(&store).is_empty());
}

#[test]
fn seeded_random_writes_never_leave_a_link_meta_row_without_its_derivation() {
    // A seeded xorshift: deterministic, and no dependency on an RNG crate's API.
    struct Rng(u64);
    impl Rng {
        fn random_range(&mut self, r: std::ops::Range<usize>) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            r.start + (self.0 % (r.end - r.start) as u64) as usize
        }
    }
    let (_t, store) = store();
    let ids = ["n0", "n1", "n2"];
    let targets = ["n0", "n1", "n2", "x", "y"];
    let rels = ["references", "depends-on", "cites"];
    for seed in 0..6u64 {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (seed + 1));
        for _ in 0..40 {
            let id = ids[rng.random_range(0..ids.len())];
            match rng.random_range(0..10) {
                0 => {
                    store.delete_node(id).unwrap();
                }
                1 => {
                    let dst = targets[rng.random_range(0..targets.len())];
                    store.remove_link(id, dst).unwrap();
                }
                _ => {
                    let mut body = String::new();
                    for _ in 0..rng.random_range(0..5) {
                        let dst = targets[rng.random_range(0..targets.len())];
                        let rel = rels[rng.random_range(0..rels.len())];
                        body.push_str(&format!("é [[id:{dst}?rel={rel}][{dst}]] "));
                    }
                    store
                        .insert_node(&Node::new(id, id, NodeKind::Note, body))
                        .unwrap();
                }
            }
            // Every meta row has its links row, and every derived edge of a
            // stored node that `links` still holds has its meta row
            // (`remove_link` drops a stored edge without editing the body).
            let links = raw_links(&store);
            for m in raw_meta(&store) {
                assert!(
                    links.contains(&m),
                    "seed {seed}: meta {m:?} without its links row"
                );
            }
            for id in ids {
                if let Some(n) = store.get_node(id).unwrap() {
                    let want: Vec<(String, String)> = CozoKbStore::derived_links(&n)
                        .into_iter()
                        .filter(|(d, r, _, _)| {
                            links.contains(&(id.to_string(), d.clone(), r.clone()))
                        })
                        .map(|(d, r, _, _)| (d, r))
                        .collect();
                    let mut got: Vec<(String, String)> = store
                        .link_meta_from(id)
                        .unwrap()
                        .into_iter()
                        .map(|m| (m.dst, m.rel_type))
                        .collect();
                    let mut want_sorted = want.clone();
                    want_sorted.sort();
                    got.sort();
                    assert_eq!(got, want_sorted, "seed {seed}: node {id}");
                }
            }
        }
    }
}

#[test]
fn a_store_derived_by_the_previous_version_gains_link_meta_and_display_on_open() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        store
            .insert_node(&Node::new("a", "A", NodeKind::Note, "x [[id:b][Bee]]\n"))
            .unwrap();
        // As the previous version left it: no link_meta, display empty,
        // stamped "2".
        store
            .run_mut(
                "?[src, dst, rel_type, origin] := *link_meta{src, dst, rel_type, origin} \
                 :rm link_meta {src, dst, rel_type, origin}",
            )
            .unwrap();
        store
            .run_mut(
                "?[src, dst, rel_type, display, weight, confidence, created_at] := \
                 *links{src, dst, rel_type, weight, confidence, created_at}, display = '' \
                 :put links {src, dst, rel_type => display, weight, confidence, created_at}",
            )
            .unwrap();
        store.set_meta(DERIVATION_VERSION_KEY, "2").unwrap();
        assert!(raw_meta(&store).is_empty());
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(stamp(&store).as_deref(), Some(super::DERIVATION_VERSION));
    let meta = store.link_meta_from("a").unwrap();
    assert_eq!(meta.len(), 1);
    assert_eq!(meta[0].span, Some((2, 15)));
    assert_eq!(
        store.links_from("a").unwrap()[0].display.as_deref(),
        Some("Bee")
    );
}

#[test]
fn a_bulk_imported_store_derives_its_link_meta_on_the_next_open() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    let node = Node::new("a", "A", NodeKind::Note, "[[id:b][b]]\n");
    let link = Link {
        src: "a".into(),
        dst: "b".into(),
        rel_type: "references".into(),
        display: None,
        weight: 1.0,
        confidence: 1.0,
    };
    {
        let store = CozoKbStore::open(&path).unwrap();
        store.bulk_import(&[node], &[link]).unwrap();
        assert!(raw_meta(&store).is_empty(), "copied rows are not derived");
        assert_eq!(stamp(&store), None, "so the store is left to re-derive");
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(
        raw_meta(&store),
        vec![("a".into(), "b".into(), "references".into())]
    );
}

#[test]
fn the_links_relation_keeps_the_schema_an_older_binary_writes() {
    let (_t, store) = store();
    let cols: Vec<String> = store
        .run_immut("::columns links")
        .unwrap()
        .rows
        .iter()
        .map(|r| r[0].get_str().unwrap().to_string())
        .collect();
    assert_eq!(
        cols,
        [
            "src",
            "dst",
            "rel_type",
            "display",
            "weight",
            "confidence",
            "created_at"
        ],
        "a new column on links breaks an older binary's writes (ADR-121 D5.4)"
    );
    // And the older binary's write itself still runs.
    let row = DataValue::List(vec![
        DataValue::from("a"),
        DataValue::from("b"),
        DataValue::from("references"),
        DataValue::from(""),
        DataValue::from(1.0),
        DataValue::from(1.0),
        DataValue::from(0i64),
    ]);
    store
        .run_mut_params(
            OLD_LINK_BULK_SCRIPT,
            BTreeMap::from([("rows".to_string(), DataValue::List(vec![row]))]),
        )
        .unwrap();
}

#[test]
fn a_link_meta_row_whose_links_row_is_gone_is_never_read() {
    let (_t, store) = store();
    store
        .insert_node(&Node::new(
            "a",
            "A",
            NodeKind::Note,
            "[[id:b][b]] [[id:c][c]]\n",
        ))
        .unwrap();
    // An older binary rewrites the node's links and never touches link_meta.
    store
        .run_mut(
            "?[src, dst, rel_type] <- [['a', 'c', 'references']] :rm links {src, dst, rel_type}",
        )
        .unwrap();
    assert_eq!(raw_meta(&store).len(), 2, "the stale row is there");
    let read: Vec<String> = store
        .link_meta_from("a")
        .unwrap()
        .into_iter()
        .map(|m| m.dst)
        .collect();
    assert_eq!(read, ["b"]);
}
