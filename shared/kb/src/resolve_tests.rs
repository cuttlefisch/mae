//! D10: a KB's declared identity, and the one resolver under access. The
//! access tests are the attacker's: a KB the reader may not read is never
//! consulted, so nothing in it can change an answer.

use super::*;
use crate::NodeKind;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const U1: &str = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";
const U2: &str = "b7e0d3f2-9c4a-4e1b-8f6d-2a5c9e8b1d22";
const U3: &str = "c2d4e6f8-1a3b-4c5d-8e7f-9a0b1c2d3e33";

fn decl(id: &str, kb_id: Option<&str>) -> Node {
    let mut n = Node::new(id, "This KB", NodeKind::Note, "").with_kind_written(DECLARATION_KIND);
    if let Some(k) = kb_id {
        n.properties.insert("kb_id".into(), k.into());
    }
    n
}

// ---- the declaration ----

#[test]
fn a_kb_declares_its_identity_in_one_node() {
    let other = Node::new("x", "X", NodeKind::Note, "");
    assert_eq!(declaration_in([&other]), Ok(None), "no declaration: none");
    let d = decl(&format!("kb:{U1}"), Some(U1));
    assert_eq!(
        declaration_in([&other, &d]),
        Ok(Some(KbDeclaration {
            node_id: format!("kb:{U1}"),
            kb_id: U1.into()
        }))
    );
    // Upper-case hex and a differently written kind are the same declaration.
    let up = U1.to_ascii_uppercase();
    let mut d = decl(&format!("kb:{up}"), Some(&format!(" {up} ")));
    d.kind_written = Some("KB-Declaration".into());
    assert_eq!(declaration_in([&d]).unwrap().unwrap().kb_id, U1);
    // The kind index's own caseless key: a Kelvin sign is a K there too.
    d.kind_written = Some("\u{212A}B-DECLARATION".into());
    assert_eq!(declaration_in([&d]).unwrap().unwrap().kb_id, U1);
    // A node named kb:<uuid> that is not of the kind declares nothing.
    let mut n = Node::new(format!("kb:{U1}"), "N", NodeKind::Note, "");
    n.properties.insert("kb_id".into(), U1.into());
    assert_eq!(declaration_in([&n]), Ok(None));
}

#[test]
fn a_declaration_that_cannot_stand_says_why() {
    let id = format!("kb:{U1}");
    assert_eq!(
        declaration_in([&decl(&id, None)]),
        Err(DeclarationError::BadKbId { node: id.clone() })
    );
    for bad in [
        "",
        "not-a-uuid",
        &U1[..35],
        &format!("{U1}0"),
        &U1.replace('-', "_"),
        &U1.replacen('6', "g", 1),
    ] {
        assert_eq!(
            declaration_in([&decl(&id, Some(bad))]),
            Err(DeclarationError::BadKbId { node: id.clone() }),
            "{bad:?}"
        );
    }
    for wrong in [
        format!("kb:{U2}"),
        U1.to_string(),
        "kb:".into(),
        "decl".into(),
    ] {
        assert_eq!(
            declaration_in([&decl(&wrong, Some(U1))]),
            Err(DeclarationError::IdMismatch {
                node: wrong.clone(),
                kb_id: U1.into()
            }),
            "{wrong}"
        );
    }
    let (a, b) = (
        decl(&format!("kb:{U2}"), Some(U2)),
        decl(&format!("kb:{U1}"), Some(U1)),
    );
    assert_eq!(
        declaration_in([&a, &b]),
        Err(DeclarationError::Several(vec![
            format!("kb:{U1}"),
            format!("kb:{U2}")
        ]))
    );
}

