//! ADR-121 T2: the reader on the first-version fixture's type notes, label
//! resolution, and every malformed shape as a located error.

use crate::*;

const SHOP: &str = include_str!("../../kb/tests/fixtures/kb-types/shop/type-shop-map.org");
const RUNBOOKS: &str = include_str!("../../kb/tests/fixtures/kb-types/runbooks/type-runbooks.org");
const BARE: &str = include_str!("../../kb/tests/fixtures/kb-types/partner2/type-bare.org");
const VOCAB_OS: &str = include_str!("../../kb/tests/fixtures/kb-types/shop/vocab-os.org");

fn shop() -> KbType {
    let r = read(SHOP);
    assert_eq!(
        r.errors,
        Vec::new(),
        "the fixture's type note is well formed"
    );
    r.ty
}

fn kind<'a>(ty: &'a KbType, name: &str) -> &'a Kind {
    ty.kinds
        .iter()
        .find(|k| k.decl.name == name)
        .unwrap_or_else(|| panic!("no kind {name}"))
}

fn names<'a>(ds: impl IntoIterator<Item = &'a Decl>) -> Vec<&'a str> {
    ds.into_iter().map(|d| d.name.as_str()).collect()
}

#[test]
fn the_shop_note_reads_to_its_declarations() {
    let ty = shop();
    assert_eq!(ty.id, "type:shop-map");
    assert_eq!(ty.version, Some(1));
    assert_eq!(ty.map, Some(MapRole::In));
    assert_eq!(
        names(ty.kinds.iter().map(|k| &k.decl)),
        [
            "layer",
            "lifecycle",
            "proto",
            "decision-state",
            "os",
            "team",
            "host",
            "vm",
            "service",
            "flow",
            "allowance",
            "register",
            "decision-page"
        ]
    );
    assert_eq!(
        names(ty.relations.iter().map(|r| &r.decl)),
        [
            "hosted-on",
            "runs-on",
            "depends-on",
            "owned-by",
            "covers",
            "from",
            "to",
            "same-as",
            "allows"
        ]
    );
    assert_eq!(
        names(&ty.checks),
        [
            "service-runbook",
            "flow-network",
            "udp-apps",
            "host-review",
            "decision-state",
            "unique-flow",
            "public-to-ledger",
            "services-indexed",
            "patching-covers-active-hosts"
        ]
    );
    assert_eq!(names(&ty.views), ["hosts-by-status"]);
    assert_eq!(
        names(&ty.tests),
        ["what-checkout-runs-on", "what-depends-on-payments"]
    );
}

#[test]
fn a_kind_reads_its_schema_tables_facets_and_identity() {
    let ty = shop();
    let host = kind(&ty, "host");
    let keys: Vec<&str> = host.properties.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(
        keys,
        ["status", "os", "serial", "model", "asset_tag"],
        "row order is display order"
    );
    assert_eq!(
        host.properties[0].value,
        ValueType::Ref(vec!["lifecycle".into()])
    );
    assert!(host.properties[0].required && !host.properties[1].required);
    assert_eq!(
        host.implied_facets,
        [("LAYER".to_string(), "layer:physical".to_string())]
    );
    assert_eq!(
        host.identified_by,
        [
            vec!["serial".to_string(), "model".to_string()],
            vec!["asset_tag".to_string()]
        ]
    );
    let details = &host.field_tables[0];
    assert_eq!(details.name, "details");
    assert_eq!(
        details.rows[0].key, "Ubicación",
        "a non-ASCII field key as written"
    );
    assert_eq!(details.rows[1].value, ValueType::Date);

    let service = kind(&ty, "service");
    assert_eq!(
        service.properties[1].value,
        ValueType::Pattern("^[a-z][a-z0-9-]*$".into())
    );

    let flow = kind(&ty, "flow");
    let ports = &flow.record_tables[0];
    assert_eq!(ports.name, "ports");
    let cols: Vec<(&str, &ValueType)> = ports
        .rows
        .iter()
        .map(|r| (r.key.as_str(), &r.value))
        .collect();
    assert_eq!(
        cols,
        [
            ("proto", &ValueType::Ref(vec!["proto".into()])),
            ("port", &ValueType::Pattern("^[0-9]+(-[0-9]+)?$".into())),
            ("app", &ValueType::String),
        ]
    );
    assert_eq!(
        kind(&ty, "register").record_tables[0].rows[0].value,
        ValueType::RecordId
    );
    assert_eq!(
        kind(&ty, "vm").identified_by,
        [vec!["vm_id".to_string(), "hosted_on".to_string()]]
    );
}

