//! Catalogues: definitions, levels, refinement, replacement, and the
//! strictness of every JSON input (ADR-123 D7, D8).

use serde_json::{json, Value as Json};

use crate::cert::Cert;
use crate::define::{Definition, Library};
use crate::formula::{parse, Formula};
use crate::kernel::{check, Policy};
use crate::model::{exact, strict_json, Snapshot};
use crate::report::{run, Catalogue, Report, Requirement, Verdict};

fn snapshot(evidence: Json) -> Snapshot {
    Snapshot::from_value(&json!({
        "format": "maeverify/1", "instant": 100,
        "schema": {"kinds": {
            "host": {"attrs": {"mfa": "bool", "zone": "sym"}},
            "ev":   {"attrs": {"src": "sym", "at": "int", "ok": "bool"}}
        }},
        "closed": [
            {"kind": "host", "basis": ["r"], "as_of": 90},
            {"kind": "ev", "basis": ["r"], "as_of": 90}
        ],
        "objects": evidence
    }))
    .expect("a valid snapshot")
}

fn objects() -> Json {
    json!([
        {"id": "h1", "kind": "host", "attrs": {"mfa": true, "zone": "a"}},
        {"id": "h2", "kind": "host", "attrs": {"mfa": false, "zone": "b"}},
        {"id": "e1", "kind": "ev", "attrs": {"src": "s1", "at": 95, "ok": true}},
        {"id": "e2", "kind": "ev", "attrs": {"src": "s2", "at": 40, "ok": true}},
        {"id": "r", "kind": "ev", "attrs": {"src": "inventory", "at": 90, "ok": true}}
    ])
}

fn fresh() -> Definition {
    Definition {
        name: "fresh".into(),
        params: vec!["?e".into(), "?max".into()],
        body: "(and (<= (attr ?e at) instant) (<= (- instant (attr ?e at)) ?max))".into(),
    }
}

fn req(id: &str, formula: &str) -> Requirement {
    Requirement {
        id: id.into(),
        formula: Some(formula.into()),
        ..Requirement::default()
    }
}

fn catalogue(levels: &[&str], defs: Vec<Definition>, reqs: Vec<Requirement>) -> Catalogue {
    Catalogue {
        format: "maeverify-catalogue/1".into(),
        max_closure_age: 1_000,
        levels: levels.iter().map(|l| l.to_string()).collect(),
        definitions: defs,
        requirements: reqs,
    }
}

fn verdict(r: &Report, id: &str) -> Verdict {
    r.results.iter().find(|x| x.id == id).expect(id).verdict
}

// --- Definitions ----------------------------------------------------------

#[test]
fn a_definition_expands_to_the_core_formula_it_stands_for() {
    let lib = Library::new(&[fresh()]).unwrap();
    let got = lib
        .expand_text("(exists (e ev) (fresh e 30))")
        .unwrap()
        .to_string();
    assert_eq!(
        got,
        "(exists (e ev) (and (<= (attr e at) instant) (<= (- instant (attr e at)) 30)))"
    );
    // The verdict binds the hash of the expanded formula, whichever way it
    // was written.
    let s = snapshot(objects());
    let cat = catalogue(
        &[],
        vec![fresh()],
        vec![req("F", "(exists (e ev) (fresh e 30))")],
    );
    let report = run(&s, &cat, None).unwrap();
    let hand = parse(&got).unwrap();
    assert_eq!(report.results[0].formula_sha256, Some(hand.hash()));
    assert_eq!(verdict(&report, "F"), Verdict::Pass);
    // Only e1 is fresh within 5; both e1 and r within 10.
    let cat = catalogue(
        &[],
        vec![fresh()],
        vec![req("G", "(forall (e ev) (fresh e 5))")],
    );
    assert_eq!(verdict(&run(&s, &cat, None).unwrap(), "G"), Verdict::Fail);
}

#[test]
fn definitions_that_could_mislead_are_refused() {
    let def = |name: &str, params: &[&str], body: &str| Definition {
        name: name.into(),
        params: params.iter().map(|p| p.to_string()).collect(),
        body: body.into(),
    };
    for (bad, why) in [
        (def("and", &[], "#t"), "a core form's name"),
        (def("d", &["x"], "(= x 1)"), "a parameter without ?"),
        (def("d", &["?x", "?x"], "#t"), "a repeated parameter"),
        (def("d", &["?x"], "(= ?y 1)"), "an unbound ?name"),
        (
            def("d", &["?v"], "(forall (?v host) #t)"),
            "a parameter in binder position",
        ),
    ] {
        assert!(Library::new(&[bad]).is_err(), "{why} was accepted");
    }
    assert!(Library::new(&[fresh(), fresh()]).is_err(), "defined twice");
}

