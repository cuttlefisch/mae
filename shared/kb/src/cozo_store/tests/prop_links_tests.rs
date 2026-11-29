//! ADR-121 T1: property edges live in `prop_links`, never in `links`; the
//! body rows that are the same written link as one live in
//! `drawer_body_links`; a reader of both counts each fact once.

use super::rederive::DERIVATION_VERSION_KEY;
use super::*;
use crate::PropertyEdgeReading;

fn store_at(path: &std::path::Path) -> CozoKbStore {
    CozoKbStore::open(path).unwrap()
}

type Row = (String, String, String);

fn rows(store: &CozoKbStore, rel: &str) -> Vec<Row> {
    let mut v: Vec<Row> = store
        .run_immut(&format!(
            "?[src, dst, rel_type] := *{rel}{{src, dst, rel_type}}"
        ))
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

/// Every `links` column, so "unchanged" means byte for byte.
fn links_full(store: &CozoKbStore) -> Vec<String> {
    let mut v: Vec<String> = store
        .run_immut(
            "?[src, dst, rel_type, display, weight, confidence, created_at] := \
             *links{src, dst, rel_type, display, weight, confidence, created_at}",
        )
        .unwrap()
        .rows
        .iter()
        .map(|r| format!("{r:?}"))
        .collect();
    v.sort();
    v
}

fn r(s: &str, d: &str, rel: &str) -> Row {
    (s.to_string(), d.to_string(), rel.to_string())
}

/// A node with a link in its own drawer, a link in an ID-less headline's
/// drawer, a link in prose, and a web link in a drawer.
fn shop_node() -> Node {
    let mut n = Node::new(
        "svc:cart",
        "Cart",
        NodeKind::Note,
        "Calls [[id:svc:pay][pay]].\n\n* Ops\n:PROPERTIES:\n:RUNS_ON: [[id:host:a][a]]\n:DOCS: https://example.org\n:END:\n",
    );
    n.properties
        .insert("owned_by".into(), "[[id:team:x][X]]".into());
    n
}

#[test]
fn a_write_stores_property_edges_beside_links_never_in_them() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_at(&tmp.path().join("kb"));
    store.insert_node(&shop_node()).unwrap();
    assert_eq!(
        rows(&store, "links"),
        vec![
            r("svc:cart", "host:a", "references"),
            r("svc:cart", "svc:pay", "references")
        ],
        "links is the body derivation, as before T1"
    );
    assert_eq!(
        rows(&store, "prop_links"),
        vec![
            r("svc:cart", "host:a", "runs_on"),
            r("svc:cart", "team:x", "owned_by")
        ]
    );
    assert_eq!(
        rows(&store, "drawer_body_links"),
        vec![r("svc:cart", "host:a", "references")]
    );
    let meta = store.link_meta_from("svc:cart").unwrap();
    let origins: Vec<(&str, &str, &str)> = meta
        .iter()
        .map(|m| (m.dst.as_str(), m.rel_type.as_str(), m.origin.as_str()))
        .collect();
    assert_eq!(
        origins,
        vec![
            ("host:a", "references", "body"),
            ("host:a", "runs_on", "property"),
            ("svc:pay", "references", "body"),
            ("team:x", "owned_by", "property"),
        ]
    );
    // The drawer link's two derivations carry one span: the same bytes.
    let span = |rel: &str| meta.iter().find(|m| m.rel_type == rel).unwrap().span;
    let body_row = meta
        .iter()
        .find(|m| m.dst == "host:a" && m.origin == "body")
        .unwrap();
    assert_eq!(span("runs_on"), body_row.span);
    let body = &shop_node().body;
    let (s, e) = span("runs_on").unwrap();
    assert_eq!(&body[s..e], "[[id:host:a][a]]");
    assert_eq!(
        meta.iter().find(|m| m.rel_type == "owned_by").unwrap().span,
        None
    );
}

