//! The traversal core against a reference oracle: the parser's accepted
//! language and its located errors, the walk's reachable set, paths and
//! cycles on arbitrary small graphs, and the origins a store gives edges.

use super::*;
use crate::store::KbStore;
use crate::{CozoKbStore, KnowledgeBase, Node, NodeKind};
use proptest::prelude::*;

/// Edges held in memory, as a typed backend would serve them.
#[derive(Default)]
struct Mem(Vec<TypedEdge>);

impl Mem {
    fn add(mut self, src: &str, rel: &str, dst: &str, origin: &str) -> Self {
        self.0.push(TypedEdge {
            src: src.into(),
            dst: dst.into(),
            rel: rel.into(),
            origin: origin.into(),
        });
        self
    }
}

impl EdgeSource for Mem {
    fn out_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(Some(
            self.0.iter().filter(|e| e.src == id).cloned().collect(),
        ))
    }
    fn in_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(Some(
            self.0.iter().filter(|e| e.dst == id).cloned().collect(),
        ))
    }
}

fn spec(s: &str) -> PathSpec {
    PathSpec::parse(s).unwrap_or_else(|e| panic!("{s:?}: {e:?}"))
}

fn ids(w: &Walk) -> Vec<(&str, u32)> {
    w.reached.iter().map(|(n, d)| (n.as_str(), *d)).collect()
}

