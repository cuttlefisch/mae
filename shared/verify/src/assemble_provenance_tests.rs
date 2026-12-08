//! Provenance: who asserted a record, through which account and from which
//! document; an unknown asserter is unknown to the kernel, so it never
//! counts as a second source and never weighs more than stated; and the log
//! lists every asset and claim whose records disagree.

use std::collections::BTreeMap;

use serde_json::{json, Value as Json};

use crate::assemble::{assemble, Actual, Capture, Claims, FileState, Files, Listed, Log};
use crate::assemble_tests::{capture, claims, listed, map, rec, Good, Listing, Table, H, H2};
use crate::basis::{basis, BasisNames, Class, Row};
use crate::model::{Cell, Snapshot};
use crate::report::{run, Catalogue, Report, Requirement, Verdict, CATALOGUE_FORMAT};

const LABEL: &str = "store/2026-12-07-read";

/// The test map, with two people and two service accounts.
fn people() -> Json {
    let mut m = map();
    let k = m["schema"]["kinds"].as_object_mut().unwrap();
    k.insert("person".into(), json!({"attrs": {"handle": "sym"}}));
    k.insert("account".into(), json!({"attrs": {"login": "sym"}}));
    let o = m["objects"].as_array_mut().unwrap();
    for (id, kind, attr, v) in [
        ("person:p1", "person", "handle", "p1"),
        ("person:p2", "person", "handle", "p2"),
        ("acct:1", "account", "login", "svc-read-1"),
        ("acct:2", "account", "login", "svc-read-2"),
    ] {
        o.push(json!({"id": id, "kind": kind, "attrs": {attr: v}}));
    }
    m
}

/// Assemble one capture over `map`, its own fields overridden by `top`.
fn go_over(map: &Json, top: Json, records: Json, files: &dyn Files) -> (Json, Log) {
    go_with(map, &claims(), top, records, files).expect("assembles")
}

/// [`go_over`] with its own claim registry; the assembly's result as it is.
fn go_with(
    map: &Json,
    registry: &Claims,
    top: Json,
    records: Json,
    files: &dyn Files,
) -> Result<(Json, Log), String> {
    let mut c: Json = serde_json::from_slice(&capture(records)).unwrap();
    for (k, v) in top.as_object().unwrap() {
        c[k] = v.clone();
    }
    let bytes = serde_json::to_vec(&c).unwrap();
    let caps = [Capture {
        label: LABEL,
        manifest: &bytes,
    }];
    let files = Listing {
        files,
        manifest: listed(&bytes),
    };
    assemble(map, registry, "source", &caps, &files, "m")
}

fn go(top: Json, records: Json, files: &dyn Files) -> (Json, Log) {
    go_over(&people(), top, records, files)
}

/// The evidence object made of record `i`.
fn ev(snap: &Json, i: usize) -> &Json {
    let id = format!("evidence:{LABEL}/{i}");
    snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id.as_str())
        .unwrap_or_else(|| panic!("no {id}"))
}

fn version(asset: &str, value: &str, extra: Json) -> Json {
    let mut r = rec("81-hw.txt", asset, "version", json!({"value": value}));
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn decide(snap: &Json, formulas: &[(&str, &str)]) -> (Snapshot, Report) {
    let cat = Catalogue {
        format: CATALOGUE_FORMAT.into(),
        max_closure_age: 7_948_800,
        levels: vec![],
        definitions: vec![],
        requirements: formulas
            .iter()
            .map(|(id, f)| Requirement {
                id: (*id).into(),
                formula: Some((*f).into()),
                ..Requirement::default()
            })
            .collect(),
    };
    let snap = Snapshot::from_value(snap).expect("loads");
    let report = run(&snap, &cat, None).unwrap();
    (snap, report)
}

fn verdicts(snap: &Json, formulas: &[(&str, &str)]) -> BTreeMap<String, Verdict> {
    let (_, report) = decide(snap, formulas);
    report
        .results
        .into_iter()
        .map(|r| (r.id, r.verdict))
        .collect()
}

// --- What a record carries ---------------------------------------------------

#[test]
fn a_record_carries_its_asserter_account_and_document() {
    let top = json!({"asserted_by": "person:p2", "collector_account": "acct:2"});
    let (snap, log) = go(
        top,
        json!([
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by": "person:p1",
                    "collector_account_ref": {"login": "svc-read-1"}, "document": "doc-1.pdf"})
            ),
            version("vm-2", "7.0", json!({"asserted_by_ref": {"handle": "p2"}})),
            rec("81-hw.txt", "host-1", "powered_on", json!({}))
        ]),
        &Good,
    );
    assert_eq!((log.evidence, log.verified), (3, 3), "{log:?}");
    let a = |i: usize, k: &str| ev(&snap, i)["attrs"][k].clone();
    assert_eq!(a(0, "asserted_by"), "person:p1");
    assert_eq!(a(0, "collector_account"), "acct:1");
    assert_eq!(a(0, "document"), "doc-1.pdf");
    assert_eq!(a(0, "document_sha256"), H);
    // By reference, and the capture's account.
    assert_eq!(a(1, "asserted_by"), "person:p2");
    assert_eq!(a(1, "collector_account"), "acct:2");
    assert_eq!(
        (a(1, "document"), a(1, "document_sha256")),
        (Json::Null, Json::Null)
    );
    // Both from the capture.
    assert_eq!(a(2, "asserted_by"), "person:p2");
    Snapshot::from_value(&snap).expect("the assembled snapshot loads");
}

