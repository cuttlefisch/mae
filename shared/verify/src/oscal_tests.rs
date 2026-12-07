//! The OSCAL export (ADR-123 D8): what a reader that sees only the OSCAL
//! document is told, and that the document stays inside OSCAL's types.

use std::collections::BTreeSet;

use proptest::prelude::*;
use serde_json::{json, Value as Json};

use crate::api::{oscal, run_json};
use crate::oscal::{date_time, is_oscal_string, is_token, uuid_text, uuid_v5};
use crate::project::civil_days;

fn snapshot(instant: i64) -> String {
    json!({
        "format": "maeverify/1", "instant": instant,
        "schema": {"kinds": {
            "host": {"attrs": {"mfa": "bool", "zone": "sym"}},
            "svc": {"attrs": {"up": "bool"}}
        }},
        "closed": [
            {"kind": "host", "basis": ["inv"], "as_of": instant},
            {"kind": "svc", "basis": ["inv"], "as_of": instant}
        ],
        "objects": [
            {"id": "h1", "kind": "host", "attrs": {"mfa": true, "zone": "a"}},
            {"id": "h2", "kind": "host", "attrs": {"mfa": false, "zone": "b"}},
            {"id": "h3", "kind": "host", "attrs": {"zone": "c"}},
            {"id": "inv", "kind": "host", "attrs": {"mfa": true, "zone": "inv"}}
        ]
    })
    .to_string()
}

/// One requirement for every verdict, and a vacuous pass.
fn catalogue() -> String {
    json!({
        "format": "maeverify-catalogue/1",
        "max_closure_age": 1000,
        "requirements": [
            {"id": "r.pass", "formula": "(exists (h host) (= (attr h mfa) #t))", "quote": "A host uses MFA."},
            {"id": "r.fail", "formula": "(forall (h host) (= (attr h mfa) #t))"},
            {"id": "r.unknown", "formula": "(forall (h host) (or (= (attr h mfa) #t) (= (attr h zone) \"b\")))"},
            {"id": "r.refused", "formula": "(exists (h host) (= (attr h colour) #t))"},
            {"id": "r.not-checkable", "quote": "Staff are trained."},
            {"id": "r.vacuous", "formula": "(forall (s svc) (= (attr s up) #t))"}
        ]
    })
    .to_string()
}

fn export(snap: &str, cat: &str) -> Json {
    let (_, text) = oscal(snap, cat, None, None).expect("exports");
    serde_json::from_str(&text).unwrap()
}

fn result(doc: &Json) -> &Json {
    &doc["assessment-results"]["results"][0]
}

fn prop<'a>(item: &'a Json, name: &str) -> Option<&'a str> {
    item["props"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
        .and_then(|p| p["value"].as_str())
}

fn finding<'a>(doc: &'a Json, id: &str) -> &'a Json {
    result(doc)["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["target"]["target-id"] == id)
        .unwrap_or_else(|| panic!("no finding for {id}"))
}

// --- The building blocks, against outside oracles --------------------------

#[test]
fn a_v5_uuid_matches_rfc_9562s_example() {
    // RFC 9562 appendix A.4: the DNS namespace and "www.example.com".
    let dns = [
        0x6b, 0xa7, 0xb8, 0x10, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30,
        0xc8,
    ];
    assert_eq!(
        uuid_text(&uuid_v5(&dns, b"www.example.com")),
        "2ed6657d-e927-568b-95e1-2665a8aea6a2"
    );
}

#[test]
fn dates_are_exact_at_the_edges_oscal_allows() {
    assert_eq!(date_time(0).unwrap(), "1970-01-01T00:00:00Z");
    assert_eq!(date_time(951_782_400).unwrap(), "2000-02-29T00:00:00Z");
    assert_eq!(date_time(-2_208_988_800).unwrap(), "1900-01-01T00:00:00Z");
    assert_eq!(date_time(32_503_679_999).unwrap(), "2999-12-31T23:59:59Z");
    assert!(date_time(-2_208_988_801).is_err(), "1899 is outside OSCAL");
    assert!(date_time(32_503_680_000).is_err(), "3000 is outside OSCAL");
    assert!(date_time(i64::MIN).is_err());
    assert!(date_time(i64::MAX).is_err());
}

proptest! {
    /// The date written is the day an independent parser reads back, and
    /// the time of day is the remainder.
    #[test]
    fn a_date_reads_back_as_the_same_instant(t in -2_208_988_800i64..=32_503_679_999) {
        let text = date_time(t).unwrap();
        let day = civil_days(&text[..10]).expect("a valid calendar date");
        let h: i64 = text[11..13].parse().unwrap();
        let m: i64 = text[14..16].parse().unwrap();
        let s: i64 = text[17..19].parse().unwrap();
        prop_assert_eq!(day * 86_400 + h * 3600 + m * 60 + s, t);
        prop_assert!(text.ends_with('Z') && text.len() == 20);
    }

    /// Whatever `is_token` accepts matches OSCAL's token pattern, read
    /// char by char from the schema's definition.
    #[test]
    fn a_token_is_an_oscal_token(s in "\\PC{0,8}") {
        if is_token(&s) {
            let mut cs = s.chars();
            let first = cs.next().unwrap();
            prop_assert!(first.is_alphabetic() || first == '_');
            prop_assert!(cs.all(|c| c.is_alphanumeric() || ".-_".contains(c)));
        }
    }
}