#[test]
fn the_store_finds_its_declaration_through_the_kind_index() {
    let tmp = tempfile::tempdir().unwrap();
    let store = crate::CozoKbStore::open(tmp.path().join("kb")).unwrap();
    store
        .insert_node(&Node::new("n", "N", NodeKind::Note, ""))
        .unwrap();
    assert_eq!(store.kb_declaration().unwrap(), Ok(None));
    // Written as a file declares it, through ingest.
    let file = format!(
        ":PROPERTIES:\n:ID: kb:{U1}\n:KIND: kb-declaration\n:KB_ID: {U1}\n:END:\n#+title: Shop\n"
    );
    for n in crate::org_ingest::parse_file(&file).nodes {
        store.insert_node(&n).unwrap();
    }
    assert_eq!(
        store.ids_of_kind("KB-DECLARATION").unwrap(),
        vec![format!("kb:{U1}")]
    );
    assert_eq!(
        store.kb_declaration().unwrap(),
        Ok(Some(KbDeclaration {
            node_id: format!("kb:{U1}"),
            kb_id: U1.into()
        }))
    );
    store
        .insert_node(&decl(&format!("kb:{U2}"), Some(U2)))
        .unwrap();
    assert!(matches!(
        store.kb_declaration().unwrap(),
        Err(DeclarationError::Several(_))
    ));
}

// ---- the resolver ----

/// A KB's nodes, or one that fails (unavailable), or one that must never be
/// asked (a KB the reader may not read).
enum Kb {
    /// Its nodes, and the anchors its nodes claim (anchor -> claimants).
    Has(BTreeSet<String>, BTreeMap<String, Vec<String>>),
    Fails,
    // Held only to say what the reader may not see; never read.
    Never(#[allow(dead_code)] BTreeSet<String>),
}

impl NodeExists for Kb {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        match self {
            Kb::Has(s, _) if s.contains(id) => Ok(AnchorLookup::NotAnchor),
            Kb::Has(_, anchors) => Ok(match anchors.get(id).map(Vec::as_slice) {
                Some([one]) => AnchorLookup::Node(one.clone()),
                Some(many) if many.len() > 1 => AnchorLookup::Ambiguous(many.to_vec()),
                _ => AnchorLookup::None,
            }),
            Kb::Fails => Err(KbStoreError::Storage("unavailable".into())),
            Kb::Never(_) => panic!("an unreadable KB was consulted for {id}"),
        }
    }
}

fn has(ids: &[&str]) -> Kb {
    anchored(ids, &[])
}

/// A KB with `ids`, whose nodes claim `anchors` (anchor, claimants).
fn anchored(ids: &[&str], anchors: &[(&str, &[&str])]) -> Kb {
    Kb::Has(
        ids.iter().map(|s| s.to_string()).collect(),
        anchors
            .iter()
            .map(|(a, by)| (a.to_string(), by.iter().map(|s| s.to_string()).collect()))
            .collect(),
    )
}

fn never(ids: &[&str]) -> Kb {
    Kb::Never(ids.iter().map(|s| s.to_string()).collect())
}

fn entry<'a>(name: &str, kb_id: Option<&str>, nodes: &'a Kb) -> ResolverKb<'a> {
    ResolverKb {
        name: name.into(),
        kb_id: kb_id.map(Into::into),
        nodes,
    }
}

fn ok(kb: &str, id: &str) -> Resolution {
    Resolution::Resolved {
        kb: kb.into(),
        id: id.into(),
        anchor: None,
    }
}

#[test]
fn unqualified_targets_resolve_in_their_own_kb_first_then_once_elsewhere() {
    let (own, a, b) = (has(&["x", "y"]), has(&["x", "z", "w"]), has(&["w"]));
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![
            entry("own", Some(U1), &own),
            entry("b", Some(U3), &b),
            entry("a", Some(U2), &a),
        ],
        &readable,
    )
    .unwrap();
    assert_eq!(
        r.resolve("own", "x", None),
        ok("own", "x"),
        "own KB wins, with no report"
    );
    assert_eq!(r.resolve("own", "z", None), ok("a", "z"));
    assert_eq!(
        r.resolve("own", "w", None),
        Resolution::Ambiguous {
            kbs: vec!["a".into(), "b".into()]
        }
    );
    assert_eq!(r.resolve("own", "nowhere", None), Resolution::Dangling);
    // From another KB, "its own" is that KB.
    assert_eq!(r.resolve("a", "x", None), ok("a", "x"));
    assert_eq!(r.resolve("b", "y", None), ok("own", "y"));
}

