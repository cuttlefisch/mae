//! #1119: a KB seeded from an org tree serves the edges its text declares.
//! `kb/query.graph`, `kb/query.links` (out and in), `kb/query.neighborhood`
//! and `kb/query.get`'s `links` read the node document's `links` field, which
//! no seed or editor path writes, so every seeded KB read edge-less. The
//! oracle is the store's own derivation over the same files
//! (`mae_kb::node_edges`, what the projector and the editor write).

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::apply_tests::{fixture_repo, query, seeded, KB};

const X: &str = "0b000000-0000-4000-8000-000000000001";
const Y: &str = "0b000000-0000-4000-8000-000000000002";
const Z: &str = "0b000000-0000-4000-8000-000000000003";

fn files() -> Vec<(&'static str, String)> {
    vec![
        (
            "notes/x.org",
            format!(
                ":PROPERTIES:\n:ID: {X}\n:SEE: [[id:{Z}]]\n:END:\n#+title: X\n\
                 Links to [[id:{Y}][y]] and [[id:{Z}][z]].\n"
            ),
        ),
        (
            "notes/y.org",
            format!(":PROPERTIES:\n:ID: {Y}\n:END:\n#+title: Y\nBack to [[id:{X}][x]].\n"),
        ),
        (
            "deep/z.org",
            format!(":PROPERTIES:\n:ID: {Z}\n:END:\n#+title: Z\nNo links here.\n"),
        ),
    ]
}

type Triples = BTreeSet<(String, String, String)>;

/// The oracle: what the store's derivation makes of the same files.
fn oracle(reading: mae_kb::PropertyEdgeReading) -> Triples {
    let mut out = Triples::new();
    for (_, text) in files() {
        for n in mae_kb::org_ingest::parse_file(&text).nodes {
            for l in mae_kb::node_edges(&n, reading) {
                out.insert((l.src, l.dst, l.rel_type));
            }
        }
    }
    out
}

fn triples(edges: &Value) -> Triples {
    edges
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let s = |i: usize| e[i].as_str().unwrap().to_string();
            (s(0), s(1), s(2))
        })
        .collect()
}

#[tokio::test]
async fn a_seeded_kb_serves_the_edges_its_text_declares() {
    let (store, owner, _plan) = seeded(&fixture_repo(&files())).await;
    for (reading, name) in [
        (mae_kb::PropertyEdgeReading::Declared, "declared"),
        (mae_kb::PropertyEdgeReading::All, "all"),
    ] {
        let want = oracle(reading);
        assert!(!want.is_empty(), "fixture: the text declares edges");
        let graph = query(
            &store,
            &owner,
            "kb/query.graph",
            json!({"kb_id": KB, "reading": name}),
        )
        .await;
        assert_eq!(triples(&graph["edges"]), want, "graph, reading {name}");
        assert_eq!(graph["edges_truncated"], false);

        // `links` out and in agree with the graph, node by node.
        for id in [X, Y, Z] {
            let links = query(
                &store,
                &owner,
                "kb/query.links",
                json!({"kb_id": KB, "node_id": id, "reading": name}),
            )
            .await;
            let out: BTreeSet<String> = want
                .iter()
                .filter(|t| t.0 == id)
                .map(|t| t.1.clone())
                .collect();
            let into: BTreeSet<String> = want
                .iter()
                .filter(|t| t.1 == id)
                .map(|t| t.0.clone())
                .collect();
            let got = |k: &str| -> BTreeSet<String> {
                links[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            };
            assert_eq!(got("links_from"), out, "{id} out, reading {name}");
            assert_eq!(got("links_to"), into, "{id} in, reading {name}");
        }
    }
    // The drawer's link is a property edge, served only under `all`.
    let all = query(
        &store,
        &owner,
        "kb/query.graph",
        json!({"kb_id": KB, "reading": "all"}),
    )
    .await;
    assert!(all["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e[0] == X && e[1] == Z && e[3] == "property"));
    let declared = query(&store, &owner, "kb/query.graph", json!({"kb_id": KB})).await;
    assert!(!declared["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e[3] == "property"));
}

#[tokio::test]
async fn get_names_its_links_and_its_source_path() {
    let (store, owner, _plan) = seeded(&fixture_repo(&files())).await;
    let x = super::apply_tests::get(&store, &owner, X).await;
    let links: BTreeSet<&str> = x["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(links, BTreeSet::from([Y, Z]));
    assert_eq!(
        x["source_path"], "notes/x.org",
        "relative to the seeded repository"
    );
    let z = super::apply_tests::get(&store, &owner, Z).await;
    assert_eq!(z["source_path"], "deep/z.org");
    assert_eq!(z["links"], json!([]));
}

#[tokio::test]
async fn an_unknown_reading_is_refused_by_name() {
    let (store, owner, _plan) = seeded(&fixture_repo(&files())).await;
    let fp = owner.fingerprint();
    let err = crate::kb_query::dispatch(
        "kb/query.graph",
        &json!({"kb_id": KB, "reading": "everything"}),
        &store,
        crate::collab_handler::Caller::keyed(Some(&fp)),
        crate::kb_query::KbQueryLimits::default(),
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("reading"), "{err:?}");
}
