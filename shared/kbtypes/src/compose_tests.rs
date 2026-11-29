//! ADR-121 T2b: composition. Pins resolve or are refused, never fall back;
//! an override is an explicit, reported `:REPLACES:`; a clash resolves to
//! nothing; every name a declaration uses resolves; and none of it depends
//! on the order the notes are given in.

use crate::*;
use proptest::prelude::*;

const SHOP: &str = include_str!("../../kb/tests/fixtures/kb-types/shop/type-shop-map.org");
const RUNBOOKS: &str = include_str!("../../kb/tests/fixtures/kb-types/runbooks/type-runbooks.org");
const BARE: &str = include_str!("../../kb/tests/fixtures/kb-types/partner2/type-bare.org");

/// A test-only native type: the real catalog is empty until ADR-121's
/// structure experiment fixes the first native type's content.
const TESTMAP_1: &str = "\
:PROPERTIES:
:ID: native:testmap
:KIND: kb-type
:TYPE_VERSION: 1
:MAP: in
:MAP_FACET: layer
:END:
#+title: Test map

* Vocabulary layer
:PROPERTIES:
:DECL: kind
:NAME: layer
:VOCABULARY: closed
:FACET: ordered
:END:
** Physical
:PROPERTIES:
:ID: layer:physical
:ORDER: 1
:END:
* Kind host
:PROPERTIES:
:DECL: kind
:NAME: host
:FACET_LAYER: layer:physical
:END:
* Relation runs-on
:PROPERTIES:
:DECL: relation
:NAME: runs-on
:DOMAIN: host
:RANGE: host
:END:
";

const CATALOG: &[NativeType] = &[NativeType {
    name: "testmap",
    version: 1,
    text: TESTMAP_1,
}];

/// A KB type note: `head` is extra file-level drawer lines; a note that sets
/// no `:MAP:` gets a tied one, so the tests below see only what they test.
fn note(id: &str, head: &str, body: &str) -> Reading {
    let map = if head.contains(":MAP:") {
        ""
    } else {
        ":MAP: tied\n:TIES_TO: type:elsewhere@1\n"
    };
    read(&format!(
        ":PROPERTIES:\n:ID: {id}\n:KIND: kb-type\n:TYPE_VERSION: 1\n{map}{head}:END:\n#+title: t\n\n{body}"
    ))
}

fn kind_decl(name: &str, extra: &str) -> String {
    format!("* Kind {name}\n:PROPERTIES:\n:DECL: kind\n:NAME: {name}\n{extra}:END:\n")
}