fn at(kb: &str, node: &str, anchor: &str) -> Resolution {
    Resolution::Resolved {
        kb: kb.into(),
        id: node.into(),
        anchor: Some(anchor.into()),
    }
}

#[test]
fn an_anchor_resolves_to_the_node_that_holds_it_in_any_kb_and_qualified() {
    let own = anchored(&["n"], &[("step:1", &["n"])]);
    let other = anchored(&["m"], &[("step:2", &["m"])]);
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![
            entry("own", Some(U1), &own),
            entry("other", Some(U2), &other),
        ],
        &readable,
    )
    .unwrap();
    assert_eq!(r.resolve("own", "step:1", None), at("own", "n", "step:1"));
    assert_eq!(r.resolve("own", "step:2", None), at("other", "m", "step:2"));
    assert_eq!(
        r.resolve("own", "step:2", Some(U2)),
        at("other", "m", "step:2")
    );
    assert_eq!(r.resolve("own", "step:1", Some(U2)), Resolution::Dangling);
    assert_eq!(
        r.resolve("own", "n", None),
        ok("own", "n"),
        "a node is itself"
    );
}

/// ADR-121 D10, decision (a): every kind of anchor conflict resolves to
/// nothing and says why; none is settled by picking a claimant or a KB.
#[test]
fn every_kind_of_anchor_conflict_resolves_to_nothing_and_is_reported() {
    let own = anchored(
        &["n1", "n2", "shadow"],
        &[("twice", &["n1", "n2"]), ("shadow", &["n1"])],
    );
    // Another KB holds "twice" as a node: the own KB's conflict must not be
    // passed on to it, which would pick it.
    let a = anchored(&["twice", "split"], &[("both", &["m1", "m2"])]);
    let b = anchored(&["b1"], &[("split", &["b1"])]);
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![
            entry("own", Some(U1), &own),
            entry("a", Some(U2), &a),
            entry("b", Some(U3), &b),
        ],
        &readable,
    )
    .unwrap();
    let two_in = |kb: &str, n: [&str; 2]| Resolution::AmbiguousAnchor {
        kb: kb.into(),
        nodes: n.iter().map(|s| s.to_string()).collect(),
    };
    // Two nodes of its own KB claim it.
    assert_eq!(r.resolve("own", "twice", None), two_in("own", ["n1", "n2"]));
    // Two nodes of the one other KB that holds it claim it.
    assert_eq!(r.resolve("own", "both", None), two_in("a", ["m1", "m2"]));
    // Qualified to that KB: the same, not a pick.
    assert_eq!(
        r.resolve("own", "both", Some(U2)),
        two_in("a", ["m1", "m2"])
    );
    // A node in one other KB and an anchor in another: two KBs hold it.
    assert_eq!(
        r.resolve("own", "split", None),
        Resolution::Ambiguous {
            kbs: vec!["a".into(), "b".into()]
        }
    );
    // A node's own id that a body also claims: the node, never the anchor.
    assert_eq!(r.resolve("own", "shadow", None), ok("own", "shadow"));
}

/// A lookup by id alone never consults a KB the reader may not read
/// (`never` panics if asked), and an anchor it holds does not count.
#[test]
fn a_lookup_by_id_alone_skips_an_unreadable_kb() {
    let open = anchored(&["n"], &[("part:1", &["n"])]);
    let hidden = never(&["part:1", "secret"]);
    let readable = |kb: &str| kb != "hidden";
    let r = Resolver::new(
        vec![
            entry("open", Some(U1), &open),
            entry("hidden", Some(U2), &hidden),
        ],
        &readable,
    )
    .unwrap();
    assert_eq!(r.resolve_anywhere("part:1"), at("open", "n", "part:1"));
    assert_eq!(r.resolve_anywhere("secret"), Resolution::Dangling);
}