#[test]
fn none_named_is_absent_and_unknown_is_unknown() {
    let (snap, log) = go(
        json!({}),
        json!([
            version("vm-1", "8.0", json!({})),
            version("vm-2", "7.0", json!({"asserted_by": "unknown"}))
        ]),
        &Good,
    );
    assert_eq!(log.evidence, 2, "{log:?}");
    assert_eq!(ev(&snap, 0)["attrs"]["asserted_by"], Json::Null);
    assert!(ev(&snap, 0)["attrs"]
        .as_object()
        .unwrap()
        .contains_key("asserted_by"));
    assert!(!ev(&snap, 1)["attrs"]
        .as_object()
        .unwrap()
        .contains_key("asserted_by"));
    let s = Snapshot::from_value(&snap).unwrap();
    let cell = |i: usize| {
        let id = format!("evidence:{LABEL}/{i}");
        s.objects[s.lookup(&id).unwrap()].cell("asserted_by")
    };
    assert_eq!(cell(0), Cell::Absent);
    assert_eq!(cell(1), Cell::Unknown);
}

#[test]
fn a_party_that_names_nothing_or_too_much_is_not_evidence() {
    let (_, log) = go(
        json!({}),
        json!([
            version("vm-1", "8.0", json!({"collector_account": "unknown"})),
            version("vm-1", "8.0", json!({"asserted_by": "person:nobody"})),
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by": "person:p1", "asserted_by_ref": {"handle": "p1"}})
            ),
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by_ref": {"handle": "p1", "login": "svc-read-1"}})
            ),
            version("vm-1", "8.0", json!({"collector_account": "vm:a"})),
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by": "unknown", "asserted_by_ref": {"handle": "p1"}})
            )
        ]),
        &Good,
    );
    let refused: Vec<usize> = log.refused.iter().filter_map(|r| r.record).collect();
    assert_eq!(refused, [0, 2, 3, 5], "{log:?}");
    assert!(log.refused[0].reason.contains("cannot be"), "{log:?}");
    assert_eq!(log.unresolved.len(), 1, "{log:?}");
    assert_eq!(log.unresolved[0].what, "asserted_by=person:nobody");
    // Any map entity may be named: the catalogue says whose word counts.
    assert_eq!(log.evidence, 1, "{log:?}");

    // A map object named "unknown" would make the word mean two things.
    let mut m = people();
    m["objects"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "unknown", "kind": "person", "attrs": {}}));
    let (_, log) = go_over(
        &m,
        json!({}),
        json!([version("vm-1", "8.0", json!({"asserted_by": "unknown"}))]),
        &Good,
    );
    assert_eq!(log.evidence, 0, "{log:?}");
    assert!(log.refused[0].reason.contains("named"), "{log:?}");
}