#[test]
fn an_argument_is_never_captured_by_a_binder_in_the_definition() {
    // (any-ok ?x): some evidence is ok and ?x holds. Passing a formula that
    // mentions e would be captured by the definition's e.
    let any = Definition {
        name: "any-ok".into(),
        params: vec!["?p".into()],
        body: "(exists (e ev) (and (= (attr e ok) #t) ?p))".into(),
    };
    let lib = Library::new(&[any]).unwrap();
    assert!(lib
        .expand_text("(forall (e ev) (any-ok (= (attr e src) \"s1\")))")
        .is_err());
    assert!(lib
        .expand_text("(forall (x ev) (any-ok (= (attr x src) \"s1\")))")
        .is_ok());
}

#[test]
fn recursion_and_blow_up_cannot_hang_the_expander() {
    let s = snapshot(objects());
    // A definition can use only earlier ones: its own name stays unexpanded
    // and the requirement is refused, not looped on.
    let rec = Definition {
        name: "loop".into(),
        params: vec!["?x".into()],
        body: "(loop ?x)".into(),
    };
    let cat = catalogue(&[], vec![rec], vec![req("L", "(loop #t)")]);
    assert_eq!(
        verdict(&run(&s, &cat, None).unwrap(), "L"),
        Verdict::Refused
    );
    // Each definition doubles the last: refused once past the node bound.
    let mut defs = vec![Definition {
        name: "d0".into(),
        params: vec![],
        body: "(and #t #t)".into(),
    }];
    for i in 1..20 {
        defs.push(Definition {
            name: format!("d{i}"),
            params: vec![],
            body: format!("(and (d{0}) (d{0}))", i - 1),
        });
    }
    let err = Library::new(&defs).unwrap_err().to_string();
    assert!(err.contains("exceeds"), "{err}");
}

// --- Levels, refinement, replacement --------------------------------------

#[test]
fn a_requirement_applies_from_its_level_upward() {
    let s = snapshot(objects());
    let mut high = req("H", "(forall (h host) (= (attr h mfa) #t))");
    high.level = Some("high".into());
    let mut base = req("B", "(exists (h host) (= (attr h mfa) #t))");
    base.level = Some("basic".into());
    let cat = catalogue(&["basic", "high"], vec![], vec![base, high]);
    let low = run(&s, &cat, Some("basic")).unwrap();
    assert_eq!(low.results.len(), 1);
    assert_eq!(low.counts.not_applicable, 1);
    let top = run(&s, &cat, Some("high")).unwrap();
    assert_eq!(top.results.len(), 2);
    assert_eq!(verdict(&top, "H"), Verdict::Fail);
    assert!(
        run(&s, &cat, Some("medium")).is_err(),
        "an undeclared level"
    );
    let mut stray = req("X", "#t");
    stray.level = Some("medium".into());
    let cat = catalogue(&["basic", "high"], vec![], vec![stray]);
    assert!(
        run(&s, &cat, None).is_err(),
        "a requirement at an undeclared level"
    );
}

#[test]
fn a_refinement_must_conjoin_what_it_refines() {
    let s = snapshot(objects());
    let base = || {
        let mut r = req("B", "(exists (e ev) (fresh e 60))");
        r.level = Some("basic".into());
        r
    };
    let refine = |formula: &str, level: &str| {
        let mut r = req("R", formula);
        r.level = Some(level.into());
        r.refines = Some("B".into());
        r
    };
    // Written through the definition or expanded by hand: the same formula.
    let ok = catalogue(
        &["basic", "high"],
        vec![fresh()],
        vec![
            base(),
            refine(
                "(and (exists (e ev) (and (<= (attr e at) instant) (<= (- instant (attr e at)) 60))) (at-least 2 (e ev) (fresh e 60) src))",
                "high",
            ),
        ],
    );
    let report = run(&s, &ok, None).unwrap();
    assert_eq!(verdict(&report, "B"), Verdict::Pass);
    // e1 (s1), e2 (s2, exactly 60 old) and r (inventory) are fresh: three sources.
    assert_eq!(verdict(&report, "R"), Verdict::Pass);
    // A refinement that weakens or replaces the formula is refused.
    let weaker = catalogue(
        &["basic", "high"],
        vec![fresh()],
        vec![
            base(),
            refine("(and (exists (e ev) (fresh e 1000)) #t)", "high"),
        ],
    );
    let report = run(&s, &weaker, None).unwrap();
    assert_eq!(verdict(&report, "R"), Verdict::Refused);
    assert!(report.results[1].blockers[0].contains("refines"));
    // A refinement at the same level is a catalogue error.
    let flat = catalogue(
        &["basic", "high"],
        vec![fresh()],
        vec![
            base(),
            refine("(and (exists (e ev) (fresh e 60)) #t)", "basic"),
        ],
    );
    assert!(run(&s, &flat, None).is_err());
}