#[test]
fn a_vocabulary_reads_its_values_order_and_aliases() {
    let ty = shop();
    let lifecycle = kind(&ty, "lifecycle");
    assert_eq!(lifecycle.vocabulary, Some(Openness::Closed));
    let values: Vec<(&str, &str, Option<i64>)> = lifecycle
        .values
        .iter()
        .map(|v| (v.id.as_str(), v.label.as_str(), v.order))
        .collect();
    assert_eq!(
        values,
        [
            ("lifecycle:planned", "Planned", Some(1)),
            ("lifecycle:active", "Active", Some(2)),
            ("lifecycle:retired", "Retired", Some(3)),
        ]
    );
    assert_eq!(lifecycle.values[1].aliases, ["live"]);
    assert!(kind(&ty, "layer").ordered_facet);
    let os = kind(&ty, "os");
    assert_eq!(os.vocabulary, Some(Openness::Open));
    assert!(
        os.values.is_empty(),
        "os's values live in the KB, not the type note"
    );
    assert_eq!(os.properties[0].value, ValueType::Date);
    assert!(kind(&ty, "host").vocabulary.is_none());
}

#[test]
fn a_relation_reads_its_domain_range_and_cardinality() {
    let ty = shop();
    let rel = |n: &str| ty.relations.iter().find(|r| r.decl.name == n).unwrap();
    let hosted = rel("hosted-on");
    assert_eq!(hosted.inverse.as_deref(), Some("hosts"));
    assert_eq!(
        (hosted.domain.clone(), hosted.range.clone()),
        (vec!["vm".into()], vec!["host".into()])
    );
    assert_eq!(
        hosted.cardinality,
        Some(Cardinality {
            min: 1,
            max: Some(1)
        })
    );
    assert_eq!(hosted.rules, ["not-up"]);
    assert_eq!(rel("owned-by").domain, ["host", "vm", "service"]);
    assert_eq!(
        rel("covers").cardinality,
        Some(Cardinality { min: 0, max: None })
    );
    assert_eq!(
        rel("allows").cardinality,
        Some(Cardinality {
            min: 2,
            max: Some(2)
        })
    );
    assert!(rel("from").inverse.is_none());
    assert_eq!(
        rel("from").decl.get("domain").unwrap().value,
        "flow",
        "keys compare ignoring case"
    );
}

#[test]
fn the_other_type_notes_read_their_map_role_and_pins() {
    let runbooks = read(RUNBOOKS);
    assert_eq!(runbooks.errors, Vec::new());
    assert_eq!(runbooks.ty.map, Some(MapRole::Tied));
    assert_eq!(
        runbooks.ty.ties_to,
        [Pin {
            name: "type:shop-map".into(),
            version: 1
        }]
    );
    let proc = &runbooks.ty.kinds[0];
    assert_eq!(
        proc.derived_facets,
        [("LAYER".to_string(), "covers".to_string())]
    );
    let bare = read(BARE);
    assert_eq!(bare.errors, Vec::new());
    assert_eq!(bare.ty.map, None, "a type that says nothing about the map");
    assert!(bare.ty.kinds.is_empty());
}

#[test]
fn a_label_resolves_id_first_then_label_then_alias() {
    let ty = shop();
    let values = &kind(&ty, "lifecycle").values;
    let id = |m: ValueMatch<'_>| match m {
        ValueMatch::Value(v) => Some(v.id.clone()),
        _ => None,
    };
    assert_eq!(
        id(resolve_value(values, "lifecycle:planned")).as_deref(),
        Some("lifecycle:planned")
    );
    assert_eq!(
        id(resolve_value(values, "[[id:lifecycle:retired][Gone]]")).as_deref(),
        Some("lifecycle:retired")
    );
    assert_eq!(
        id(resolve_value(values, "ACTIVE")).as_deref(),
        Some("lifecycle:active")
    );
    assert_eq!(
        id(resolve_value(values, "live")).as_deref(),
        Some("lifecycle:active"),
        "an alias"
    );
    assert_eq!(resolve_value(values, "dormant"), ValueMatch::Unknown);
    assert_eq!(
        resolve_value(values, "[[id:lifecycle:dormant]]"),
        ValueMatch::Unknown,
        "a link is an id, never a label"
    );

    // A label beats an alias, even when the alias is the other value's.
    let tiered = [
        VocabValue {
            id: "a".into(),
            label: "Live".into(),
            order: None,
            aliases: vec![],
            span: Default::default(),
        },
        VocabValue {
            id: "b".into(),
            label: "On".into(),
            order: None,
            aliases: vec!["live".into()],
            span: Default::default(),
        },
    ];
    assert_eq!(id(resolve_value(&tiered, "LIVE")).as_deref(), Some("a"));
}

/// The vocabulary values a KB holds as nodes (`:KIND: os`), as a caller
/// gathers them: id, heading, aliases.
fn os_values() -> Vec<VocabValue> {
    let doc = mae_org::parse(VOCAB_OS, &mae_org::ParseOptions::default());
    doc.headlines()
        .filter_map(|h| {
            let d = h.property_drawer()?;
            Some(VocabValue {
                id: d.get("ID")?,
                label: h.title(),
                order: None,
                aliases: d
                    .get("ALIASES")
                    .map_or(Vec::new(), |a| crate::read::aliases(&a)),
                span: mae_org::Span::of(h.syntax()),
            })
        })
        .collect()
}