#[test]
fn a_document_is_checked_like_the_records_file() {
    let bad = |listed: Listed, actual: Actual| FileState { listed, actual };
    let files = Table(BTreeMap::from([
        (
            "changed.pdf".to_string(),
            bad(Listed::Once(H.into()), Actual::Sha256(H2.into())),
        ),
        (
            "unlisted.pdf".to_string(),
            bad(Listed::No, Actual::Sha256(H.into())),
        ),
    ]));
    let (snap, log) = go(
        json!({}),
        json!([
            version("vm-1", "8.0", json!({"document": "changed.pdf"})),
            version("vm-1", "8.0", json!({"document": "unlisted.pdf"})),
            version("vm-1", "8.0", json!({"document": "../elsewhere.pdf"})),
            version("vm-1", "8.0", json!({"document": "deploy.key"})),
            version("vm-1", "8.0", json!({"document": "fine.pdf"}))
        ]),
        &files,
    );
    let refused: Vec<usize> = log.refused.iter().filter_map(|r| r.record).collect();
    assert_eq!(refused, [2, 3], "{log:?}");
    assert_eq!((log.evidence, log.verified), (3, 1), "{log:?}");
    let reasons: Vec<&str> = log.unverified.iter().map(|u| u.reason.as_str()).collect();
    assert!(reasons[0].contains("changed.pdf"), "{reasons:?}");
    assert!(reasons[1].contains("unlisted.pdf"), "{reasons:?}");
    for i in [0, 1] {
        let a = &ev(&snap, i)["attrs"];
        assert_eq!(
            (&a["verified"], &a["document_sha256"]),
            (&json!(false), &Json::Null)
        );
    }
    assert_eq!(ev(&snap, 4)["attrs"]["document_sha256"], H);
}

// --- Contradictions ----------------------------------------------------------

#[test]
fn records_that_disagree_are_listed_with_their_provenance() {
    let early = "2026-12-07T09:00:00Z";
    let (_, log) = go(
        json!({}),
        json!([
            version("vm-1", "8.0", json!({"asserted_by": "person:p1"})),
            version(
                "vm-1",
                "7.0",
                json!({"asserted_by": "unknown", "method": "declared", "collected_at": early})
            ),
            rec("83-net.txt", "vm-2", "vlan", json!({"value": "30"})),
            rec(
                "83-net.txt",
                "vm-2",
                "vlan",
                json!({"value": "30", "asserted_by": "person:p2"})
            ),
            rec("81-hw.txt", "host-1", "powered_on", json!({})),
            rec("81-hw.txt", "host-1", "powered_on", json!({"holds": false})),
            // Consistent: "is 7.0" and "is not 6.5"; "not 10" and "not 20".
            version("vm-2", "7.0", json!({})),
            version("vm-2", "6.5", json!({"holds": false})),
            rec(
                "83-net.txt",
                "vm-2",
                "vlan",
                json!({"value": "10", "holds": false})
            ),
            rec(
                "83-net.txt",
                "vm-2",
                "vlan",
                json!({"value": "20", "holds": false})
            )
        ]),
        &Good,
    );
    let pairs: Vec<(&str, &str)> = log
        .contradictions
        .iter()
        .map(|c| (c.asset.as_str(), c.claim.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [("host:h1", "powered_on"), ("vm:a", "version")],
        "{log:?}"
    );
    let v = &log.contradictions[1].records;
    assert_eq!(v.len(), 2);
    // Oldest first: the stated one, by nobody known, against the measurement.
    assert_eq!(v[0].value.as_deref(), Some("7.0"));
    assert_eq!(v[0].method.as_deref(), Some("declared"));
    assert_eq!(v[0].asserted_by.as_deref(), Some("unknown"));
    assert_eq!(v[1].asserted_by.as_deref(), Some("person:p1"));
    assert!(v[0].collected_at < v[1].collected_at);
    assert!(v.iter().all(|r| r.verified));
    let h = &log.contradictions[0].records;
    assert_eq!((h[0].holds, h[1].holds), (true, false));
    assert_eq!(h[0].asserted_by, None, "none named");
}

/// The test registry, plus `allows_vlan`: the VLANs a trunk allows, many at
/// once. `vlan` stays single-valued, as an access port's VLAN is.
fn with_many() -> Claims {
    let mut c = claims();
    let many: crate::assemble::ClaimDecl =
        serde_json::from_value(json!({"value": "decimal", "values": "many"})).unwrap();
    c.claims.insert("allows_vlan".into(), many);
    c
}

#[test]
fn a_claim_with_many_values_lists_only_a_value_said_to_hold_and_not_to() {
    let allows = |asset: &str, v: &str, holds: bool| {
        rec(
            "83-net.txt",
            asset,
            "allows_vlan",
            json!({"value": v, "holds": holds}),
        )
    };
    let (snap, log) = go_with(
        &people(),
        &with_many(),
        json!({}),
        json!([
            // A trunk allowing three VLANs: normal, not listed.
            allows("vm-1", "40", true),
            allows("vm-1", "41", true),
            allows("vm-1", "99", true),
            // The same VLAN said to be allowed and not: listed.
            allows("host-1", "41", true),
            allows("host-1", "41", false),
            // The single-valued claim on another asset, two VLANs holding:
            // the misconfiguration a reviewer must see, still listed.
            rec("83-net.txt", "vm-2", "vlan", json!({"value": "40"})),
            rec("83-net.txt", "vm-2", "vlan", json!({"value": "41"}))
        ]),
        &Good,
    )
    .expect("assembles");
    let pairs: Vec<(&str, &str)> = log
        .contradictions
        .iter()
        .map(|c| (c.asset.as_str(), c.claim.as_str()))
        .collect();
    let trunk = ev(&snap, 0)["to"].as_str().unwrap();
    let access = ev(&snap, 5)["to"].as_str().unwrap();
    let both = ev(&snap, 3)["to"].as_str().unwrap();
    assert!(!pairs.iter().any(|(a, _)| *a == trunk), "{pairs:?}");
    let mut want = vec![(both, "allows_vlan"), (access, "vlan")];
    want.sort();
    assert_eq!(pairs, want, "{log:?}");
    // The whole picture stays in the asset's own evidence: every value the
    // trunk allows is a record about it, verified.
    let mut held: Vec<&str> = snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["to"] == trunk && o["attrs"]["claim"] == "allows_vlan")
        .map(|o| {
            assert_eq!(o["attrs"]["verified"], true);
            o["attrs"]["value"].as_str().unwrap()
        })
        .collect();
    held.sort();
    assert_eq!(held, ["40", "41", "99"]);
}