fn kinds_of(c: &Composition) -> Vec<ErrorAt> {
    c.errors
        .iter()
        .map(|e| ErrorAt {
            source: e.source.clone(),
            kind: e.error.kind,
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
struct ErrorAt {
    source: String,
    kind: DeclErrorKind,
}

fn at(source: &str, kind: DeclErrorKind) -> ErrorAt {
    ErrorAt {
        source: source.into(),
        kind,
    }
}

fn source_of(c: &Composition, kind: &str) -> String {
    match c.kind(kind) {
        NameMatch::Found(k) => k.source.clone(),
        other => panic!("{kind}: {other:?}"),
    }
}

#[test]
fn the_shop_map_composes_with_its_tied_runbooks_as_context() {
    let c = compose(&[read(SHOP)], &[read(RUNBOOKS)], &[]);
    assert_eq!(kinds_of(&c), vec![], "{:#?}", c.errors);
    assert!(!c.refused());
    assert_eq!(source_of(&c, "service"), "type:shop-map");
    assert_eq!(
        source_of(&c, "SERVICE"),
        "type:shop-map",
        "names compare through the match key"
    );
    assert!(
        matches!(c.kind("procedure"), NameMatch::Unknown),
        "context resolves names, never merges them"
    );
}

#[test]
fn without_its_context_the_map_names_a_kind_no_type_declares() {
    let c = compose(&[read(SHOP)], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:shop-map", DeclErrorKind::UnknownRef)]
    );
    assert!(
        c.errors[0].error.detail.contains("procedure"),
        "{:?}",
        c.errors[0]
    );
    assert!(c.refused());
}

#[test]
fn the_tied_runbooks_resolve_the_maps_facet_and_relation_through_context() {
    let c = compose(&[read(RUNBOOKS)], &[read(SHOP)], &[]);
    assert_eq!(kinds_of(&c), vec![], "{:#?}", c.errors);
    let alone = compose(&[read(RUNBOOKS)], &[], &[]);
    assert_eq!(
        kinds_of(&alone),
        vec![
            at("type:runbooks", DeclErrorKind::UnknownRef),
            at("type:runbooks", DeclErrorKind::UnknownRef)
        ],
        "both the facet `layer` and the relation `covers` are the map's: {:#?}",
        alone.errors
    );
}

#[test]
fn a_type_with_no_map_declaration_is_refused() {
    let c = compose(&[read(BARE)], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:bare", DeclErrorKind::MissingMap)]
    );
    let in_without_facet = note("type:a", ":MAP: in\n", "");
    let tied_without_target = note("type:b", ":MAP: tied\n", "");
    let c = compose(&[in_without_facet, tied_without_target], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![
            at("type:a", DeclErrorKind::MissingMapFacet),
            at("type:b", DeclErrorKind::MissingTiesTo)
        ]
    );
}

#[test]
fn a_native_type_composes_into_the_kbs_schema() {
    let kb = note(
        "type:mine",
        ":EXTENDS: native:testmap@1\n",
        &kind_decl("vm", ":FACET_LAYER: Physical\n"),
    );
    let c = compose(&[kb], &[], CATALOG);
    assert_eq!(kinds_of(&c), vec![], "{:#?}", c.errors);
    assert_eq!(source_of(&c, "host"), "native:testmap@1");
    assert_eq!(source_of(&c, "vm"), "type:mine");
    assert!(matches!(c.relation("runs-on"), NameMatch::Found(r) if r.source == "native:testmap@1"));
}

#[test]
fn a_pin_the_binary_lacks_is_refused_and_never_falls_back() {
    for pin in ["native:testmap@2", "native:service-map@1"] {
        let kb = note("type:mine", &format!(":EXTENDS: {pin}\n"), "");
        let c = compose(&[kb], &[], CATALOG);
        assert_eq!(
            kinds_of(&c),
            vec![at("type:mine", DeclErrorKind::UnknownPin)],
            "{pin}"
        );
        assert!(c.refused());
        assert!(
            matches!(c.kind("host"), NameMatch::Unknown),
            "{pin}: no fallback to @1"
        );
    }
    let kb = note("type:mine", ":EXTENDS: native:testmap@1\n", "");
    let c = compose(&[kb], &[], NATIVE_CATALOG);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:mine", DeclErrorKind::UnknownPin)],
        "the shipped catalog is empty until the first native type is decided"
    );
}

#[test]
fn a_kb_pin_must_name_the_version_the_kb_has() {
    let base = note("type:base", "", &kind_decl("host", ""));
    let ok = note("type:mine", ":EXTENDS: type:base@1\n", "");
    let wrong = note("type:other", ":EXTENDS: type:base@2\n", "");
    let c = compose(&[base, ok, wrong], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:other", DeclErrorKind::UnknownPin)]
    );
    assert!(
        c.errors[0].error.detail.contains("version 1"),
        "{:?}",
        c.errors[0]
    );
}

#[test]
fn overriding_an_inherited_declaration_without_replaces_is_a_clash() {
    let kb = note(
        "type:mine",
        ":EXTENDS: native:testmap@1\n",
        &kind_decl("Host", ""),
    );
    let c = compose(&[kb], &[], CATALOG);
    assert_eq!(
        kinds_of(&c),
        vec![
            at("native:testmap@1", DeclErrorKind::NameClash),
            // runs-on's domain and range name `host`, which now names nothing
            at("native:testmap@1", DeclErrorKind::AmbiguousRef),
            at("native:testmap@1", DeclErrorKind::AmbiguousRef),
            at("type:mine", DeclErrorKind::NameClash)
        ]
    );
    assert!(
        matches!(c.kind("host"), NameMatch::Ambiguous),
        "a clash resolves to neither"
    );
}

#[test]
fn replaces_overrides_explicitly_and_is_reported() {
    let kb = note(
        "type:mine",
        ":EXTENDS: native:testmap@1\n",
        &kind_decl(
            "host",
            ":REPLACES: native:testmap@1\n:FACET_LAYER: layer:physical\n",
        ),
    );
    let c = compose(&[kb], &[], CATALOG);
    assert_eq!(kinds_of(&c), vec![], "{:#?}", c.errors);
    assert_eq!(source_of(&c, "host"), "type:mine");
    assert_eq!(
        c.schema.replaced,
        vec![Replacement {
            class: DeclClass::Kind,
            name: "host".into(),
            by: "type:mine".into(),
            replaced: "native:testmap@1".into(),
        }]
    );
}

#[test]
fn replaces_must_name_an_extended_type_that_declares_the_name() {
    let not_extended = note(
        "type:a",
        "",
        &kind_decl("host", ":REPLACES: native:testmap@1\n"),
    );
    let not_declared = note(
        "type:b",
        ":EXTENDS: native:testmap@1\n",
        &kind_decl("rack", ":REPLACES: native:testmap@1\n"),
    );
    let c = compose(&[not_extended], &[], CATALOG);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:a", DeclErrorKind::ReplacesNothing)]
    );
    let c = compose(&[not_declared], &[], CATALOG);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:b", DeclErrorKind::ReplacesNothing)]
    );
}