/// The resolver over a real store reads the anchor index: a headline id
/// resolves to its node, stops resolving when the headline goes, and two
/// claimants resolve to nothing.
#[test]
fn the_resolver_reads_a_stores_anchor_index() {
    let tmp = tempfile::tempdir().unwrap();
    let store = crate::CozoKbStore::open(tmp.path().join("kb")).unwrap();
    let with = |id: &str, anchor: &str| {
        Node::new(
            id,
            "T",
            NodeKind::Note,
            format!("Intro.\n* Part\n:PROPERTIES:\n:ID: {anchor}\n:END:\nText.\n"),
        )
    };
    store.insert_node(&with("n1", "part:a")).unwrap();
    let readable = |_: &str| true;
    let resolve = |id: &str| {
        let kb = ResolverKb {
            name: "kb".into(),
            kb_id: Some(U1.into()),
            nodes: &store,
        };
        Resolver::new(vec![kb], &readable)
            .unwrap()
            .resolve("kb", id, None)
    };
    assert_eq!(resolve("part:a"), at("kb", "n1", "part:a"));
    store.insert_node(&with("n2", "part:a")).unwrap();
    assert_eq!(
        resolve("part:a"),
        Resolution::AmbiguousAnchor {
            kb: "kb".into(),
            nodes: vec!["n1".into(), "n2".into()]
        }
    );
    store.insert_node(&with("n2", "part:b")).unwrap();
    store
        .insert_node(&Node::new("n1", "T", NodeKind::Note, "No parts."))
        .unwrap();
    assert_eq!(resolve("part:a"), Resolution::Dangling);
    assert_eq!(resolve("part:b"), at("kb", "n2", "part:b"));
}

#[test]
fn qualified_targets_name_a_kb_by_its_declared_identity() {
    let (own, a) = (has(&["x"]), has(&["x"]));
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![entry("own", Some(U1), &own), entry("a", Some(U2), &a)],
        &readable,
    )
    .unwrap();
    assert_eq!(
        r.resolve("own", "x", Some(U2)),
        ok("a", "x"),
        "qualified beats own-first"
    );
    assert_eq!(
        r.resolve("own", "x", Some(&U2.to_ascii_uppercase())),
        ok("a", "x")
    );
    assert_eq!(r.resolve("own", "x", Some(U1)), ok("own", "x"));
    assert_eq!(r.resolve("own", "gone", Some(U2)), Resolution::Dangling);
    // An identity no KB here declares, or no identity at all.
    assert_eq!(r.resolve("own", "x", Some(U3)), Resolution::Unresolvable);
    assert_eq!(
        r.resolve("own", "x", Some("a")),
        Resolution::Unresolvable,
        "a name is not an identity"
    );
}

#[test]
fn an_unreadable_kb_is_unresolvable_whether_the_node_exists_or_not() {
    // Never(..) panics if asked: the reader's answer cannot depend on it.
    let (own, secret_has, secret_lacks, gone) = (has(&["x"]), never(&["s"]), never(&[]), Kb::Fails);
    let readable = |kb: &str| !kb.starts_with("secret");
    let r = Resolver::new(
        vec![
            entry("own", Some(U1), &own),
            entry("secret-has", Some(U2), &secret_has),
            entry("secret-lacks", Some(U3), &secret_lacks),
        ],
        &readable,
    )
    .unwrap();
    let exists = r.resolve("own", "s", Some(U2));
    let missing = r.resolve("own", "s", Some(U3));
    let unknown = r.resolve("own", "s", Some("00000000-0000-4000-8000-000000000000"));
    assert_eq!(exists, Resolution::Unresolvable);
    assert_eq!(
        (&exists, &exists),
        (&missing, &unknown),
        "identical: no existence oracle"
    );
    // Unqualified, an unreadable KB is not looked in: dangling, never "there".
    assert_eq!(r.resolve("own", "s", None), Resolution::Dangling);

    // A readable KB that is unavailable answers as an unreadable one does.
    let readable_all = |_: &str| true;
    let r = Resolver::new(
        vec![entry("own", Some(U1), &own), entry("gone", Some(U2), &gone)],
        &readable_all,
    )
    .unwrap();
    assert_eq!(r.resolve("own", "s", Some(U2)), Resolution::Unresolvable);
}