#[test]
fn a_registry_with_an_unknown_count_of_values_or_many_of_none_is_refused() {
    for values in ["several", "One", "", "MANY"] {
        let r: Result<Claims, _> = serde_json::from_value(json!({
            "format": "maeverify-claims/1",
            "claims": {"allows_vlan": {"value": "decimal", "values": values}}
        }));
        assert!(r.is_err(), "{values:?} was accepted");
    }
    // A claim with no value has nothing to hold many of.
    let mut c = claims();
    c.claims.insert(
        "up".into(),
        serde_json::from_value(json!({"value": "none", "values": "many"})).unwrap(),
    );
    let err = go_with(&people(), &c, json!({}), json!([]), &Good).unwrap_err();
    assert!(err.contains("cannot have many"), "{err}");
    // Declared one, or not at all, is the same registry.
    let one: Claims = serde_json::from_value(json!({
        "format": "maeverify-claims/1",
        "claims": {"vlan": {"value": "decimal", "values": "one"}}
    }))
    .unwrap();
    let unset: Claims = serde_json::from_value(json!({
        "format": "maeverify-claims/1",
        "claims": {"vlan": {"value": "decimal"}}
    }))
    .unwrap();
    assert_eq!(one, unset);
}

// --- Weight and independence -------------------------------------------------

fn rows(snap: &Json, formulas: &[(&str, &str)]) -> Vec<Row> {
    let (s, report) = decide(snap, formulas);
    basis(&s, &report, &BasisNames::default()).unwrap()
}

#[test]
fn an_unknown_asserter_weighs_stated_whatever_the_method() {
    let (snap, log) = go(
        json!({}),
        json!([
            version("vm-1", "8.0", json!({"asserted_by": "unknown"})),
            version("vm-2", "7.0", json!({"asserted_by": "person:p1"})),
            rec(
                "81-hw.txt",
                "host-1",
                "powered_on",
                json!({"method": "declared", "asserted_by": "unknown"})
            ),
            rec("83-net.txt", "vm-1", "vlan", json!({"value": "30"}))
        ]),
        &Good,
    );
    assert_eq!(log.verified, 4, "{log:?}");
    let has = |kind: &str, test: &str| format!("(exists (e {kind}) {test})");
    let r = rows(
        &snap,
        &[
            (
                "unknown",
                &has("evidence-vm/version", "(= (attr e value) \"8.0\")"),
            ),
            (
                "named",
                &has("evidence-vm/version", "(= (attr e value) \"7.0\")"),
            ),
            (
                "declared",
                &has("evidence-hypervisor/powered_on", "(= (attr e holds) #t)"),
            ),
            (
                "none-named",
                &has("evidence-vm/vlan", "(= (attr e value) \"30\")"),
            ),
        ],
    );
    let class: BTreeMap<&str, Class> = r.iter().map(|x| (x.id.as_str(), x.class)).collect();
    assert_eq!(class["unknown"], Class::Stated, "{r:?}");
    assert_eq!(class["named"], Class::Measured, "{r:?}");
    assert_eq!(class["declared"], Class::Stated, "not documented: {r:?}");
    assert_eq!(class["none-named"], Class::Measured, "{r:?}");
    let unknown = r.iter().find(|x| x.id == "unknown").unwrap();
    assert_eq!(unknown.evidence[0].asserted_by.as_deref(), Some("unknown"));
}