#[test]
fn an_alias_two_values_share_is_ambiguous_never_picked() {
    let values = os_values();
    match resolve_value(&values, "Debian") {
        ValueMatch::Ambiguous(both) => {
            let ids: Vec<&str> = both.iter().map(|v| v.id.as_str()).collect();
            assert_eq!(ids, ["os:debian-13", "os:debian-13-slim"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        matches!(resolve_value(&values, "debian 13"), ValueMatch::Value(v) if v.id == "os:debian-13")
    );
}

#[test]
fn table_keys_compare_through_the_match_key() {
    assert!(key_matches("Ubicación", "UBICACIÓN"));
    assert!(
        key_matches("Ubicación", "Ubicacio\u{301}n"),
        "NFD as written"
    );
    assert!(key_matches("Straße", "STRASSE"));
    assert!(
        !key_matches("Ubicación", "Ubicacion"),
        "an accent is not case"
    );
}

/// A note with one of every malformed shape, each on its own headline.
const BROKEN: &str = "\
:PROPERTIES:
:ID: type:broken
:KIND: kb-type
:TYPE_VERSION: 0
:MAP: sideways
:EXTENDS: native:nothing
:END:
* Kind host
:PROPERTIES:
:DECL: kind
:NAME: host
:IDENTIFIED_BY: serial model
:END:
| property | required | value |
|----------+----------+-------|
| status   | maybe    | string |
| os       | no       | float |
| serial   | yes |
| model    | yes      | string | extra |
|!| yes | string |
* Kind Host
:PROPERTIES:
:DECL: kind
:END:
| colour | required | value |
|--------+----------+-------|
| x      | yes      | string |
* Vocabulary v
:PROPERTIES:
:DECL: kind
:NAME: v
:VOCABULARY: maybe
:END:
* Vocabulary w
:PROPERTIES:
:DECL: kind
:NAME: w
:VOCABULARY: closed
:END:
** A value with no id
:PROPERTIES:
:ORDER: first
:END:
* Relation r
:PROPERTIES:
:DECL: relation
:CARDINALITY: 3..1
:END:
* Strange
:PROPERTIES:
:DECL: widget
:END:
* Forgot the decl
:PROPERTIES:
:NAME: nothing
:END:
* Kind el
:PROPERTIES:
:DECL: kind
:END:
+---+---+
| a | b |
+---+---+
* Kind noheader
:PROPERTIES:
:DECL: kind
:END:
| property | required | value |
* Prose, which declares nothing
Some text.
";

#[test]
fn every_malformed_shape_is_a_located_error() {
    let r = read(BROKEN);
    let kinds: std::collections::BTreeSet<DeclErrorKind> =
        r.errors.iter().map(|e| e.kind).collect();
    use DeclErrorKind::*;
    for k in [
        BadVersion,
        BadMap,
        BadPin,
        BadIdentifiedBy,
        BadRequired,
        UnknownValueType,
        MissingCell,
        ExtraCell,
        SpecialRow,
        DuplicateName,
        UnknownTable,
        BadVocabulary,
        ValueWithoutId,
        BadOrder,
        BadCardinality,
        UnknownDecl,
        MissingDecl,
        TableEl,
        MissingHeader,
    ] {
        assert!(kinds.contains(&k), "{k:?} missing from {:#?}", r.errors);
    }
    for e in &r.errors {
        assert!(
            e.span.start <= e.span.end && (e.span.end as usize) <= BROKEN.len(),
            "{e:?}"
        );
    }
    // What is well formed is still read: the host kind keeps its good row.
    let host = r.ty.kinds.iter().find(|k| k.decl.name == "host").unwrap();
    assert!(host.properties.iter().any(|p| p.key == "model"));
    assert!(
        !host.properties.iter().any(|p| p.key == "status"),
        "a bad row is not read as good"
    );
}

#[test]
fn a_note_that_is_no_kb_type_is_refused_whole() {
    let r = read(":PROPERTIES:\n:ID: note:x\n:KIND: note\n:END:\n* Kind host\n:PROPERTIES:\n:DECL: kind\n:END:\n");
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.errors[0].kind, DeclErrorKind::NotAKbType);
    assert!(
        r.ty.kinds.is_empty(),
        "nothing in it is read as a declaration"
    );
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 256, ..Default::default() })]

    /// Any edit of a real type note reads without panicking, and every error
    /// points inside the text.
    #[test]
    fn an_edited_type_note_never_panics(at in 0usize..SHOP.len(), cut in 0usize..40, insert in "[|:*\\-+!#a-z \n]{0,12}") {
        let mut at = at.min(SHOP.len());
        while !SHOP.is_char_boundary(at) { at -= 1; }
        let mut end = (at + cut).min(SHOP.len());
        while !SHOP.is_char_boundary(end) { end -= 1; }
        let text = format!("{}{}{}", &SHOP[..at], insert, &SHOP[end..]);
        let r = read(&text);
        for e in &r.errors {
            proptest::prop_assert!((e.span.end as usize) <= text.len(), "{:?}", e);
        }
    }
}
