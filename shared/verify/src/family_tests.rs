//! Kind families: which declared kinds a family names, and how a quantifier
//! over one expands.

use std::collections::BTreeMap;

use crate::family::{expand, members};
use crate::formula::{read_sx, Sx};
use crate::model::KindDecl;

fn kinds(names: &[&str]) -> BTreeMap<String, KindDecl> {
    names
        .iter()
        .map(|n| {
            let d = KindDecl {
                attrs: BTreeMap::new(),
                ends: None,
            };
            (n.to_string(), d)
        })
        .collect()
}

fn sx(text: &str) -> Sx {
    read_sx(text).unwrap()
}

const PARTS: [&str; 3] = [
    "evidence-h/version",
    "evidence-h@b2/version",
    "evidence-h@vc/version",
];

#[test]
fn a_family_names_the_plain_kind_and_each_domain_part_only() {
    let near_misses = [
        "evidence-hx/version",
        "evidence-h/versions",
        "evidence-h@Up/version",
        "evidence-h@/version",
        "evidence-h@a/b/version",
        "evidence-h@2a/version",
        "xevidence-h/version",
        "evidence-h/version@vc",
        // A kind whose own name ends in the marker: a family with two
        // markers is ambiguous, and names nothing, not this.
        "evidence-h/version@*",
    ];
    let all: Vec<&str> = PARTS.iter().chain(&near_misses).copied().collect();
    let k = kinds(&all);
    assert_eq!(members("evidence-h@*/version", &k), PARTS);
    assert!(
        members("evidence-h@*/version@*", &k).is_empty(),
        "one @* only"
    );
    assert!(members("evidence-h/version", &k).is_empty(), "not a family");
}

#[test]
fn exists_becomes_an_or_and_forall_an_and_in_kind_order() {
    let k = kinds(&PARTS);
    let body = "(same (to e) x)";
    for (q, join) in [("exists", "or"), ("forall", "and")] {
        let got = expand(&sx(&format!("({q} (e evidence-h@*/version) {body})")), &k).unwrap();
        let want: Vec<String> = PARTS
            .iter()
            .map(|p| format!("({q} (e {p}) {body})"))
            .collect();
        assert_eq!(got, sx(&format!("({join} {})", want.join(" "))), "{q}");
    }
    // One member: no wrapper.
    let one = kinds(&["evidence-h/version"]);
    let got = expand(&sx("(exists (e evidence-h@*/version) (has e x))"), &one).unwrap();
    assert_eq!(got, sx("(exists (e evidence-h/version) (has e x))"));
}

#[test]
fn nested_families_and_plain_kinds() {
    let k = kinds(&["a/x", "a@d/x", "b/y", "b@d/y"]);
    let got = expand(
        &sx("(forall (h host) (exists (e a@*/x) (exists (f b@*/y) (same e f))))"),
        &k,
    )
    .unwrap();
    let inner = "(or (exists (f b/y) (same e f)) (exists (f b@d/y) (same e f)))";
    let want =
        format!("(forall (h host) (or (exists (e a/x) {inner}) (exists (e a@d/x) {inner})))");
    assert_eq!(got, sx(&want));
    // A family named where no binder is, and a plain binder, are left alone.
    let plain = sx("(and (exists (e a/x) (has e a@*/x)) (= 1 1))");
    assert_eq!(expand(&plain, &k).unwrap(), plain);
}

#[test]
fn a_family_that_cannot_be_expanded_is_refused() {
    let k = kinds(&PARTS);
    for (text, why) in [
        ("(exists (e evidence-z@*/version) #t)", "no declared kind"),
        (
            "(at-least 2 (e evidence-h@*/version) #t source)",
            "at-least",
        ),
    ] {
        let e = expand(&sx(text), &k).unwrap_err();
        assert!(e.to_string().contains(why), "{text}: {e}");
    }
    // An expansion past the size limit, from nesting.
    let names: Vec<String> = (0..60)
        .flat_map(|i| [format!("k@d{i}/c")])
        .chain(["k/c".to_string()])
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let big = kinds(&refs);
    let deep = "(exists (a k@*/c) (exists (b k@*/c) (exists (c k@*/c) (same a b))))";
    let e = expand(&sx(deep), &big).unwrap_err();
    assert!(e.to_string().contains("exceeds"), "{e}");
}