#[test]
fn an_unavailable_kb_keeps_one_match_from_counting_as_exactly_one() {
    let (own, a, b, gone) = (has(&[]), has(&["x", "y"]), has(&["y"]), Kb::Fails);
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![
            entry("own", None, &own),
            entry("a", None, &a),
            entry("b", None, &b),
            entry("gone", None, &gone),
        ],
        &readable,
    )
    .unwrap();
    assert_eq!(
        r.resolve("own", "x", None),
        Resolution::Unresolvable,
        "gone may hold x too"
    );
    assert_eq!(
        r.resolve("own", "y", None),
        Resolution::Ambiguous {
            kbs: vec!["a".into(), "b".into()]
        }
    );
    assert_eq!(
        r.resolve("own", "z", None),
        Resolution::Unresolvable,
        "gone may hold z"
    );
    // Its own KB unavailable, unreadable or unknown: nothing is resolved.
    let r2 = Resolver::new(
        vec![entry("own", None, &gone), entry("a", None, &a)],
        &readable,
    )
    .unwrap();
    assert_eq!(r2.resolve("own", "x", None), Resolution::Unresolvable);
    assert_eq!(r.resolve("nobody", "x", None), Resolution::Unresolvable);
    let not_own = |kb: &str| kb != "own";
    let r3 = Resolver::new(
        vec![entry("own", None, &own), entry("a", None, &a)],
        &not_own,
    )
    .unwrap();
    assert_eq!(r3.resolve("own", "x", None), Resolution::Unresolvable);
}

#[test]
fn two_kbs_declaring_one_identity_are_refused_with_both_named() {
    let (a, b, c) = (has(&[]), has(&[]), has(&[]));
    let readable = |_: &str| true;
    let e = Resolver::new(
        vec![
            entry("copy", Some(&U1.to_ascii_uppercase()), &b),
            entry("orig", Some(U1), &a),
            entry("c", Some(U2), &c),
        ],
        &readable,
    )
    .err()
    .expect("same identity refused");
    assert_eq!(
        e,
        SameIdentity {
            kb_id: U1.into(),
            first: "copy".into(),
            second: "orig".into()
        }
    );
    let msg = e.to_string();
    assert!(
        msg.contains("copy") && msg.contains("orig") && msg.contains(U1),
        "{msg}"
    );
    // Undeclared KBs never collide.
    assert!(Resolver::new(vec![entry("a", None, &a), entry("b", None, &b)], &readable).is_ok());
}

#[test]
fn an_unreadable_kb_sharing_an_identity_is_neither_named_nor_an_error() {
    let (mine, secret) = (has(&["x"]), never(&["x"]));
    let readable = |kb: &str| kb != "secret";
    let r = Resolver::new(
        vec![
            entry("secret", Some(U1), &secret),
            entry("mine", Some(U1), &mine),
        ],
        &readable,
    )
    .expect("an unreadable KB cannot make the resolver fail");
    assert_eq!(r.resolve("mine", "x", Some(U1)), ok("mine", "x"));
    assert_eq!(r.resolve("mine", "y", Some(U1)), Resolution::Dangling);
}