#[test]
fn tokens_and_strings_refuse_what_oscal_refuses() {
    for bad in ["", "1a", "-a", ".a", "a:b", "a b", "a/b", "ñ"] {
        assert!(!is_token(bad), "{bad:?} is not a token");
    }
    for good in ["a", "_", "op.acc.1", "A-2_b.3"] {
        assert!(is_token(good), "{good:?} is a token");
    }
    for bad in [
        "",
        " a",
        "a ",
        "a\nb",
        "a\rb",
        "a\u{2028}b",
        "\u{feff}a",
        "a\t",
    ] {
        assert!(!is_oscal_string(bad), "{bad:?} is not an OSCAL string");
    }
    for good in ["a", "a b", "x.y/1", "ñ"] {
        assert!(is_oscal_string(good), "{good:?} is an OSCAL string");
    }
}

// --- What a reader of the document is told ---------------------------------

#[test]
fn only_a_pass_is_satisfied_and_the_verdict_is_always_stated() {
    let doc = export(&snapshot(100), &catalogue());
    let expect = [
        ("r.pass", "pass", "satisfied", "pass"),
        ("r.fail", "fail", "not-satisfied", "fail"),
        ("r.unknown", "unknown", "not-satisfied", "other"),
        ("r.refused", "refused", "not-satisfied", "other"),
        ("r.not-checkable", "not-checkable", "not-satisfied", "other"),
        ("r.vacuous", "pass", "satisfied", "pass"),
    ];
    for (id, verdict, state, reason) in expect {
        let f = finding(&doc, id);
        assert_eq!(prop(f, "verdict"), Some(verdict), "{id}");
        assert_eq!(f["target"]["status"]["state"], state, "{id}");
        assert_eq!(f["target"]["status"]["reason"], reason, "{id}");
        assert_eq!(f["target"]["type"], "objective-id", "{id}");
    }
    assert_eq!(prop(finding(&doc, "r.vacuous"), "vacuous"), Some("true"));
    assert_eq!(prop(finding(&doc, "r.pass"), "vacuous"), None);
    assert_eq!(finding(&doc, "r.pass")["description"], "A host uses MFA.");
}

#[test]
fn the_counts_match_the_report_and_cover_every_finding() {
    let (report, text) = oscal(&snapshot(100), &catalogue(), None, None).unwrap();
    let doc: Json = serde_json::from_str(&text).unwrap();
    let r = result(&doc);
    let n = &report.counts;
    for (name, k) in [
        ("pass-count", n.pass),
        ("fail-count", n.fail),
        ("unknown-count", n.unknown),
        ("refused-count", n.refused),
        ("not-checkable-count", n.not_checkable),
    ] {
        assert_eq!(prop(r, name), Some(k.to_string().as_str()), "{name}");
    }
    assert_eq!(
        (n.pass, n.fail, n.unknown, n.refused, n.not_checkable),
        (2, 1, 1, 1, 1)
    );
    assert_eq!(
        r["findings"].as_array().unwrap().len(),
        report.results.len()
    );
    let satisfied = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["target"]["status"]["state"] == "satisfied")
        .count();
    assert_eq!(satisfied, n.pass);
}

#[test]
fn only_what_the_prover_examined_is_observed() {
    let doc = export(&snapshot(100), &catalogue());
    let r = result(&doc);
    let observed: BTreeSet<&str> = r["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            assert_eq!(o["methods"], json!(["TEST"]));
            assert_eq!(o["collected"], "1970-01-01T00:01:40Z");
            o["uuid"].as_str().unwrap()
        })
        .collect();
    for f in r["findings"].as_array().unwrap() {
        let id = f["target"]["target-id"].as_str().unwrap();
        let related = f["related-observations"].as_array();
        match id {
            "r.refused" | "r.not-checkable" => assert!(related.is_none(), "{id}"),
            _ => {
                let u = related.expect(id)[0]["observation-uuid"].as_str().unwrap();
                assert!(
                    observed.contains(u),
                    "{id} points at an observation that exists"
                );
            }
        }
    }
    assert_eq!(observed.len(), 4);
    let unknown = r["observations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["title"] == "r.unknown")
        .unwrap();
    assert!(unknown["remarks"].as_str().unwrap().contains("Blocked by"));
}