#[test]
fn every_write_path_keeps_prop_links_the_derivation() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_at(&tmp.path().join("kb"));
    store.insert_node(&shop_node()).unwrap();
    // A rewrite with no drawers leaves no property rows behind.
    store
        .update_node(&Node::new(
            "svc:cart",
            "Cart",
            NodeKind::Note,
            "[[id:svc:pay][pay]]\n",
        ))
        .unwrap();
    assert!(rows(&store, "prop_links").is_empty());
    assert!(rows(&store, "drawer_body_links").is_empty());
    // remove_link drops the body edge and its meta, never a property's.
    store.insert_node(&shop_node()).unwrap();
    store.remove_link("svc:cart", "host:a").unwrap();
    assert_eq!(rows(&store, "prop_links").len(), 2);
    assert!(store
        .link_meta_from("svc:cart")
        .unwrap()
        .iter()
        .any(|m| m.rel_type == "runs_on" && m.origin == "property"));
    // delete_node drops every row of the node.
    store.delete_node("svc:cart").unwrap();
    for rel in ["links", "prop_links", "drawer_body_links", "link_meta"] {
        assert!(rows(&store, rel).is_empty(), "{rel}");
    }
}

/// Gate item 3's construction: under `all`, a drawer link is one fact, under
/// its key; a fact the body states under the same relation (match key) is
/// not counted twice; under the default the reading is `links` itself.
#[test]
fn the_union_reading_counts_each_fact_once() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_at(&tmp.path().join("kb"));
    // Each relation written in two spellings the match key folds together,
    // one pair per direction: the body's `owned_by` against the drawer's
    // `owned-by`, and the body's `uses-lib` against the drawer's `uses_lib`.
    let mut n = shop_node();
    n.properties.clear();
    n.properties
        .insert("owned-by".into(), "[[id:team:x][X]]".into());
    n.properties
        .insert("uses_lib".into(), "[[id:lib:q][q]]".into());
    n.body
        .push_str("Also [[id:team:x?rel=owned_by][X]] and [[id:lib:q?rel=uses-lib][q]].\n");
    store.insert_node(&n).unwrap();
    let key = |v: Vec<Link>| {
        let mut v: Vec<Row> = v.into_iter().map(|l| (l.src, l.dst, l.rel_type)).collect();
        v.sort();
        v
    };
    assert_eq!(
        key(store
            .edges_from("svc:cart", PropertyEdgeReading::Declared)
            .unwrap()),
        key(store.links_from("svc:cart").unwrap())
    );
    assert_eq!(
        key(store
            .edges_from("svc:cart", PropertyEdgeReading::All)
            .unwrap()),
        vec![
            r("svc:cart", "host:a", "runs_on"),
            r("svc:cart", "lib:q", "uses-lib"),
            r("svc:cart", "svc:pay", "references"),
            r("svc:cart", "team:x", "owned_by"),
        ]
    );
    assert_eq!(
        key(store.all_edges(PropertyEdgeReading::All).unwrap()),
        key(store
            .edges_from("svc:cart", PropertyEdgeReading::All)
            .unwrap())
    );
}

#[test]
fn a_store_derived_by_version_3_gains_property_edges_on_open_and_links_stay_byte_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    let before;
    {
        let store = store_at(&path);
        store.insert_node(&shop_node()).unwrap();
        // As version 3 left it: no property rows, stamped "3".
        for (rel, keys) in [
            ("prop_links", "src, dst, rel_type"),
            ("drawer_body_links", "src, dst, rel_type"),
        ] {
            store
                .run_mut(&format!(
                    "?[{keys}] := *{rel}{{{keys}}} :rm {rel} {{{keys}}}"
                ))
                .unwrap();
        }
        store
            .run_mut(
                "?[src, dst, rel_type, origin] := *link_meta{src, dst, rel_type, origin}, origin = 'property' \
                 :rm link_meta {src, dst, rel_type, origin}",
            )
            .unwrap();
        store.set_meta(DERIVATION_VERSION_KEY, "3").unwrap();
        before = links_full(&store);
    }
    let store = store_at(&path);
    assert_eq!(
        store.get_meta(DERIVATION_VERSION_KEY).unwrap().as_deref(),
        Some(super::DERIVATION_VERSION)
    );
    assert_eq!(rows(&store, "prop_links").len(), 2);
    assert_eq!(rows(&store, "drawer_body_links").len(), 1);
    assert_eq!(links_full(&store), before, "links, every column");
}

