//! ADR-121 T2c: the tree the Scheme runtime turns into association lists, and
//! the writer `define-kb-type` uses. A tree reads back as written or is
//! refused; nothing is injected and no read error is dropped.

use crate::*;
use proptest::prelude::*;

const SHOP: &str = include_str!("../../kb/tests/fixtures/kb-types/shop/type-shop-map.org");

fn s(x: &str) -> Tree {
    Tree::Str(x.into())
}

fn list(xs: Vec<Tree>) -> Tree {
    Tree::List(xs)
}

fn assoc(e: Vec<(&str, Tree)>) -> Tree {
    Tree::Assoc(e.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn strs(xs: &[&str]) -> Tree {
    list(xs.iter().map(|x| s(x)).collect())
}

/// One small type, in the tree's canonical key order.
fn sample() -> Tree {
    assoc(vec![
        ("id", s("type:sample")),
        ("version", Tree::Int(1)),
        ("title", s("A sample type")),
        (
            "props",
            assoc(vec![("MAP", s("in")), ("MAP_FACET", s("tier"))]),
        ),
        (
            "kinds",
            list(vec![
                assoc(vec![
                    ("name", s("tier")),
                    (
                        "props",
                        assoc(vec![("VOCABULARY", s("closed")), ("FACET", s("ordered"))]),
                    ),
                    ("tables", list(vec![])),
                    (
                        "values",
                        list(vec![assoc(vec![
                            ("id", s("tier:front")),
                            ("label", s("Front")),
                            ("order", Tree::Int(1)),
                            ("aliases", strs(&["edge", "the front"])),
                        ])]),
                    ),
                ]),
                assoc(vec![
                    ("name", s("box")),
                    ("props", assoc(vec![("FACET_TIER", s("tier:front"))])),
                    (
                        "tables",
                        list(vec![assoc(vec![
                            ("header", strs(&["property", "required", "value"])),
                            (
                                "rows",
                                list(vec![
                                    strs(&["status", "yes", "string"]),
                                    strs(&["code", "no", "pattern(^a|b$)"]),
                                ]),
                            ),
                        ])]),
                    ),
                ]),
            ]),
        ),
        (
            "relations",
            list(vec![assoc(vec![
                ("name", s("feeds")),
                (
                    "props",
                    assoc(vec![("DOMAIN", s("box")), ("RANGE", s("box"))]),
                ),
                ("tables", list(vec![])),
            ])]),
        ),
        ("checks", list(vec![])),
        ("views", list(vec![])),
        ("tests", list(vec![])),
    ])
}

const SAMPLE_ORG: &str = "\
:PROPERTIES:
:ID: type:sample
:KIND: kb-type
:TYPE_VERSION: 1
:MAP: in
:MAP_FACET: tier
:END:
#+title: A sample type

* Vocabulary tier
:PROPERTIES:
:DECL: kind
:NAME: tier
:VOCABULARY: closed
:FACET: ordered
:END:
** Front
:PROPERTIES:
:ID: tier:front
:ORDER: 1
:ALIASES: edge \"the front\"
:END:

* Kind box
:PROPERTIES:
:DECL: kind
:NAME: box
:FACET_TIER: tier:front
:END:
| property | required | value                |
|----------+----------+----------------------|
| status   | yes      | string               |
| code     | no       | pattern(^a\\vert{}b$) |

* Relation feeds
:PROPERTIES:
:DECL: relation
:NAME: feeds
:DOMAIN: box
:RANGE: box
:END:
";

#[test]
fn a_tree_writes_the_golden_note_and_reads_back_to_itself() {
    let t = sample();
    let org = tree_to_org(&t).expect("the sample is writable");
    assert_eq!(org, SAMPLE_ORG);
    let r = from_tree(&t).unwrap();
    assert_eq!(r.errors, vec![], "the sample is a well-formed type");
    assert_eq!(to_tree(&r.ty), t);
    let k = r.ty.kinds.iter().find(|k| k.decl.name == "box").unwrap();
    assert_eq!(
        k.properties[1].value,
        ValueType::Pattern("^a|b$".into()),
        "`|` before a letter is written \\vert{{}} and read back as `|`"
    );
}

#[test]
fn the_real_shop_note_round_trips_through_the_writer() {
    let first = read(SHOP);
    assert_eq!(first.errors, vec![]);
    let again = read(&to_org(&first.ty));
    assert_eq!(again.errors, vec![]);
    assert_eq!(to_tree(&again.ty), to_tree(&first.ty));
    assert!(
        matches!(&to_tree(&first.ty), Tree::Assoc(e) if e.iter().any(|(k, v)| k == "title" && *v == s("Shop map")))
    );
}

#[test]
fn read_errors_are_in_the_tree_with_stable_codes() {
    let text =
        ":PROPERTIES:\n:ID: type:x\n:KIND: kb-type\n:TYPE_VERSION: 1\n:EXTENDS: nope\n:END:\n";
    let r = read(text);
    let Tree::Assoc(e) = reading_to_tree(&r) else {
        panic!()
    };
    let errors = &e.iter().find(|(k, _)| k == "errors").unwrap().1;
    let Tree::List(errors) = errors else { panic!() };
    assert_eq!(errors.len(), 1);
    let Tree::Assoc(err) = &errors[0] else {
        panic!()
    };
    assert_eq!(err[0], ("code".to_string(), s("bad-pin")));
    let start = text.find(":EXTENDS:").unwrap() as i64;
    assert_eq!(err[2], ("start".to_string(), Tree::Int(start)));
    let from = from_tree(&reading_to_tree(&r)).expect("a tree with errors is still writable");
    assert_eq!(
        from.errors.iter().map(|e| e.kind).collect::<Vec<_>>(),
        vec![DeclErrorKind::BadPin]
    );
}

#[test]
fn every_error_code_is_distinct_kebab_case() {
    use DeclErrorKind::*;
    let all = [
        NotAKbType,
        MissingId,
        BadVersion,
        BadPin,
        BadMap,
        MissingDecl,
        UnknownDecl,
        MissingName,
        DuplicateName,
        SpecialRow,
        TableEl,
        MissingHeader,
        UnknownTable,
        UnknownColumn,
        MissingColumn,
        MissingCell,
        ExtraCell,
        BadTable,
        BadRequired,
        BadClaim,
        ReservedClaim,
        UnknownValueType,
        BadCardinality,
        BadIdentifiedBy,
        BadVocabulary,
        ValueWithoutId,
        MisplacedDrawer,
        BadOrder,
        UnknownPin,
        ExtendsCycle,
        DuplicateTypeId,
        ReservedName,
        NameClash,
        ReplacesNothing,
        UnknownRef,
        AmbiguousRef,
        NotAVocabulary,
        MissingMap,
        MissingMapFacet,
        MissingTiesTo,
    ];
    let codes: std::collections::HashSet<&str> = all.iter().map(|k| k.code()).collect();
    assert_eq!(codes.len(), all.len());
    assert!(codes
        .iter()
        .all(|c| c.chars().all(|c| c.is_ascii_lowercase() || c == '-')));
    assert_eq!(ExtendsCycle.code(), "extends-cycle");
    assert_eq!(NotAKbType.code(), "not-a-kb-type");
}

/// Replace the value at `path` (keys and list indexes) in `t`.
fn set(t: &mut Tree, path: &[&str], v: Tree) {
    let mut at = t;
    for p in path {
        at = match at {
            Tree::Assoc(e) => match e.iter().position(|(k, _)| k == p) {
                Some(i) => &mut e[i].1,
                None => {
                    e.push((p.to_string(), Tree::List(vec![])));
                    &mut e.last_mut().unwrap().1
                }
            },
            Tree::List(xs) => &mut xs[p.parse::<usize>().unwrap()],
            _ => panic!("{p}"),
        };
    }
    *at = v;
}

#[test]
fn a_tree_that_would_not_read_back_is_refused_where_it_differs() {
    let cases: Vec<(&[&str], Tree, &str)> = vec![
        (
            &["kinds", "0", "values", "0", "label"],
            s("Front :tag:"),
            "kinds[0].values[0].label",
        ),
        (
            &["kinds", "0", "values", "0", "label"],
            s("TODO Front"),
            "kinds[0].values[0].label",
        ),
        (
            &["kinds", "1", "tables", "0", "rows", "0", "0"],
            s("#"),
            "kinds[1].tables[0].rows",
        ),
        (
            &["kinds", "1", "tables", "0", "rows", "0", "2"],
            s("a\\vert b"),
            "kinds[1].tables[0].rows[0][2]",
        ),
        (
            &["relations", "0", "props", "RANGE"],
            s("box\n:EXTRA: x"),
            "relations[0].props.RANGE",
        ),
        (&["props", "MAPS"], s(" padded "), "props.MAPS"),
    ];
    for (path, value, want) in cases {
        let mut t = sample();
        set(&mut t, path, value.clone());
        let e = tree_to_org(&t).expect_err(&format!("{path:?} = {value:?}"));
        assert!(e.path.starts_with(want), "{path:?} = {value:?}: {e}");
    }
}

#[test]
fn a_tree_of_the_wrong_shape_is_refused_with_its_path() {
    let cases: Vec<(&[&str], Tree, &str)> = vec![
        (&["props", "ÜBER"], s("x"), "props.ÜBER"),
        (&["props", "KIND"], s("note"), "props.KIND"),
        (
            &["kinds", "1", "props", "DECL"],
            s("view"),
            "kinds[1].props.DECL",
        ),
        (&["version"], Tree::Int(0), "version"),
        (&["version"], s("1"), "version"),
        (&["colour"], s("red"), "colour"),
        (
            &["kinds", "1", "tables", "0", "header"],
            list(vec![]),
            "kinds[1].tables[0].header",
        ),
        (
            &["kinds", "1", "values"],
            list(vec![assoc(vec![("id", s("box:a")), ("label", s("A"))])]),
            "kinds[1].values",
        ),
    ];
    for (path, value, want) in cases {
        let mut t = sample();
        set(&mut t, path, value.clone());
        let e = tree_to_org(&t).expect_err(&format!("{path:?} = {value:?}"));
        assert!(e.path.starts_with(want), "{path:?} = {value:?}: {e}");
    }
}

#[test]
fn the_file_drawer_is_canonical_as_the_kb_stores_it() {
    let mut t = sample();
    set(
        &mut t,
        &["props"],
        assoc(vec![("map_facet", s("tier")), ("Map", s("in"))]),
    );
    let back = to_tree(&from_tree(&t).unwrap().ty);
    assert_eq!(back, sample(), "uppercase keys, in key order");
    let refused: Vec<(Tree, &str)> = vec![
        (assoc(vec![("ALIASES", s("x"))]), "props.ALIASES"),
        (assoc(vec![("OWNER", s(""))]), "props.OWNER"),
        (
            assoc(vec![("MAP", s("in")), ("map", s("tied"))]),
            "props.map",
        ),
    ];
    for (props, want) in refused {
        let mut t = sample();
        set(&mut t, &["props"], props.clone());
        let e = tree_to_org(&t).expect_err(&format!("{props:?}"));
        assert_eq!(e.path, want, "{e}");
    }
}

#[test]
fn a_stored_note_keeps_its_text_when_rewritten() {
    // the layout mae_kb::export::node_to_org writes: ID, KIND, then the
    // other file properties uppercased and sorted, the title, a blank line
    let body = &SAMPLE_ORG[SAMPLE_ORG.find("\n* Vocabulary").unwrap()..];
    let stored = format!(
        ":PROPERTIES:\n:ID: type:sample\n:KIND: kb-type\n:MAP: in\n:MAP_FACET: tier\n:TYPE_VERSION: 1\n:END:\n#+title: A sample type\n\n{body}"
    );
    assert!(rewrite_keeps_text(&stored));
    assert!(rewrite_keeps_text(
        &stored.replace(":MAP_FACET:", ":map_facet:")
    ));
    assert!(
        !rewrite_keeps_text(&stored.replace(
            "#+title: A sample type\n",
            "#+title: A sample type\n#+filetags: :x:\n"
        )),
        "tags would be lost"
    );
}

/// Every empty association list replaced by the empty list, as the Scheme
/// runtime hands it back (`()` is both).
fn empty_assoc_as_list(t: &Tree) -> Tree {
    match t {
        Tree::Assoc(e) if e.is_empty() => Tree::List(vec![]),
        Tree::Assoc(e) => Tree::Assoc(
            e.iter()
                .map(|(k, v)| (k.clone(), empty_assoc_as_list(v)))
                .collect(),
        ),
        Tree::List(xs) => Tree::List(xs.iter().map(empty_assoc_as_list).collect()),
        other => other.clone(),
    }
}

#[test]
fn an_empty_list_stands_for_an_empty_association_list() {
    let shop = to_tree(&read(SHOP).ty);
    let scheme = empty_assoc_as_list(&shop);
    assert_ne!(scheme, shop, "the shop note has empty drawers to replace");
    assert_eq!(tree_to_org(&scheme), tree_to_org(&shop));
    assert!(tree_to_org(&shop).is_ok());
    let mut t = sample();
    set(&mut t, &["props"], list(vec![s("MAP")]));
    assert_eq!(
        tree_to_org(&t).unwrap_err().path,
        "props",
        "a non-empty list is no alist"
    );
    let mut t = sample();
    set(&mut t, &["kinds", "0", "values", "0"], list(vec![]));
    assert!(
        tree_to_org(&t).is_err(),
        "a value with no id is still refused"
    );
}

#[test]
fn a_type_note_id_is_derived_from_a_slug_name() {
    assert_eq!(type_note_id("shop-map").unwrap(), "type:shop-map");
    assert_eq!(type_note_id("v2").unwrap(), "type:v2");
    for bad in ["", "Shop", "native:x", "a b", "-x", "ubicación", "x_y"] {
        assert!(type_note_id(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_rewrite_keeps_text_only_when_nothing_but_layout_is_lost() {
    assert!(rewrite_keeps_text(SAMPLE_ORG));
    let unaligned = SAMPLE_ORG.replace(
        "| status   | yes      | string               |",
        "|status|yes|string|",
    );
    assert!(rewrite_keeps_text(
        &unaligned.replace("\n* Relation", "\n\n\n* Relation")
    ));
    let losses = [
        SAMPLE_ORG.replace(
            "#+title: A sample type\n",
            "#+title: A sample type\nWhy this type exists.\n",
        ),
        SAMPLE_ORG.replace("* Kind box\n", "* Kind box\n# a comment\n"),
        SAMPLE_ORG.replace("* Kind box\n", "* The box kind\n"),
        SAMPLE_ORG.replace("* Kind box\n", "* Kind box :draft:\n"),
        SAMPLE_ORG.replace(":ORDER: 1\n", ":ORDER: 1\n:COLOR: red\n"),
        format!("{SAMPLE_ORG}\n* Notes\nPlain prose.\n"),
    ];
    for (i, text) in losses.iter().enumerate() {
        assert!(!rewrite_keeps_text(text), "loss {i} must be refused");
    }
    assert!(
        !rewrite_keeps_text(SHOP),
        "the fixture's hand-written headings are text"
    );
}

#[test]
fn the_composed_schema_tree_names_each_source() {
    let c = compose(&[read(SHOP)], &[], &[]);
    let Tree::Assoc(e) = composition_to_tree(&c) else {
        panic!()
    };
    let get = |k: &str| e.iter().find(|(x, _)| x == k).map(|(_, v)| v).unwrap();
    assert_eq!(
        get("refused"),
        &Tree::Bool(true),
        "procedure is the tied type's"
    );
    let Tree::List(kinds) = get("kinds") else {
        panic!()
    };
    assert!(kinds.iter().all(|k| matches!(k, Tree::Assoc(e) if e.last() == Some(&("source".to_string(), s("type:shop-map"))))));
    let Tree::List(errors) = get("errors") else {
        panic!()
    };
    assert!(
        matches!(&errors[0], Tree::Assoc(e) if e.contains(&("code".to_string(), s("unknown-ref"))))
    );
}

// Generated trees, in canonical key order.

fn word() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,7}"
}

fn cell() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        "[a-zA-Z0-9][a-zA-Z0-9 ()|:@ü-]{0,10}[a-zA-Z0-9)]".prop_map(|c| c),
    ]
}

fn table() -> impl Strategy<Value = Tree> {
    (
        proptest::option::of(word()),
        proptest::collection::vec(word(), 1..4),
        proptest::collection::vec(proptest::collection::vec(cell(), 0..5), 0..4),
    )
        .prop_map(|(name, header, rows)| {
            let mut e = Vec::new();
            if let Some(n) = name {
                e.push(("name", Tree::Str(n)));
            }
            e.push(("header", list(header.into_iter().map(Tree::Str).collect())));
            let rows = rows
                .into_iter()
                .map(|r| list(r.into_iter().map(Tree::Str).collect()));
            e.push(("rows", list(rows.collect())));
            assoc(e)
        })
}

fn props() -> impl Strategy<Value = Tree> {
    proptest::collection::vec(
        ("[A-Z][A-Z_]{0,6}", "[a-z0-9]([a-z0-9:@ -]{0,9}[a-z0-9])?"),
        0..4,
    )
    .prop_map(|kv| {
        let mut seen = std::collections::HashSet::new();
        Tree::Assoc(
            kv.into_iter()
                .filter(|(k, _)| {
                    ![
                        "ID",
                        "KIND",
                        "TYPE_VERSION",
                        "DECL",
                        "NAME",
                        "VOCABULARY",
                        "ALIASES",
                    ]
                    .contains(&k.as_str())
                        && seen.insert(k.clone())
                })
                .map(|(k, v)| (k, Tree::Str(v)))
                .collect(),
        )
    })
}

fn value() -> impl Strategy<Value = Tree> {
    (
        word(),
        "[a-z][a-z0-9]{0,5}( [a-z0-9]{1,5}){0,2}",
        proptest::option::of(-50i64..50),
        proptest::collection::vec("[a-z]{1,4}( [a-z]{1,4})?", 0..3),
    )
        .prop_map(|(id, label, order, aliases)| {
            let mut e = vec![
                ("id", Tree::Str(format!("v:{id}"))),
                ("label", Tree::Str(label)),
            ];
            if let Some(o) = order {
                e.push(("order", Tree::Int(o)));
            }
            e.push((
                "aliases",
                list(aliases.into_iter().map(Tree::Str).collect()),
            ));
            assoc(e)
        })
}

fn decl(vocabulary: bool) -> impl Strategy<Value = Tree> {
    (
        word(),
        props(),
        proptest::collection::vec(table(), 0..3),
        proptest::collection::vec(value(), 0..3),
    )
        .prop_map(move |(name, props, tables, values)| {
            let Tree::Assoc(mut p) = props else {
                unreachable!()
            };
            if vocabulary {
                p.insert(0, ("VOCABULARY".into(), Tree::Str("open".into())));
            }
            let mut e = vec![
                ("name", Tree::Str(name)),
                ("props", Tree::Assoc(p)),
                ("tables", list(tables)),
            ];
            if vocabulary && !values.is_empty() {
                e.push(("values", list(values)));
            }
            assoc(e)
        })
}

fn note() -> impl Strategy<Value = Tree> {
    let decls = |n| proptest::collection::vec(decl(false), 0..n);
    (
        word(),
        proptest::option::of(1i64..9),
        proptest::option::of("[A-Z][a-z]{0,6}( [a-z]{1,6}){0,2}"),
        props().prop_map(|p| {
            // the file drawer's canonical form: key order, as the KB stores it
            let Tree::Assoc(mut kv) = p else {
                unreachable!()
            };
            kv.sort_by(|a, b| a.0.cmp(&b.0));
            Tree::Assoc(kv)
        }),
        proptest::collection::vec(prop_oneof![decl(true), decl(false)], 0..3),
        (decls(3), decls(2), decls(2), decls(2)),
    )
        .prop_map(
            |(id, version, title, props, kinds, (relations, checks, views, tests))| {
                let mut e = vec![("id", Tree::Str(format!("type:{id}")))];
                if let Some(v) = version {
                    e.push(("version", Tree::Int(v)));
                }
                if let Some(t) = title {
                    e.push(("title", Tree::Str(t)));
                }
                e.extend([
                    ("props", props),
                    ("kinds", list(kinds)),
                    ("relations", list(relations)),
                    ("checks", list(checks)),
                    ("views", list(views)),
                    ("tests", list(tests)),
                ]);
                assoc(e)
            },
        )
}

/// Strings with every character that could make structure in org text.
fn risky() -> impl Strategy<Value = String> {
    "[a-z|:*#!/$\\\\\" \t\\[\\]-]{0,10}"
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..Default::default() })]

    /// A varied, well-shaped tree is written and read back as itself.
    #[test]
    fn a_generated_tree_round_trips(t in note()) {
        let org = tree_to_org(&t);
        prop_assert!(org.is_ok(), "{:?}", org);
        let r = from_tree(&t).unwrap();
        prop_assert_eq!(to_tree(&r.ty), t);
    }

    /// Whatever the strings, writing never panics, and an accepted tree
    /// reads back as written: a refusal is the only other outcome.
    #[test]
    fn risky_strings_are_written_faithfully_or_refused(label in risky(), c0 in risky(), c1 in risky(), v in risky(), name in risky()) {
        let mut t = sample();
        set(&mut t, &["kinds", "0", "values", "0", "label"], Tree::Str(label));
        set(&mut t, &["kinds", "1", "tables", "0", "rows", "0", "0"], Tree::Str(c0));
        set(&mut t, &["kinds", "1", "tables", "0", "rows", "1", "2"], Tree::Str(c1));
        set(&mut t, &["relations", "0", "props", "RANGE"], Tree::Str(v));
        set(&mut t, &["relations", "0", "name"], Tree::Str(name));
        if let Ok(org) = tree_to_org(&t) {
            prop_assert_eq!(to_tree(&read(&org).ty), t);
        }
    }
}