#[test]
fn the_document_names_its_inputs_and_report_by_hash() {
    let (snap, cat) = (snapshot(100), catalogue());
    let doc = export(&snap, &cat);
    let r = result(&doc);
    let hex = |s: &str| crate::oscal::sha256_hex(s);
    assert_eq!(prop(r, "snapshot-sha256"), Some(hex(&snap).as_str()));
    assert_eq!(prop(r, "catalogue-sha256"), Some(hex(&cat).as_str()));
    // What `mae-verify run` writes to its report file: the pretty text and
    // a line end.
    let file = run_json(&snap, &cat, None).unwrap() + "\n";
    assert_eq!(prop(r, "report-sha256"), Some(hex(&file).as_str()));
    assert_eq!(
        doc["assessment-results"]["import-ap"]["href"],
        format!("urn:mae:verify:catalogue:sha256:{}", hex(&cat))
    );
}

// --- Identity ----------------------------------------------------------------

fn uuids(doc: &Json, out: &mut Vec<String>) {
    match doc {
        Json::Object(m) => {
            for (k, v) in m {
                if k == "uuid" {
                    out.push(v.as_str().unwrap().to_string());
                }
                uuids(v, out);
            }
        }
        Json::Array(a) => a.iter().for_each(|v| uuids(v, out)),
        _ => {}
    }
}

#[test]
fn the_same_inputs_export_the_same_document_and_other_inputs_do_not() {
    let (snap, cat) = (snapshot(100), catalogue());
    let a = oscal(&snap, &cat, None, None).unwrap().1;
    assert_eq!(a, oscal(&snap, &cat, None, None).unwrap().1);

    let doc: Json = serde_json::from_str(&a).unwrap();
    let mut all = Vec::new();
    uuids(&doc, &mut all);
    let unique: BTreeSet<&String> = all.iter().collect();
    assert_eq!(unique.len(), all.len(), "every UUID is distinct");
    for u in &all {
        let b = u.as_bytes();
        assert_eq!((b[14], b[8], b[13]), (b'5', b'-', b'-'), "{u} is version 5");
        assert!(
            matches!(b[19], b'8' | b'9' | b'a' | b'b'),
            "{u} has the RFC variant"
        );
    }

    // The same requirements written differently, and a later instant: each
    // is a different document.
    let doc_uuid =
        |t: &str| serde_json::from_str::<Json>(t).unwrap()["assessment-results"]["uuid"].clone();
    let respaced = format!("{cat} ");
    assert_ne!(
        doc_uuid(&a),
        doc_uuid(&oscal(&snap, &respaced, None, None).unwrap().1)
    );
    assert_ne!(
        doc_uuid(&a),
        doc_uuid(&oscal(&snapshot(101), &cat, None, None).unwrap().1)
    );
}

// --- Refusals ----------------------------------------------------------------

#[test]
fn an_id_or_level_oscal_cannot_carry_is_refused_not_rewritten() {
    let snap = snapshot(100);
    for id in ["1.2", "a:b", "acceso ñ", "a b"] {
        let cat = json!({
            "format": "maeverify-catalogue/1", "max_closure_age": 1000,
            "requirements": [{"id": id, "formula": "(exists (h host) (= (attr h mfa) #t))"}]
        })
        .to_string();
        let e = oscal(&snap, &cat, None, None).unwrap_err();
        assert!(e.contains("not an OSCAL token"), "{id}: {e}");
    }
    let cat = json!({
        "format": "maeverify-catalogue/1", "max_closure_age": 1000,
        "levels": [" high"],
        "requirements": [{"id": "r", "formula": "(exists (h host) (= (attr h mfa) #t))"}]
    })
    .to_string();
    assert!(oscal(&snap, &cat, Some(" high"), None).is_err());
    assert!(
        oscal(&snap, &cat, None, None).is_ok(),
        "no level decided, none exported"
    );
}

#[test]
fn an_instant_outside_oscals_years_is_refused() {
    assert!(oscal(&snapshot(-2_208_988_801), &catalogue(), None, None).is_err());
    assert!(oscal(&snapshot(32_503_680_000), &catalogue(), None, None).is_err());
}

#[test]
fn a_report_with_no_applicable_requirement_claims_no_control() {
    let cat = json!({
        "format": "maeverify-catalogue/1", "max_closure_age": 1000,
        "levels": ["low", "high"],
        "requirements": [{"id": "r", "level": "high", "formula": "(exists (h host) (= (attr h mfa) #t))"}]
    })
    .to_string();
    let (_, text) = oscal(&snapshot(100), &cat, Some("low"), None).unwrap();
    let doc: Json = serde_json::from_str(&text).unwrap();
    let r = result(&doc);
    let sel = &r["reviewed-controls"]["control-selections"][0];
    assert!(sel.get("include-all").is_none() && sel.get("include-controls").is_none());
    assert!(r.get("findings").is_none() && r.get("observations").is_none());
}