/// Rollback: an older binary rewrites a body and stamps its own version. Its
/// `links` are its own; the property rows it never touched are stale, so the
/// drawer rows are not read, and the next open rederives all of them.
#[test]
fn after_an_older_binary_rewrote_a_body_stale_rows_are_not_read_and_the_next_open_rederives() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = store_at(&path);
        store.insert_node(&shop_node()).unwrap();
        store
            .run_mut("?[id, body] <- [['svc:cart', 'Only [[svc:pay|pay]].\n']] :update nodes {id => body}")
            .unwrap();
        assert!(
            store.drawer_dups(Some("svc:cart")).unwrap().is_empty(),
            "stale"
        );
        // Until a rederive runs, no row derived from the old text is read
        // through any reader: the `all` reading is `links` alone.
        let keys = |v: Vec<Link>| {
            let mut v: Vec<Row> = v.into_iter().map(|l| (l.src, l.dst, l.rel_type)).collect();
            v.sort();
            v
        };
        assert!(store.prop_links_from("svc:cart").unwrap().is_empty());
        assert!(store.load_all_prop_links().unwrap().is_empty());
        assert_eq!(
            keys(
                store
                    .edges_from("svc:cart", PropertyEdgeReading::All)
                    .unwrap()
            ),
            keys(store.links_from("svc:cart").unwrap())
        );
        assert_eq!(
            keys(store.all_edges(PropertyEdgeReading::All).unwrap()),
            keys(store.load_all_links().unwrap())
        );
        store.set_meta(DERIVATION_VERSION_KEY, "3").unwrap();
    }
    let store = store_at(&path);
    assert!(rows(&store, "drawer_body_links").is_empty());
    assert_eq!(
        rows(&store, "prop_links"),
        vec![r("svc:cart", "team:x", "owned_by")],
        "the node's own properties still hold its owner"
    );
}

#[test]
fn the_next_open_collects_the_property_rows_of_a_node_an_older_binary_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = store_at(&path);
        store.insert_node(&shop_node()).unwrap();
        store
            .run_mut("?[id] <- [['svc:cart']] :rm nodes {id}")
            .unwrap();
        assert!(
            store.load_all_prop_links().unwrap().is_empty(),
            "a deleted node's rows are never read"
        );
        store.set_meta(DERIVATION_VERSION_KEY, "3").unwrap();
    }
    let store = store_at(&path);
    for rel in ["prop_links", "drawer_body_links", "link_meta"] {
        assert!(rows(&store, rel).is_empty(), "{rel}");
    }
}

#[test]
fn a_bulk_import_derives_property_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_at(&tmp.path().join("kb"));
    let n = shop_node();
    let links: Vec<Link> = CozoKbStore::derived_links(&n)
        .into_iter()
        .map(|(dst, rel_type, weight, confidence)| Link {
            src: n.id.clone(),
            dst,
            rel_type,
            display: None,
            weight,
            confidence,
        })
        .collect();
    store.bulk_import(&[n], &links).unwrap();
    assert_eq!(rows(&store, "prop_links").len(), 2);
    assert_eq!(rows(&store, "drawer_body_links").len(), 1);
}

/// A seeded xorshift.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const IDS: [&str; 3] = ["n0", "n1", "n2"];
const KEYS: [&str; 4] = ["USES", "OWNED_BY", "N2", "ROAM_REFS"];