proptest! {
    /// Whatever an unreadable KB holds or declares, every answer is the
    /// same, refusals included: it is never consulted (`Never` panics), and
    /// replacing its content or its identity changes nothing.
    #[test]
    fn unreadable_content_never_changes_an_answer(
        held in prop::collection::vec(prop::collection::btree_set(0u8..6, 0..6), 4),
        other in prop::collection::vec(prop::collection::btree_set(0u8..6, 0..6), 4),
        held_ids in prop::collection::vec(prop::option::of(0usize..3), 4),
        other_ids in prop::collection::vec(prop::option::of(0usize..3), 4),
        readable in prop::collection::vec(any::<bool>(), 4),
        target in 0u8..6,
        qual in prop::option::of(0usize..3),
    ) {
        // Three identities for four KBs: collisions are drawn often.
        let pool = [U1, U2, U3];
        let names = ["k0", "k1", "k2", "k3"];
        let set = |s: &BTreeSet<u8>| s.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
        let can = |i: usize| i == 0 || readable[i];
        // k0 is the reader's own KB, readable; the others as drawn.
        let ok_read = |kb: &str| can(names.iter().position(|n| *n == kb).unwrap());
        let world = |content: &Vec<BTreeSet<u8>>, ids: &Vec<Option<usize>>| -> (Vec<Kb>, Vec<Option<&str>>) {
            let kbs = (0..4)
                .map(|i| if can(i) { Kb::Has(set(&content[i]), BTreeMap::new()) } else { Kb::Never(set(&content[i])) })
                .collect();
            (kbs, ids.iter().map(|o| o.map(|q| pool[q])).collect())
        };
        // The second world differs from the first only inside unreadable KBs.
        let pick = |a: &Vec<BTreeSet<u8>>, b: &Vec<BTreeSet<u8>>| -> Vec<BTreeSet<u8>> {
            (0..4).map(|i| if can(i) { a[i].clone() } else { b[i].clone() }).collect()
        };
        let pick_ids: Vec<Option<usize>> =
            (0..4).map(|i| if can(i) { held_ids[i] } else { other_ids[i] }).collect();
        let first = world(&held, &held_ids);
        let second = world(&pick(&held, &other), &pick_ids);
        let answer = |(kbs, ids): &(Vec<Kb>, Vec<Option<&str>>)| {
            Resolver::new((0..4).map(|i| entry(names[i], ids[i], &kbs[i])).collect(), &ok_read)
                .map(|r| r.resolve("k0", &target.to_string(), qual.map(|q| pool[q])))
        };
        prop_assert_eq!(answer(&first), answer(&second));
    }
}

/// `NodeSet` holds a KB read as nodes to the store's rules: a node's own id
/// is never its anchor, a node wins over an anchor of the same text, one
/// claimant resolves and two are a conflict.
#[test]
fn a_node_set_reads_anchors_from_its_nodes_by_the_stores_rules() {
    let part = |ids: &[&str]| -> String {
        ids.iter()
            .map(|id| format!("* P\n:PROPERTIES:\n:ID: {id}\n:END:\nT.\n"))
            .collect()
    };
    let nodes = vec![
        Node::new(
            "n1",
            "T",
            NodeKind::Note,
            part(&["n1", "a:1", "both", "n2"]),
        ),
        Node::new("n2", "T", NodeKind::Note, part(&["both"])),
    ];
    let set = NodeSet::from_nodes(&nodes);
    assert_eq!(set.locate("a:1").unwrap(), AnchorLookup::Node("n1".into()));
    assert_eq!(
        set.locate("both").unwrap(),
        AnchorLookup::Ambiguous(vec!["n1".into(), "n2".into()])
    );
    assert_eq!(
        set.locate("n2").unwrap(),
        AnchorLookup::NotAnchor,
        "a node wins"
    );
    assert_eq!(set.locate("n1").unwrap(), AnchorLookup::NotAnchor);
    assert_eq!(set.locate("none").unwrap(), AnchorLookup::None);
}