/// Two asserters, two accounts, or both: `at-least`'s distinct key counts
/// each, and an unknown asserter is never a second one.
#[test]
fn independence_is_counted_by_asserter_and_by_account() {
    const TWO_PEOPLE: &str =
        "(at-least 2 (e evidence-vm/version) (= (attr e value) \"8.0\") asserted_by)";
    const TWO_ACCOUNTS: &str =
        "(at-least 2 (e evidence-vm/version) (= (attr e value) \"8.0\") collector_account)";
    let both = format!("(and {TWO_PEOPLE} {TWO_ACCOUNTS})");
    let formulas = [
        ("people", TWO_PEOPLE),
        ("accounts", TWO_ACCOUNTS),
        ("both", both.as_str()),
    ];
    let pair = |p: [&str; 2], acct: [&str; 2]| {
        json!([
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by": p[0], "collector_account": acct[0]})
            ),
            version(
                "vm-1",
                "8.0",
                json!({"asserted_by": p[1], "collector_account": acct[1]})
            )
        ])
    };
    let cases = [
        (
            ["person:p1", "person:p1"],
            ["acct:1", "acct:2"],
            [false, true],
        ),
        (
            ["person:p1", "person:p2"],
            ["acct:1", "acct:1"],
            [true, false],
        ),
        (
            ["person:p1", "unknown"],
            ["acct:1", "acct:2"],
            [false, true],
        ),
        (["unknown", "unknown"], ["acct:1", "acct:2"], [false, true]),
        (
            ["person:p1", "person:p2"],
            ["acct:1", "acct:2"],
            [true, true],
        ),
    ];
    for (p, acct, [people, accounts]) in cases {
        let (snap, log) = go(json!({}), pair(p, acct), &Good);
        assert_eq!(log.verified, 2, "{log:?}");
        let v = verdicts(&snap, &formulas);
        let pass = |id: &str| v[id] == Verdict::Pass;
        let case = format!("{p:?} {acct:?}: {v:?}");
        assert_eq!(
            (pass("people"), pass("accounts")),
            (people, accounts),
            "{case}"
        );
        assert_eq!(pass("both"), people && accounts, "{case}");
        // The evidence kind is open: what is not proved is unknown, never a fail.
        assert!(v.values().all(|&x| x != Verdict::Fail), "{case}");
    }
}

/// A misdeclared asserter would weigh every record by its method alone.
#[test]
fn an_asserter_attribute_of_another_type_is_refused() {
    let (mut snap, _) = go(json!({}), json!([version("vm-1", "8.0", json!({}))]), &Good);
    for (_, k) in snap["schema"]["kinds"].as_object_mut().unwrap() {
        if let Some(t) = k["attrs"].get_mut("asserted_by") {
            *t = json!("bool");
        }
    }
    let (s, report) = decide(&snap, &[("r", "(exists (e evidence-vm/version) #t)")]);
    let e = basis(&s, &report, &BasisNames::default()).unwrap_err();
    assert!(e.contains("asserted_by"), "{e}");
}

/// A hand-written snapshot that spells the unknown asserter out is read as
/// the assembler's missing attribute: never weighed above stated.
#[test]
fn a_spelt_out_unknown_asserter_weighs_stated_too() {
    let (mut snap, _) = go(
        json!({}),
        json!([version("vm-1", "8.0", json!({"asserted_by": "person:p1"}))]),
        &Good,
    );
    let f = [(
        "r",
        "(exists (e evidence-vm/version) (= (attr e value) \"8.0\"))",
    )];
    assert_eq!(rows(&snap, &f)[0].class, Class::Measured);
    for o in snap["objects"].as_array_mut().unwrap() {
        if o["attrs"]["asserted_by"] == "person:p1" {
            o["attrs"]["asserted_by"] = json!("unknown");
        }
    }
    assert_eq!(rows(&snap, &f)[0].class, Class::Stated);
}