#[test]
fn two_types_in_a_kb_that_declare_one_name_clash_through_the_match_key() {
    let a = note("type:a", "", &kind_decl("Ubicación", ""));
    let b = note("type:b", "", &kind_decl("UBICACIÓN", ""));
    let c = compose(&[a, b], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![
            at("type:a", DeclErrorKind::NameClash),
            at("type:b", DeclErrorKind::NameClash)
        ]
    );
    assert!(matches!(c.kind("ubicación"), NameMatch::Ambiguous));
    assert_eq!(c.schema.kinds, vec![]);
}

#[test]
fn an_extends_cycle_is_an_error_and_ends() {
    let a = note("type:a", ":EXTENDS: type:b@1\n", &kind_decl("x", ""));
    let b = note("type:b", ":EXTENDS: type:a@1\n", &kind_decl("y", ""));
    let c = compose(&[a, b], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![
            at("type:a", DeclErrorKind::ExtendsCycle),
            at("type:b", DeclErrorKind::ExtendsCycle)
        ],
        "every note in the cycle, whichever is read first"
    );
    assert_eq!(c.schema.kinds.len(), 2, "each keeps its own declarations");
    let me = note("type:me", ":EXTENDS: type:me@1\n", "");
    let c = compose(&[me], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![at("type:me", DeclErrorKind::ExtendsCycle)]
    );
}

#[test]
fn a_kb_note_cannot_take_a_native_name_or_another_notes_id() {
    let native = note("native:testmap", "", "");
    let c = compose(&[native], &[], CATALOG);
    assert_eq!(
        kinds_of(&c),
        vec![at("native:testmap", DeclErrorKind::ReservedName)]
    );
    let first = note("type:a", "", &kind_decl("x", ""));
    let second = note("type:a", "", &kind_decl("y", ""));
    let c = compose(&[first, second], &[], &[]);
    assert_eq!(
        kinds_of(&c),
        vec![
            at("type:a", DeclErrorKind::DuplicateTypeId),
            at("type:a", DeclErrorKind::DuplicateTypeId)
        ]
    );
    assert_eq!(
        c.schema.kinds,
        vec![],
        "neither note is the type: a tie, never a pick"
    );
}

#[test]
fn every_name_a_declaration_uses_must_resolve() {
    let body = [
        kind_decl("plain", ""),
        kind_decl("vm", ":FACET_LAYER: layer:virtual\n"),
        kind_decl("box", ":FACET_PLAIN: x\n"),
        kind_decl("disk", ":INCLUDES: hots\n"),
        "* Kind svc\n:PROPERTIES:\n:DECL: kind\n:NAME: svc\n:END:\n\
         | property | required | value          |\n|----------+----------+----------------|\n\
         | status   | yes      | ref(lifecyle)  |\n"
            .to_string(),
        "* Relation r\n:PROPERTIES:\n:DECL: relation\n:NAME: r\n:DOMAIN: vm\n:RANGE: nowhere\n:END:\n".to_string(),
        kind_decl("proc", ":DERIVED_FACET_LAYER: covers\n"),
    ]
    .concat();
    let kb = note("type:mine", ":EXTENDS: native:testmap@1\n", &body);
    let c = compose(&[kb], &[], CATALOG);
    let details: Vec<(DeclErrorKind, &str)> = c
        .errors
        .iter()
        .map(|e| (e.error.kind, e.error.detail.as_str()))
        .collect();
    let expect = [
        (DeclErrorKind::UnknownRef, "layer:virtual"),
        (DeclErrorKind::NotAVocabulary, "PLAIN"),
        (DeclErrorKind::UnknownRef, "hots"),
        (DeclErrorKind::UnknownRef, "lifecyle"),
        (DeclErrorKind::UnknownRef, "nowhere"),
        (DeclErrorKind::UnknownRef, "covers"),
    ];
    assert_eq!(details.len(), expect.len(), "{details:#?}");
    for (kind, word) in expect {
        assert!(
            details.iter().any(|(k, d)| *k == kind && d.contains(word)),
            "{kind:?} {word}: {details:#?}"
        );
    }
}