/// A random node: prose links, ID-less drawers and drawers of nested nodes,
/// own properties, any of the keys above.
fn random_node(rng: &mut Rng) -> Node {
    let id = IDS[rng.below(3)];
    let target = |rng: &mut Rng| ["n0", "n1", "x", "y"][rng.below(4)];
    let mut body = String::new();
    for _ in 0..rng.below(4) {
        match rng.below(3) {
            0 => body.push_str(&format!("Text [[id:{}][t]].\n", target(rng))),
            1 => body.push_str(&format!(
                "* H\n:PROPERTIES:\n:{}: [[id:{}][t]]\n:END:\n",
                KEYS[rng.below(4)],
                target(rng)
            )),
            _ => body.push_str(&format!(
                "* N\n:PROPERTIES:\n:ID: nested-{}\n:{}: [[id:{}][t]]\n:END:\n",
                rng.below(9),
                KEYS[rng.below(4)],
                target(rng)
            )),
        }
    }
    let mut n = Node::new(id, "T", NodeKind::Note, body);
    for _ in 0..rng.below(3) {
        let k = KEYS[rng.below(4)].to_ascii_lowercase();
        n.properties.insert(k, format!("[[id:{}][t]]", target(rng)));
    }
    n
}

/// After any sequence of writes and deletes, each node's stored property
/// rows are exactly its derivation, and `links` is exactly the body's.
#[test]
fn seeded_random_writes_keep_every_relation_the_derivation() {
    for seed in [1u64, 7, 42, 1_000_003] {
        let tmp = tempfile::tempdir().unwrap();
        let store = store_at(&tmp.path().join("kb"));
        let mut rng = Rng(seed);
        for _ in 0..40 {
            if rng.below(6) == 0 {
                store.delete_node(IDS[rng.below(3)]).unwrap();
            } else {
                store.insert_node(&random_node(&mut rng)).unwrap();
            }
        }
        for id in IDS {
            let Some(n) = store.get_node(id).unwrap() else {
                assert!(
                    rows(&store, "prop_links").iter().all(|r| r.0 != id),
                    "seed {seed}"
                );
                continue;
            };
            let p = CozoKbStore::derived_prop_links(&n);
            let mut want: Vec<Row> = p.edges.iter().map(|e| r(id, &e.dst, &e.rel_type)).collect();
            want.sort();
            let got: Vec<Row> = rows(&store, "prop_links")
                .into_iter()
                .filter(|r| r.0 == id)
                .collect();
            assert_eq!(got, want, "seed {seed} node {id}");
            let mut want_dups: Vec<Row> =
                p.drawer_only.iter().map(|(d, rel)| r(id, d, rel)).collect();
            want_dups.sort();
            let mut got_dups: Vec<Row> = store.drawer_dups(Some(id)).unwrap().into_iter().collect();
            got_dups.sort();
            assert_eq!(got_dups, want_dups, "seed {seed} node {id}");
            let mut want_links: Vec<Row> = CozoKbStore::derived_links(&n)
                .into_iter()
                .map(|(d, rel, _, _)| r(id, &d, &rel))
                .collect();
            want_links.sort();
            let got_links: Vec<Row> = rows(&store, "links")
                .into_iter()
                .filter(|r| r.0 == id)
                .collect();
            assert_eq!(got_links, want_links, "seed {seed} node {id}");
        }
    }
}

/// A link written straight into `links` is a fact of its own: a drawer row
/// left from the body must not hide it in the `all` reading.
#[test]
fn a_link_added_after_remove_link_is_never_hidden_as_a_drawer_duplicate() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_at(&tmp.path().join("kb"));
    store.insert_node(&shop_node()).unwrap();
    store.remove_link("svc:cart", "host:a").unwrap();
    assert!(store.drawer_dups(Some("svc:cart")).unwrap().is_empty());
    store.insert_node(&shop_node()).unwrap();
    store
        .add_typed_link("svc:cart", "host:a", "references", 1.0)
        .unwrap();
    let all: Vec<Row> = store
        .edges_from("svc:cart", PropertyEdgeReading::All)
        .unwrap()
        .into_iter()
        .map(|l| (l.src, l.dst, l.rel_type))
        .filter(|r| r.1 == "host:a")
        .collect();
    assert!(
        all.contains(&r("svc:cart", "host:a", "references")),
        "{all:?}"
    );
    assert!(all.contains(&r("svc:cart", "host:a", "runs_on")), "{all:?}");
}