fn hops(path: &[TypedEdge]) -> String {
    path.iter()
        .map(|e| format!("{}-{}->{}", e.src, e.rel, e.dst))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---- the parser ----

#[test]
fn a_path_spec_parses_relations_inverse_and_depth() {
    assert_eq!(
        spec("over has-step, covers inverse depth 3"),
        PathSpec {
            rels: vec!["has-step".into(), "covers".into()],
            inverse: true,
            depth: 3,
            origins: vec![],
        }
    );
    let s = spec("  OVER part_of  ");
    assert_eq!(
        (s.rels.clone(), s.inverse, s.depth),
        (vec!["part_of".into()], false, 1)
    );
    // Commas need no spaces; keywords are any case.
    assert_eq!(spec("over a,b ,c Depth 16").rels, vec!["a", "b", "c"]);
    assert_eq!(spec("over a Depth 16").depth, MAX_DEPTH);
}

#[test]
fn a_bad_path_spec_is_refused_where_it_goes_wrong() {
    let cases: &[(&str, &str)] = &[
        ("", ""),
        ("covers", "covers"),
        ("over", ""),
        ("over , a", ","),
        ("over a,", ""),
        ("over a, , b", ","),
        ("over step2", "step2"),
        ("over id:x", "id:x"),
        ("over a depth 0", "0"),
        ("over a depth 17", "17"),
        ("over a depth", ""),
        ("over a depth x", "x"),
        ("over a depth 2 inverse", "inverse"),
        ("over a b", "b"),
        ("over inverse", "inverse"),
        ("over a inverse inverse", "inverse"),
    ];
    for (text, at) in cases {
        let e = PathSpec::parse(text).expect_err(text);
        assert_eq!(&text[e.start..e.end], *at, "{text:?}: {e:?}");
        assert!(!e.message.is_empty());
    }
}

// ---- the walk ----

/// a -> b -> c -> a (a cycle), c -> d, d -> d (a self loop), a -> x over
/// another relation.
fn ring() -> Mem {
    Mem::default()
        .add("a", "has-step", "b", "body")
        .add("b", "has_step", "c", "property")
        .add("c", "HAS-STEP", "a", "body")
        .add("c", "has-step", "d", "continuation")
        .add("d", "has-step", "d", "body")
        .add("a", "covers", "x", "body")
}

#[test]
fn a_walk_follows_one_relation_by_its_match_key_within_its_depth() {
    let w = walk(
        &ring(),
        &spec("over has_step depth 2"),
        "a",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        ids(&w),
        vec![("b", 1), ("c", 2)],
        "x is another relation; d is 3 hops"
    );
    let p: Vec<String> = w.paths.iter().map(|p| hops(p)).collect();
    assert_eq!(p, vec!["a-has-step->b", "a-has-step->b b-has_step->c"]);
    assert!(!w.truncated);
}

#[test]
fn a_cycle_is_reported_never_walked_again() {
    let w = walk(
        &ring(),
        &spec("over has-step depth 16"),
        "a",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(ids(&w), vec![("b", 1), ("c", 2), ("d", 3)]);
    assert_eq!(w.cycles, vec![vec!["a", "b", "c"], vec!["d"]]);
    // Simple paths: none returns to a node it has visited.
    for p in &w.paths {
        let mut seen = vec![p[0].src.clone()];
        for e in p {
            assert!(!seen.contains(&e.dst), "{}", hops(p));
            seen.push(e.dst.clone());
        }
    }
    assert_eq!(w.paths.len(), 3, "a-b, a-b-c, a-b-c-d");
}

#[test]
fn origins_narrow_the_edges_a_path_counts() {
    let s = spec("over has-step depth 4").with_origins(["body"]);
    let w = walk(&ring(), &s, "a", Limits::default()).unwrap();
    assert_eq!(ids(&w), vec![("b", 1)], "b -> c is a property edge");
    let s = spec("over has-step depth 4").with_origins(["body", "property"]);
    let w = walk(&ring(), &s, "a", Limits::default()).unwrap();
    assert_eq!(
        ids(&w),
        vec![("b", 1), ("c", 2)],
        "c -> d is a continuation edge"
    );
}

#[test]
fn inverse_walks_backwards_and_impact_is_the_reverse_closure() {
    let g = ring();
    let back = walk(
        &g,
        &spec("over has-step inverse depth 16"),
        "d",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(ids(&back), vec![("c", 1), ("b", 2), ("a", 3)]);
    // Edges keep their stored direction.
    assert_eq!(hops(&back.paths[0]), "c-has-step->d");
    let imp = impact(&g, &spec("over has-step depth 16"), "d", Limits::default()).unwrap();
    assert_eq!(imp, back);
    // Impact of an inverse spec is the forward walk.
    let fwd = impact(
        &g,
        &spec("over has-step inverse depth 16"),
        "a",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(ids(&fwd), vec![("b", 1), ("c", 2), ("d", 3)]);
}

#[test]
fn a_budget_breach_says_truncated_and_keeps_what_it_found() {
    // A complete graph on 6 nodes: many simple paths.
    let mut g = Mem::default();
    for a in 0..6 {
        for b in 0..6 {
            if a != b {
                g = g.add(&a.to_string(), "r", &b.to_string(), "body");
            }
        }
    }
    let lim = Limits {
        max_nodes: 10_000,
        max_paths: 7,
    };
    let w = walk(&g, &spec("over r depth 5"), "0", lim).unwrap();
    assert!(w.truncated);
    assert_eq!(w.paths.len(), 7);
    assert_eq!(
        w.reached.len(),
        5,
        "the reachable set is not cut by the path budget"
    );
    let lim = Limits {
        max_nodes: 2,
        max_paths: 1_000,
    };
    let w = walk(&g, &spec("over r depth 5"), "0", lim).unwrap();
    assert!(w.truncated);
    assert_eq!(w.reached.len(), 2, "{:?}", w.reached);
    // Every path ends at a node the walk reports: an edge to a node the
    // budget left out is not walked.
    for p in &w.paths {
        let last = &p.last().unwrap().dst;
        assert!(w.reached.iter().any(|(n, _)| n == last), "{}", hops(p));
    }
    assert!(!w.paths.is_empty());
}

#[test]
fn depth_is_bounded_however_the_spec_was_made() {
    let mut g = Mem::default();
    for i in 0..40 {
        g = g.add(&i.to_string(), "next", &(i + 1).to_string(), "body");
    }
    let sp = PathSpec {
        rels: vec!["next".into()],
        inverse: false,
        depth: u32::MAX,
        origins: vec![],
    };
    let w = walk(&g, &sp, "0", Limits::default()).unwrap();
    assert_eq!(w.reached.len(), MAX_DEPTH as usize);
    assert!(w.paths.iter().all(|p| p.len() <= MAX_DEPTH as usize));
}

#[test]
fn a_backend_that_cannot_see_relation_types_refuses() {
    let kb = KnowledgeBase::new();
    let e = walk(&kb, &spec("over covers"), "a", Limits::default()).unwrap_err();
    assert!(matches!(e, TraverseError::Untyped), "{e}");
    let e = impact(&kb, &spec("over covers"), "a", Limits::default()).unwrap_err();
    assert!(matches!(e, TraverseError::Untyped), "{e}");
}

// ---- the store gives each edge its origin ----

/// A parent with a body edge, a property edge and a continuation edge, and
/// a step node with a body edge of its own.
fn proc_store() -> (tempfile::TempDir, CozoKbStore, [&'static str; 3]) {
    let p = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";
    let c = "b7e0d3f2-9c4a-4e1b-8f6d-2a5c9e8b1d22";
    let u = "d9e8f7a6-5b4c-4d3e-8f2a-1b0c9d8e7f44";
    let file = format!(
        ":PROPERTIES:\n:ID: {p}\n:COVERS: [[id:goal][g]]\n:END:\n#+title: Proc\n\n\
         First [[id:step1?rel=has-step][one]].\n\
         * Child\n:PROPERTIES:\n:ID: {c}\n:END:\nChild text.\n\
         * Plain heading\nthen [[id:{u}?rel=has-step][u]].\n"
    );
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    for n in crate::org_ingest::parse_file(&file).nodes {
        store.insert_node(&n).unwrap();
    }
    store
        .insert_node(&Node::new(
            "step1",
            "S",
            NodeKind::Note,
            "Back to [[id:other][o]].",
        ))
        .unwrap();
    (tmp, store, [p, c, u])
}

#[test]
fn the_store_serves_body_property_and_continuation_edges_with_their_origin() {
    let (_tmp, store, [p, _c, u]) = proc_store();
    let out: Vec<(String, String, String)> = store
        .typed_edges_from(p)
        .unwrap()
        .into_iter()
        .map(|e| (e.dst, e.rel, e.origin))
        .collect();
    let has = |d: &str, r: &str, o: &str| out.contains(&(d.into(), r.into(), o.into()));
    assert!(has("goal", "covers", "property"), "{out:?}");
    assert!(has("step1", "has-step", "body"), "{out:?}");
    assert!(has(u, "has-step", "continuation"), "{out:?}");
    // The reverse read agrees with the forward one.
    let into: Vec<TypedEdge> = store.typed_edges_to(u).unwrap();
    assert!(
        into.iter()
            .any(|e| e.src == p && e.origin == "continuation"),
        "{into:?}"
    );

    let w = walk(&store, &spec("over has-step"), p, Limits::default()).unwrap();
    let mut got: Vec<&str> = w.reached.iter().map(|(n, _)| n.as_str()).collect();
    got.sort();
    let mut want = vec!["step1", u];
    want.sort();
    assert_eq!(got, want);
    let w = walk(
        &store,
        &spec("over has-step").with_origins(["body"]),
        p,
        Limits::default(),
    )
    .unwrap();
    assert_eq!(ids(&w), vec![("step1", 1)]);
    let w = impact(&store, &spec("over covers"), "goal", Limits::default()).unwrap();
    assert_eq!(ids(&w), vec![(p, 1)]);
}

#[test]
fn one_read_answers_every_hop_as_the_per_hop_reads_do() {
    let (_tmp, store, [p, c, u]) = proc_store();

    // One read, indexed both ways, answers every hop as the per-hop reads do.
    let ix = EdgeIndex::from_store(&store).unwrap();
    for n in [p, c, u, "step1", "goal", "other", "absent"] {
        assert_eq!(
            ix.out_edges(n).unwrap(),
            store.out_edges(n).unwrap(),
            "out of {n}"
        );
        assert_eq!(
            ix.in_edges(n).unwrap(),
            store.in_edges(n).unwrap(),
            "into {n}"
        );
    }
    for text in [
        "over has-step depth 4",
        "over covers inverse",
        "over references, has-step depth 3",
    ] {
        for from in [p, "goal", u] {
            let a = walk(&store, &spec(text), from, Limits::default()).unwrap();
            let b = walk(&ix, &spec(text), from, Limits::default()).unwrap();
            assert_eq!(a, b, "{text} from {from}");
            let c = walk_store(&store, &spec(text), from, Limits::default()).unwrap();
            assert_eq!(a, c, "{text} from {from}");
            let back = impact(&store, &spec(text), from, Limits::default()).unwrap();
            let d = impact_store(&store, &spec(text), from, Limits::default()).unwrap();
            assert_eq!(back, d, "impact {text} of {from}");
        }
    }
}

// ---- the walk against a brute-force oracle ----

fn graph() -> impl Strategy<Value = (Vec<(u8, u8, u8)>, u32, u8)> {
    (
        prop::collection::vec((0u8..7, 0u8..2, 0u8..7), 0..18),
        1u32..5,
        0u8..7,
    )
}

/// Every simple path from `start` of 1..=depth hops over rel 0, as edge
/// index lists; by exhaustive extension.
fn oracle_paths(edges: &[(u8, u8, u8)], start: u8, depth: u32) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut frontier: Vec<(u8, Vec<usize>, Vec<u8>)> = vec![(start, vec![], vec![start])];
    for _ in 0..depth {
        let mut next = Vec::new();
        for (at, path, seen) in &frontier {
            for (i, &(s, r, d)) in edges.iter().enumerate() {
                if s == *at && r == 0 && !seen.contains(&d) {
                    let mut p = path.clone();
                    p.push(i);
                    let mut v = seen.clone();
                    v.push(d);
                    out.push(p.clone());
                    next.push((d, p, v));
                }
            }
        }
        frontier = next;
    }
    out
}

/// Fewest hops from `start` to each node over rel 0, within `depth`.
fn oracle_dist(edges: &[(u8, u8, u8)], start: u8, depth: u32) -> BTreeMap<u8, u32> {
    let mut dist = BTreeMap::from([(start, 0u32)]);
    for d in 1..=depth {
        let at: Vec<u8> = dist
            .iter()
            .filter(|(_, &k)| k == d - 1)
            .map(|(&n, _)| n)
            .collect();
        for (s, r, t) in edges {
            if *r == 0 && at.contains(s) && !dist.contains_key(t) {
                dist.insert(*t, d);
            }
        }
    }
    dist
}

/// The cycles among the expanded nodes: mutual reachability inside the
/// subgraph they induce.
fn oracle_cycles(edges: &[(u8, u8, u8)], expanded: &BTreeSet<u8>) -> Vec<Vec<String>> {
    let inside: Vec<(u8, u8)> = edges
        .iter()
        .filter(|(s, r, d)| *r == 0 && expanded.contains(s) && expanded.contains(d))
        .map(|(s, _, d)| (*s, *d))
        .collect();
    // reach[x] = nodes reachable from x in one or more hops.
    let reach = |x: u8| {
        let mut seen = BTreeSet::new();
        let mut todo = vec![x];
        while let Some(n) = todo.pop() {
            for (s, d) in &inside {
                if *s == n && seen.insert(*d) {
                    todo.push(*d);
                }
            }
        }
        seen
    };
    let mut comps: BTreeSet<Vec<String>> = BTreeSet::new();
    for &x in expanded {
        let rx = reach(x);
        if !rx.contains(&x) {
            continue;
        }
        let mut c: Vec<String> = expanded
            .iter()
            .filter(|&&y| rx.contains(&y) && reach(y).contains(&x))
            .map(|y| y.to_string())
            .collect();
        c.sort();
        comps.insert(c);
    }
    comps.into_iter().collect()
}

proptest! {
    #[test]
    fn the_walk_agrees_with_a_brute_force_oracle((edges, depth, start) in graph()) {
        let mut g = Mem::default();
        let rel = |r: u8| if r == 0 { "has-step" } else { "covers" };
        for &(s, r, d) in &edges {
            g = g.add(&s.to_string(), rel(r), &d.to_string(), "body");
        }
        let sp = PathSpec { rels: vec!["has_step".into()], inverse: false, depth, origins: vec![] };
        let w = walk(&g, &sp, &start.to_string(), Limits::default()).unwrap();
        prop_assert!(!w.truncated);

        let dist = oracle_dist(&edges, start, depth);
        let mut want: Vec<(String, u32)> = dist
            .iter()
            .filter(|(&n, _)| n != start)
            .map(|(n, d)| (n.to_string(), *d))
            .collect();
        want.sort();
        let mut got = w.reached.clone();
        got.sort();
        prop_assert_eq!(got, want);
        // Breadth-first: the hop counts never go down.
        prop_assert!(w.reached.windows(2).all(|p| p[0].1 <= p[1].1));

        // Paths as multisets of hop strings; duplicate edges are distinct
        // rows in the oracle and one row each in a real store, so compare
        // as sets.
        let as_text = |p: &[TypedEdge]| hops(p);
        let got: BTreeSet<String> = w.paths.iter().map(|p| as_text(p)).collect();
        let want: BTreeSet<String> = oracle_paths(&edges, start, depth)
            .iter()
            .map(|p| {
                p.iter()
                    .map(|&i| format!("{}-has-step->{}", edges[i].0, edges[i].2))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        prop_assert_eq!(got, want);

        let expanded: BTreeSet<u8> =
            dist.iter().filter(|(_, &d)| d < depth).map(|(&n, _)| n).collect();
        prop_assert_eq!(w.cycles.clone(), oracle_cycles(&edges, &expanded));

        // Impact from any reached node finds the start again.
        if let Some((n, _)) = w.reached.first() {
            let back = impact(&g, &sp, n, Limits::default()).unwrap();
            prop_assert!(back.reached.iter().any(|(m, _)| *m == start.to_string()));
        }
    }
}