#[test]
fn a_value_id_is_declared_once_across_the_schema() {
    let vocab =
        "* Vocabulary tier\n:PROPERTIES:\n:DECL: kind\n:NAME: tier\n:VOCABULARY: closed\n:END:\n\
                 ** Physical\n:PROPERTIES:\n:ID: layer:physical\n:END:\n";
    let kb = note("type:mine", ":EXTENDS: native:testmap@1\n", vocab);
    let c = compose(&[kb], &[], CATALOG);
    assert_eq!(kinds_of(&c).len(), 1, "{:#?}", c.errors);
    assert_eq!(c.errors[0].error.kind, DeclErrorKind::NameClash);
}

/// Every catalog entry reads clean, is named as listed, and composes alone.
fn catalog_problems(catalog: &[NativeType]) -> Vec<String> {
    let mut out = Vec::new();
    for n in catalog {
        let r = read(n.text);
        let id = format!("{NATIVE_PREFIX}{}", n.name);
        if !r.errors.is_empty() || r.ty.id != id || r.ty.version != Some(n.version) {
            out.push(format!(
                "{id}@{}: {:?} {:?} {:?}",
                n.version, r.ty.id, r.ty.version, r.errors
            ));
        }
        let kb = note("type:probe", &format!(":EXTENDS: {id}@{}\n", n.version), "");
        let c = compose(&[kb], &[], catalog);
        if c.refused() {
            out.push(format!("{id}@{}: {:?}", n.version, c.errors));
        }
    }
    out
}

#[test]
fn every_native_type_in_the_catalog_is_well_formed() {
    assert_eq!(catalog_problems(NATIVE_CATALOG), Vec::<String>::new());
    assert_eq!(catalog_problems(CATALOG), Vec::<String>::new());
    let misnamed = [NativeType {
        name: "other",
        ..CATALOG[0]
    }];
    assert_eq!(catalog_problems(&misnamed).len(), 2, "the check can fail");
}

fn order_fixture() -> Vec<Reading> {
    vec![
        note(
            "type:a",
            ":EXTENDS: native:testmap@1\n",
            &kind_decl("host", ""),
        ),
        note(
            "type:b",
            ":EXTENDS: native:testmap@1\n",
            &kind_decl("vm", ":REPLACES: native:testmap@1\n"),
        ),
        note(
            "type:c",
            ":EXTENDS: type:a@1\n",
            &kind_decl("Ubicación", ""),
        ),
        note("type:d", "", &kind_decl("UBICACIÓN", "")),
        note(
            "type:e",
            ":EXTENDS: native:testmap@9\n",
            &kind_decl("rack", ":INCLUDES: vm\n"),
        ),
        note("type:f", ":EXTENDS: type:g@1\n", &kind_decl("f", "")),
        note(
            "type:g",
            ":EXTENDS: type:f@1 type:a@1\n",
            &kind_decl("g", ""),
        ),
        note("type:h", "", &kind_decl("h1", "")),
        note("type:h", "", &kind_decl("h2", "")),
    ]
}

/// Winning kinds with their sources, errors, clashing names and
/// replacements, each sorted.
type Decided = (
    Vec<(String, String)>,
    Vec<ErrorAt>,
    Vec<(DeclClass, String)>,
    Vec<(String, String)>,
);

/// What a composition decides, independent of display order.
fn decided(c: &Composition) -> Decided {
    let mut winners: Vec<(String, String)> = c
        .schema
        .kinds
        .iter()
        .map(|k| (k.item.decl.name.clone(), k.source.clone()))
        .collect();
    winners.sort();
    let mut errors = kinds_of(c);
    errors.sort();
    let mut ambiguous = c.schema.ambiguous.clone();
    ambiguous.sort();
    let mut replaced: Vec<(String, String)> = c
        .schema
        .replaced
        .iter()
        .map(|r| (r.name.clone(), r.by.clone()))
        .collect();
    replaced.sort();
    (winners, errors, ambiguous, replaced)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..Default::default() })]

    /// The notes' order decides nothing (D3: never by insertion order).
    #[test]
    fn composition_does_not_depend_on_note_order(order in Just((0..9usize).collect::<Vec<_>>()).prop_shuffle()) {
        let base = order_fixture();
        let expected = decided(&compose(&base, &[], CATALOG));
        let mut shuffled: Vec<Option<Reading>> = order_fixture().into_iter().map(Some).collect();
        let notes: Vec<Reading> = order.iter().map(|&i| shuffled[i].take().unwrap()).collect();
        prop_assert_eq!(decided(&compose(&notes, &[], CATALOG)), expected);
    }
}