#[test]
fn a_replacement_is_reported_beside_what_it_replaces() {
    let s = snapshot(objects());
    let original = req("O", "(forall (h host) (= (attr h mfa) #t))");
    let mut comp = req(
        "C",
        "(forall (h host) (or (= (attr h mfa) #t) (= (attr h zone) \"b\")))",
    );
    comp.replaces = Some("O".into());
    let cat = catalogue(&[], vec![], vec![original.clone(), comp.clone()]);
    assert!(
        run(&s, &cat, None).is_err(),
        "a replacement needs a justification"
    );
    comp.justification = "zone b is reachable only from the console".into();
    let cat = catalogue(&[], vec![], vec![original.clone(), comp.clone()]);
    let report = run(&s, &cat, None).unwrap();
    assert_eq!(
        verdict(&report, "O"),
        Verdict::Fail,
        "the original is still decided"
    );
    assert_eq!(verdict(&report, "C"), Verdict::Pass);
    assert_eq!(report.results[0].replaced_by.as_deref(), Some("C"));
    assert_eq!(
        (
            report.counts.fail,
            report.counts.pass,
            report.counts.replaced
        ),
        (1, 1, 1)
    );
    let mut twice = comp.clone();
    twice.id = "C2".into();
    let cat = catalogue(&[], vec![], vec![original, comp, twice]);
    assert!(run(&s, &cat, None).is_err(), "replaced twice");
}

#[test]
fn a_requirement_without_a_formula_is_counted_not_passed() {
    let s = snapshot(objects());
    let manual = Requirement {
        id: "M".into(),
        quote: "Staff are trained.".into(),
        ..Requirement::default()
    };
    let report = run(&s, &catalogue(&[], vec![], vec![manual]), None).unwrap();
    assert_eq!(report.counts.not_checkable, 1);
    assert_eq!(report.counts.pass, 0);
}

// --- Strict inputs (review findings) --------------------------------------

#[test]
fn a_symbol_not_in_nfc_is_refused_from_json() {
    let s = snapshot(json!([
        {"id": "h1", "kind": "host", "attrs": {"mfa": true, "zone": "\u{e9}"}},
        {"id": "r", "kind": "ev", "attrs": {}}
    ]));
    // "é" decomposed: e + combining acute. Byte-wise unequal to the snapshot's.
    let decomposed: Formula = serde_json::from_value(json!({
        "f": "not", "p": {"f": "forall", "var": "h", "kind": "host", "body":
            {"f": "eq", "a": {"t": "attr", "of": {"o": "var", "v": "h"}, "key": "zone"},
                        "b": {"t": "sym", "v": "e\u{301}"}}}}))
    .unwrap();
    let policy = Policy {
        max_closure_age: 1_000,
    };
    let cert = Cert::Not {
        p: Box::new(Cert::Witness {
            id: "h1".into(),
            p: Box::new(Cert::Atom),
        }),
    };
    assert!(check(&s, policy, &decomposed, true, &cert).is_err());
    // Through the S-expression reader the same text is normalised.
    let read = parse("(not (forall (h host) (= (attr h zone) \"e\u{301}\")))").unwrap();
    assert!(matches!(
        crate::prove::prove(&s, policy, &read),
        crate::prove::Outcome::False(_)
    ));
}

#[test]
fn json_inputs_are_read_strictly() {
    assert!(
        strict_json(r#"{"a": 1, "a": null}"#).is_err(),
        "a repeated key"
    );
    assert!(
        strict_json(r#"{"a": [1, {"b": 2, "b": 3}]}"#).is_err(),
        "nested"
    );
    assert!(strict_json(r#"{"a": 1} {}"#).is_err(), "trailing text");
    assert_eq!(
        strict_json(r#"{"a": [1, -2, 2.5, null, true, "x"]}"#).unwrap()["a"][4],
        json!(true)
    );
    let text = r#"{"format":"maeverify/1","instant":1,"schema":{"kinds":{"k":{"attrs":{"a":"int"}}}},"closed":[],"objects":[{"id":"x","kind":"k","attrs":{"a":1,"a":null}}]}"#;
    assert!(Snapshot::from_json(text).is_err());
    assert!(exact::<Cert>(json!({"c": "atom", "extra": 1})).is_err());
    assert!(exact::<Cert>(json!({"c": "not", "p": {"c": "atom"}})).is_ok());
    assert!(exact::<Formula>(json!({"f": "const", "v": true, "x": 0})).is_err());
    let zero: Formula = serde_json::from_value(json!({
        "f": "at-least", "n": 0, "var": "e", "kind": "ev",
        "body": {"f": "const", "v": true}, "key": "src"}))
    .unwrap();
    let s = snapshot(objects());
    assert!(check(
        &s,
        Policy {
            max_closure_age: 1_000
        },
        &zero,
        true,
        &Cert::AtLeastTrue { items: vec![] }
    )
    .is_err());
}
