//! The worked evidence example (`examples/evidence/`, documented in
//! `docs/verification/evidence-requirements.md`): it decides as documented,
//! and each gap a collector can leave changes exactly the verdicts the
//! document says it does, and no others.

use std::collections::BTreeMap;

use serde_json::{json, Value as Json};

use crate::api::run_json;

const SNAPSHOT: &str = include_str!("../examples/evidence/snapshot.json");
const CATALOGUE: &str = include_str!("../examples/evidence/catalogue.json");
const DAY: i64 = 86_400;

fn verdicts(snapshot: &Json) -> BTreeMap<String, String> {
    let text = run_json(&snapshot.to_string(), CATALOGUE, None).expect("decides");
    let report: Json = serde_json::from_str(&text).unwrap();
    report["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_string(),
                r["verdict"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn base() -> Json {
    serde_json::from_str(SNAPSHOT).unwrap()
}

fn instant(s: &Json) -> i64 {
    s["instant"].as_i64().unwrap()
}

fn object<'a>(s: &'a mut Json, id: &str) -> &'a mut Json {
    s["objects"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|o| o["id"] == id)
        .unwrap_or_else(|| panic!("no object {id}"))
}

fn set(s: &mut Json, id: &str, key: &str, v: Json) {
    object(s, id)["attrs"][key] = v;
}

fn push(s: &mut Json, o: Json) {
    s["objects"].as_array_mut().unwrap().push(o);
}

fn open(s: &mut Json, kind: &str) {
    let closed = s["closed"].as_array_mut().unwrap();
    let before = closed.len();
    closed.retain(|c| c["kind"] != kind);
    assert_eq!(closed.len() + 1, before, "{kind} was closed once");
}

fn evidence(s: &Json, id: &str, src: &str, method: &str, holds: bool, age: i64) -> Json {
    json!({"id": id, "kind": "evidence", "from": src, "to": "web-1", "attrs": {
        "claim": "mfa", "holds": holds, "method": method,
        "collected_at": instant(s) - age, "verified": true,
        "raw_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    }})
}

const ALL_PASS: [(&str, &str); 5] = [
    ("evidence.consistent", "pass"),
    ("inventory.reconciled", "pass"),
    ("mfa.servers", "pass"),
    ("procedures.four-eyes", "pass"),
    ("staff.trained", "not-checkable"),
];

#[test]
fn the_example_decides_as_documented() {
    let want: BTreeMap<String, String> = ALL_PASS
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(verdicts(&base()), want);
}

type Gap = fn(&mut Json);

/// A gap, and the verdicts that differ from the example's because of it.
/// Every other verdict must stay as it was.
type Case = (&'static str, Gap, Vec<(&'static str, &'static str)>);

fn gaps() -> Vec<Case> {
    [
        record_gaps(),
        source_gaps(),
        inventory_gaps(),
        procedure_gaps(),
    ]
    .concat()
}

/// What the collector recorded about each piece of evidence.
fn record_gaps() -> Vec<Case> {
    vec![
        // --- Evidence ---------------------------------------------------
        (
            "an inferred record counts for nothing",
            |s| set(s, "ev.web-1.idp", "method", json!("inferred")),
            vec![("mfa.servers", "fail")],
        ),
        (
            "a record whose signature did not verify counts for nothing",
            |s| set(s, "ev.web-1.idp", "verified", json!(false)),
            vec![("mfa.servers", "fail")],
        ),
        (
            "a record not known to be verified is unknown",
            |s| {
                object(s, "ev.web-1.idp")["attrs"]
                    .as_object_mut()
                    .unwrap()
                    .remove("verified");
            },
            vec![("mfa.servers", "unknown")],
        ),
        (
            "a stale record counts for nothing",
            |s| {
                let t = instant(s) - 40 * DAY;
                set(s, "ev.web-1.idp", "collected_at", json!(t));
            },
            vec![("mfa.servers", "fail")],
        ),
        (
            "a record from the future counts for nothing",
            |s| {
                let t = instant(s) + DAY;
                set(s, "ev.web-1.idp", "collected_at", json!(t));
            },
            vec![("mfa.servers", "fail")],
        ),
    ]
}

/// Where evidence came from, and evidence against a claim.
fn source_gaps() -> Vec<Case> {
    vec![
        (
            "with no closed register of sources, too few sources is unknown, not a fail",
            |s| {
                open(s, "source");
                set(s, "ev.web-1.idp", "method", json!("inferred"));
            },
            vec![("mfa.servers", "unknown")],
        ),
        (
            "two records from one source are one source",
            |s| {
                let e = evidence(s, "ev.web-1.scan-2", "src.scanner", "observed", true, DAY);
                push(s, e);
                set(s, "ev.web-1.idp", "method", json!("inferred"));
            },
            vec![("mfa.servers", "fail")],
        ),
        (
            "a usable contradicting record fails the requirement and the consistency check",
            |s| {
                let e = evidence(s, "ev.web-1.scan-no", "src.scanner", "observed", false, DAY);
                push(s, e);
            },
            vec![("mfa.servers", "fail"), ("evidence.consistent", "fail")],
        ),
        (
            "an inferred contradicting record changes nothing",
            |s| {
                let e = evidence(
                    s,
                    "ev.web-1.assistant-no",
                    "src.agent",
                    "inferred",
                    false,
                    DAY,
                );
                push(s, e);
            },
            vec![],
        ),
        (
            "without a complete evidence log, no contradiction can be ruled out",
            |s| open(s, "evidence"),
            vec![
                ("mfa.servers", "unknown"),
                ("evidence.consistent", "unknown"),
            ],
        ),
    ]
}

/// What the inventory claims is complete.
fn inventory_gaps() -> Vec<Case> {
    vec![
        // --- Inventory --------------------------------------------------
        (
            "without a complete inventory, 'every server' is unknown",
            |s| open(s, "asset"),
            vec![("mfa.servers", "unknown")],
        ),
        (
            "a server with no evidence fails",
            |s| {
                push(
                    s,
                    json!({"id": "web-2", "kind": "asset", "attrs": {"class": "server"}}),
                )
            },
            vec![("mfa.servers", "fail")],
        ),
        (
            "a server whose class is not known is unknown",
            |s| push(s, json!({"id": "web-2", "kind": "asset", "attrs": {}})),
            vec![("mfa.servers", "unknown")],
        ),
        (
            "an inventory claim older than the catalogue allows is not relied on",
            |s| {
                let t = instant(s) - 2 * DAY;
                for c in s["closed"].as_array_mut().unwrap() {
                    if c["kind"] == "asset" {
                        c["as_of"] = json!(t);
                    }
                }
            },
            vec![("mfa.servers", "unknown")],
        ),
        (
            "a reconciliation against one inventory is not shown to be enough",
            |s| set(s, "rec.inventory", "inventories", json!(1)),
            vec![("inventory.reconciled", "unknown")],
        ),
    ]
}

/// Procedures, their runs, and who performed and approved them.
fn procedure_gaps() -> Vec<Case> {
    vec![
        // --- Procedures -------------------------------------------------
        (
            "self-approval fails",
            |s| object(s, "run.2025-11-20.ok")["to"] = json!("ana"),
            vec![("procedures.four-eyes", "fail")],
        ),
        (
            "approval by an agent fails",
            |s| object(s, "run.2025-11-20.ok")["to"] = json!("bot-1"),
            vec![("procedures.four-eyes", "fail")],
        ),
        (
            "an approver who also performed it fails",
            |s| {
                push(
                    s,
                    json!({"id": "run.2025-11-20.by-2", "kind": "performed-by",
                            "from": "run.2025-11-20", "to": "luis"}),
                )
            },
            vec![("procedures.four-eyes", "fail")],
        ),
        (
            "without a complete record of performers, four eyes is unknown",
            |s| open(s, "performed-by"),
            vec![("procedures.four-eyes", "unknown")],
        ),
        (
            "an execution outside its period fails",
            |s| {
                let t = instant(s) - 40 * DAY;
                set(s, "run.2025-11-20", "at", json!(t));
            },
            vec![("procedures.four-eyes", "fail")],
        ),
        (
            "an execution whose record did not verify fails",
            |s| set(s, "run.2025-11-20", "verified", json!(false)),
            vec![("procedures.four-eyes", "fail")],
        ),
        (
            "without a complete list of procedures, 'every procedure' is unknown",
            |s| open(s, "procedure"),
            vec![("procedures.four-eyes", "unknown")],
        ),
        (
            "a procedure never executed fails",
            |s| {
                push(
                    s,
                    json!({"id": "proc.access-review", "kind": "procedure",
                            "attrs": {"period": 7_776_000}}),
                )
            },
            vec![("procedures.four-eyes", "fail")],
        ),
    ]
}

#[test]
fn each_gap_changes_exactly_the_verdicts_documented() {
    let baseline = verdicts(&base());
    let mut failures = Vec::new();
    for (name, gap, changes) in gaps() {
        let mut s = base();
        gap(&mut s);
        let mut want = baseline.clone();
        for (id, v) in &changes {
            assert!(want.contains_key(*id), "{name}: no requirement {id}");
            want.insert(id.to_string(), v.to_string());
        }
        let got = verdicts(&s);
        if got != want {
            failures.push(format!("{name}:\n  want {want:?}\n  got  {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_example_exports_and_its_definitions_are_all_used() {
    // The definitions are the shared library the document points people at:
    // each one must be reached by some requirement, or it is untested.
    let cat: Json = serde_json::from_str(CATALOGUE).unwrap();
    let text: String = cat["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .chain(cat["definitions"].as_array().unwrap())
        .map(|r| format!("{} {}", r["formula"], r["body"]))
        .collect();
    for d in cat["definitions"].as_array().unwrap() {
        let name = d["name"].as_str().unwrap();
        assert!(text.contains(&format!("({name} ")), "{name} is never used");
    }
    let (_, doc) = crate::api::oscal(SNAPSHOT, CATALOGUE, None, None).expect("exports");
    assert!(doc.contains("\"satisfied\""));
}
