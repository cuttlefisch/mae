//! What a verdict rests on (`basis`): the worked evidence example, varied
//! per case, so that each test names the record that must, or must not, be
//! in a row's basis, and the certificate it would wrongly be read from.

use std::collections::BTreeSet;

use serde_json::{json, Value as Json};

use crate::basis::{basis, basis_report, BasisNames, BasisReport, Class, Row, BASIS_FORMAT};
use crate::model::Snapshot;
use crate::report::{run, Catalogue, Report, Verdict};

const SNAPSHOT: &str = include_str!("../examples/evidence/snapshot.json");
const CATALOGUE: &str = include_str!("../examples/evidence/catalogue.json");
const DAY: i64 = 86_400;
const MONTH: i64 = 30 * DAY;

fn base() -> Json {
    serde_json::from_str(SNAPSHOT).unwrap()
}

fn cat() -> Json {
    serde_json::from_str(CATALOGUE).unwrap()
}

/// The example's definitions, with these requirements as well as its own.
fn with(reqs: Json) -> Json {
    let mut c = cat();
    c["requirements"]
        .as_array_mut()
        .unwrap()
        .extend(reqs.as_array().unwrap().iter().cloned());
    c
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

fn evidence(s: &Json, id: &str, src: &str, method: &str, holds: bool, age: i64) -> Json {
    json!({"id": id, "kind": "evidence", "from": src, "to": "web-1", "attrs": {
        "claim": "mfa", "holds": holds, "method": method,
        "collected_at": instant(s) - age, "verified": true,
        "raw_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    }})
}

fn decide(s: &Json, c: &Json) -> (Snapshot, Report) {
    let snap = Snapshot::from_value(s).expect("a valid snapshot");
    let c: Catalogue = serde_json::from_value(c.clone()).expect("a valid catalogue");
    let report = run(&snap, &c, None).expect("decides");
    (snap, report)
}

fn rows(s: &Json, c: &Json) -> Vec<Row> {
    let (snap, report) = decide(s, c);
    basis(&snap, &report, &BasisNames::default()).expect("a basis")
}

fn row(rows: &[Row], id: &str) -> Row {
    rows.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row {id}"))
        .clone()
}

fn one(s: &Json, c: &Json, id: &str) -> Row {
    row(&rows(s, c), id)
}

/// A requirement `id` with `formula`, decided over `s`.
fn req(s: &Json, id: &str, formula: &str) -> Row {
    one(s, &with(json!([{"id": id, "formula": formula}])), id)
}

fn ev(r: &Row) -> Vec<&str> {
    r.evidence.iter().map(|e| e.id.as_str()).collect()
}

fn ev_set(r: &Row) -> BTreeSet<&str> {
    r.evidence.iter().map(|e| e.id.as_str()).collect()
}

fn set_of<'a>(ids: &[&'a str]) -> BTreeSet<&'a str> {
    ids.iter().copied().collect()
}

/// The certificate the report gives for `id`, as JSON text: what a reader
/// that counted every mentioned object would read.
fn cert_text(s: &Json, c: &Json, id: &str) -> String {
    let (_, report) = decide(s, c);
    let r = report.results.iter().find(|r| r.id == id).unwrap();
    serde_json::to_string(r.certificate.as_ref().expect("a certificate")).unwrap()
}

const MFA_RECORDS: [&str; 4] = [
    "ev.web-1.scan",
    "ev.web-1.idp",
    "ev.db-1.scan",
    "ev.db-1.idp",
];

#[test]
fn a_pass_on_the_snapshots_own_attributes_is_stated_never_measured() {
    let rs = rows(&base(), &cat());
    // Not vacuous: the same snapshot does give a measured row.
    assert_eq!(row(&rs, "mfa.servers").class, Class::Measured);

    let inv = row(&rs, "inventory.reconciled");
    assert_eq!(inv.verdict, Verdict::Pass);
    assert_eq!(inv.class, Class::Stated);
    assert_eq!(inv.objects, ["rec.inventory"]);
    assert!(inv.evidence.is_empty());

    let proc = row(&rs, "procedures.four-eyes");
    assert_eq!(proc.verdict, Verdict::Pass);
    assert_eq!(proc.class, Class::Stated);
    assert!(proc.evidence.is_empty());
    assert!(proc.objects.contains(&"run.2025-11-20".to_string()));

    // A system map's attribute alone.
    let r = req(
        &base(),
        "a-server",
        "(exists (a asset) (= (attr a class) \"server\"))",
    );
    assert_eq!((r.verdict, r.class), (Verdict::Pass, Class::Stated));
    assert_eq!(r.objects, ["web-1"]);
    assert_eq!(r.oldest_age, None);
}

#[test]
fn a_record_reached_only_through_a_universal_is_not_basis() {
    let (s, c) = (base(), cat());
    let rs = rows(&s, &c);

    // `contradicted` is an exists proved false: an `each` over every
    // record, the inferred one included. It is in the certificate and not in
    // the basis.
    let mfa = row(&rs, "mfa.servers");
    assert!(cert_text(&s, &c, "mfa.servers").contains("ev.db-1.assistant"));
    assert!(!mfa.objects.contains(&"ev.db-1.assistant".to_string()));
    // The sources `shown 2` counts are basis; the assets the `forall`
    // enumerates are not.
    for id in ["src.scanner", "src.idp"] {
        assert!(mfa.objects.contains(&id.to_string()), "{id}");
    }
    assert!(!mfa.objects.contains(&"laptop-7".to_string()));
    assert_eq!(ev_set(&mfa), set_of(&MFA_RECORDS));

    // The consistency check ranges over every pair of records, and rests on
    // none of them.
    let con = row(&rs, "evidence.consistent");
    let text = cert_text(&s, &c, "evidence.consistent");
    for id in MFA_RECORDS.iter().chain(&["ev.db-1.assistant"]) {
        assert!(text.contains(id), "the certificate enumerates {id}");
    }
    assert_eq!((con.verdict, con.class), (Verdict::Pass, Class::Stated));
    assert!(con.objects.is_empty() && con.evidence.is_empty());

    // So does a universal whose every item is proved true, about observed
    // and verified records: an `each` is never basis, whatever its claim.
    let all = req(
        &base(),
        "all-verified",
        "(forall (e evidence) (= (attr e verified) #t))",
    );
    assert_eq!((all.verdict, all.class), (Verdict::Pass, Class::Stated));
    assert!(all.objects.is_empty());
}

#[test]
fn an_inferred_record_never_makes_a_row_measured() {
    // A pass that rests on the inferred record alone, verified and fresh.
    let r = req(
        &base(),
        "inferred",
        "(exists (e evidence) (= (attr e method) \"inferred\"))",
    );
    assert_eq!(r.verdict, Verdict::Pass);
    assert_eq!(ev(&r), ["ev.db-1.assistant"]);
    assert_eq!(r.evidence[0].method.as_deref(), Some("inferred"));
    assert_eq!(r.evidence[0].verified, Some(true));
    assert_eq!(r.evidence[0].weight, Class::Stated);
    assert_eq!(r.class, Class::Stated);

    // A fail whose counterexample is the inferred record: listed, and the
    // row still not measured.
    let f = req(
        &base(),
        "none-inferred",
        "(forall (e evidence) (not (= (attr e method) \"inferred\")))",
    );
    assert_eq!(f.verdict, Verdict::Fail);
    assert_eq!(ev(&f), ["ev.db-1.assistant"]);
    assert_eq!(f.class, Class::Stated);

    // Beside a declared record, it adds nothing: documented.
    let both = req(
        &base(),
        "inferred-and-declared",
        "(and (exists (e evidence) (= (attr e method) \"inferred\")) \
              (exists (e evidence) (= (attr e method) \"declared\")))",
    );
    assert_eq!(ev(&both), ["ev.db-1.assistant", "ev.web-1.idp"]);
    assert_eq!(both.class, Class::Documented);
}

#[test]
fn an_unverified_record_lends_no_weight() {
    let observed = "(exists (e evidence) (= (attr e method) \"observed\"))";
    for v in [json!(false), Json::Null] {
        let mut s = base();
        for id in ["ev.web-1.scan", "ev.db-1.scan"] {
            set(&mut s, id, "verified", v.clone());
        }
        let r = req(&s, "observed", observed);
        assert_eq!(r.verdict, Verdict::Pass);
        assert_eq!(ev(&r), ["ev.web-1.scan"]);
        assert_eq!(r.evidence[0].verified, v.as_bool());
        assert_eq!(r.class, Class::Stated, "verified {v}");

        // A catalogue that does not model verification weighs the method.
        let (snap, report) = decide(&s, &with(json!([{"id": "observed", "formula": observed}])));
        let names = BasisNames {
            verified: None,
            ..BasisNames::default()
        };
        let r = row(&basis(&snap, &report, &names).unwrap(), "observed");
        assert_eq!(r.class, Class::Measured);
    }
}

#[test]
fn observed_and_declared_together_is_measured_and_lists_both() {
    let mfa = one(&base(), &cat(), "mfa.servers");
    assert_eq!(mfa.class, Class::Measured);
    let methods: BTreeSet<_> = mfa
        .evidence
        .iter()
        .map(|e| e.method.as_deref().unwrap())
        .collect();
    assert_eq!(methods, set_of(&["observed", "declared"]));
    let weights: BTreeSet<_> = mfa.evidence.iter().map(|e| e.weight).collect();
    assert_eq!(weights, [Class::Documented, Class::Measured].into());

    // Without the observed records, the same pass is documented; with one
    // back, measured again.
    for (method, want) in [
        ("declared", Class::Documented),
        ("attested", Class::Documented),
    ] {
        let mut s = base();
        set(&mut s, "ev.web-1.scan", "method", json!(method));
        set(&mut s, "ev.db-1.scan", "method", json!(method));
        let r = one(&s, &cat(), "mfa.servers");
        assert_eq!((r.verdict, r.class), (Verdict::Pass, want), "{method}");
        assert_eq!(ev_set(&r), set_of(&MFA_RECORDS));
        set(&mut s, "ev.db-1.scan", "method", json!("observed"));
        assert_eq!(one(&s, &cat(), "mfa.servers").class, Class::Measured);
    }
}

#[test]
fn a_fails_basis_is_its_counterexample() {
    // A usable record says MFA is off on web-1.
    let mut s = base();
    let no = evidence(
        &s,
        "ev.web-1.scan-no",
        "src.scanner",
        "observed",
        false,
        DAY,
    );
    push(&mut s, no);
    let rs = rows(&s, &cat());
    let mfa = row(&rs, "mfa.servers");
    assert_eq!(mfa.verdict, Verdict::Fail);
    assert_eq!(mfa.objects, ["web-1", "ev.web-1.scan-no"]);
    assert_eq!(mfa.class, Class::Measured);

    // The consistency check's counterexample: two records that disagree.
    let con = row(&rs, "evidence.consistent");
    assert_eq!(con.verdict, Verdict::Fail);
    assert_eq!(con.evidence.len(), 2);
    assert!(ev(&con).contains(&"ev.web-1.scan-no"));
    assert!(ev(&con)
        .iter()
        .any(|e| ["ev.web-1.scan", "ev.web-1.idp"].contains(e)));

    // A fail on an absence (one usable source left for web-1) rests on the
    // server alone: the record that is there is not its counterexample.
    let mut s = base();
    set(&mut s, "ev.web-1.idp", "method", json!("inferred"));
    let mfa = one(&s, &cat(), "mfa.servers");
    assert_eq!(mfa.verdict, Verdict::Fail);
    assert_eq!(mfa.objects, ["web-1"]);
    assert_eq!(mfa.class, Class::Stated);
}

#[test]
fn polarity_comes_from_the_proof_not_the_formula_as_written() {
    // One proposition, written twice: the same witness, the same basis.
    let s = base();
    let direct = req(
        &s,
        "direct",
        "(exists (e evidence) (= (attr e method) \"observed\"))",
    );
    let negated = req(
        &s,
        "negated",
        "(not (forall (e evidence) (not (= (attr e method) \"observed\"))))",
    );
    assert_eq!(negated.verdict, Verdict::Pass);
    assert_eq!(direct.objects, ["ev.web-1.scan"]);
    assert_eq!(negated.objects, direct.objects);
    assert_eq!(negated.class, Class::Measured);

    // A failed implication rests on what makes its antecedent true.
    let imp = req(
        &s,
        "imp",
        "(implies (exists (e evidence) (= (attr e method) \"observed\")) \
                  (exists (e evidence) (= (attr e method) \"attested\")))",
    );
    assert_eq!(imp.verdict, Verdict::Fail);
    assert_eq!(imp.objects, ["ev.web-1.scan"]);
    // A passing one, with its antecedent refuted over a closed kind, on
    // nothing.
    let vac = req(
        &s,
        "vac",
        "(implies (exists (e evidence) (= (attr e method) \"attested\")) #f)",
    );
    assert_eq!(vac.verdict, Verdict::Pass);
    assert!(vac.objects.is_empty());
}

#[test]
fn ages_are_exact_at_the_boundaries() {
    let mut s = base();
    let t = instant(&s);
    // In the certificate's order the ages are neither rising nor falling:
    // the oldest second, the newest last.
    set(&mut s, "ev.web-1.idp", "collected_at", json!(t - MONTH));
    set(&mut s, "ev.db-1.idp", "collected_at", json!(t));
    let closed = s["closed"].as_array_mut().unwrap();
    for c in closed.iter_mut() {
        if c["kind"] == "evidence" {
            c["as_of"] = json!(t);
        }
        if c["kind"] == "asset" {
            c["as_of"] = json!(t - DAY);
        }
    }
    let mfa = one(&s, &cat(), "mfa.servers");
    assert_eq!(mfa.verdict, Verdict::Pass);
    let ages: Vec<_> = mfa
        .evidence
        .iter()
        .map(|e| (e.id.as_str(), e.age.unwrap()))
        .collect();
    assert_eq!(
        ages,
        [
            ("ev.web-1.scan", 2 * DAY),
            ("ev.web-1.idp", MONTH),
            ("ev.db-1.scan", 3 * DAY),
            ("ev.db-1.idp", 0),
        ]
    );
    assert_eq!((mfa.oldest_age, mfa.newest_age), (Some(MONTH), Some(0)));
    let closures: Vec<_> = mfa
        .closures
        .iter()
        .map(|c| (c.kind.as_str(), c.age, c.basis.clone()))
        .collect();
    assert_eq!(
        closures,
        [
            ("asset", DAY, vec!["rec.inventory".to_string()]),
            ("evidence", 0, vec!["rec.logs".to_string()]),
        ]
    );
    assert_eq!(mfa.closures[1].as_of, t);

    // A record dated after the instant has a negative age.
    let mut s = base();
    set(&mut s, "ev.web-1.scan", "collected_at", json!(t + 1));
    let r = req(
        &s,
        "future",
        "(exists (e evidence) (< instant (attr e collected_at)))",
    );
    assert_eq!(ev(&r), ["ev.web-1.scan"]);
    assert_eq!((r.oldest_age, r.newest_age), (Some(-1), Some(-1)));
    // One whose date is unknown has none, and moves neither bound.
    let mut s = base();
    object(&mut s, "ev.db-1.assistant")["attrs"]
        .as_object_mut()
        .unwrap()
        .remove("collected_at");
    let r = req(
        &s,
        "two",
        "(and (exists (e evidence) (= (attr e method) \"inferred\")) \
              (exists (e evidence) (= (attr e method) \"declared\")))",
    );
    assert_eq!(r.evidence[0].age, None);
    assert_eq!((r.oldest_age, r.newest_age), (Some(DAY), Some(DAY)));
}

#[test]
fn unknown_refused_and_not_checkable_are_undecided_with_no_basis() {
    let mut s = base();
    // Without a complete evidence log: two unknowns.
    s["closed"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["kind"] != "evidence");
    let c = with(json!([{"id": "bad", "formula": "(exists (z nothing) #t)"}]));
    let rs = rows(&s, &c);
    for (id, verdict) in [
        ("mfa.servers", Verdict::Unknown),
        ("evidence.consistent", Verdict::Unknown),
        ("bad", Verdict::Refused),
        ("staff.trained", Verdict::NotCheckable),
    ] {
        let r = row(&rs, id);
        assert_eq!(r.verdict, verdict, "{id}");
        assert_eq!(r.class, Class::Undecided, "{id}");
        assert!(r.objects.is_empty() && r.evidence.is_empty() && r.closures.is_empty());
        assert_eq!((r.oldest_age, r.newest_age, r.picked), (None, None, None));
    }
    // The rest are still described.
    assert_eq!(row(&rs, "inventory.reconciled").class, Class::Stated);
}

fn method_req(id: &str, method: &str) -> Json {
    json!({"id": id, "formula": format!("(exists (e evidence) (= (attr e method) \"{method}\"))")})
}

#[test]
fn an_any_of_group_rests_on_the_alternative_it_picks() {
    // The first alternative has no formula, so the group's `or` is over the
    // other two and picks index 1: the third alternative, not the second.
    let c = with(json!([
        {"id": "alt.none"},
        method_req("alt.attested", "attested"),
        method_req("alt.declared", "declared"),
        {"id": "group", "any_of": ["alt.none", "alt.attested", "alt.declared"]}
    ]));
    let rs = rows(&base(), &c);
    let g = row(&rs, "group");
    let alt = row(&rs, "alt.declared");
    assert_eq!(row(&rs, "alt.attested").verdict, Verdict::Fail);
    assert_eq!(g.verdict, Verdict::Pass);
    assert_eq!(g.picked.as_deref(), Some("alt.declared"));
    assert_eq!(g.objects, alt.objects);
    assert_eq!(ev(&g), ["ev.web-1.idp"]);
    assert_eq!(g.class, Class::Documented);
    assert_eq!(alt.picked, None);

    // Picking the observed one instead makes the group measured.
    let c = with(json!([
        method_req("alt.attested", "attested"),
        method_req("alt.observed", "observed"),
        {"id": "group", "any_of": ["alt.attested", "alt.observed"]}
    ]));
    let g = one(&base(), &c, "group");
    assert_eq!(g.picked.as_deref(), Some("alt.observed"));
    assert_eq!((ev(&g), g.class), (vec!["ev.web-1.scan"], Class::Measured));

    // A failing group rests on every alternative's counterexample.
    let c = with(json!([
        {"id": "f.observed", "formula": "(forall (e evidence) (= (attr e method) \"observed\"))"},
        {"id": "f.declared", "formula": "(forall (e evidence) (= (attr e method) \"declared\"))"},
        {"id": "group", "any_of": ["f.observed", "f.declared"]}
    ]));
    let rs = rows(&base(), &c);
    let g = row(&rs, "group");
    assert_eq!((g.verdict, g.picked.clone()), (Verdict::Fail, None));
    let mut want = row(&rs, "f.observed").objects;
    want.extend(row(&rs, "f.declared").objects);
    assert_eq!(g.objects, want);
    assert_eq!(g.objects.len(), 2);
}

#[test]
fn a_report_not_decided_over_this_snapshot_is_refused() {
    let names = BasisNames::default();
    let (snap, report) = decide(&base(), &cat());
    assert!(basis(&snap, &report, &names).is_ok());

    // Another snapshot: a record more, so the `each` over records is short.
    let mut s = base();
    let no = evidence(&s, "ev.web-1.x", "src.agent", "inferred", true, DAY);
    push(&mut s, no);
    let other = Snapshot::from_value(&s).unwrap();
    let e = basis(&other, &report, &names).unwrap_err();
    assert!(e.contains("does not prove"), "{e}");

    // Another instant.
    let mut s = base();
    s["instant"] = json!(instant(&s) + 1);
    let later = Snapshot::from_value(&s).unwrap();
    assert!(basis(&later, &report, &names).is_err());

    let forged = |f: &dyn Fn(&mut Report)| {
        let mut r = report.clone();
        f(&mut r);
        basis(&snap, &r, &names).unwrap_err()
    };
    // A witness swapped for an object that does not satisfy the claim.
    let swap = forged(&|r| {
        let i = r
            .results
            .iter()
            .position(|x| x.id == "inventory.reconciled")
            .unwrap();
        let mut j = serde_json::to_value(r.results[i].certificate.clone()).unwrap();
        assert_eq!(j["id"], "rec.inventory");
        j["id"] = json!("rec.logs");
        r.results[i].certificate = Some(serde_json::from_value(j).unwrap());
    });
    assert!(swap.contains("inventory.reconciled"), "{swap}");
    // A formula that does not have its hash, and closure claims the
    // certificate does not use.
    forged(&|r| r.results[0].formula_sha256 = Some("0".repeat(64)));
    forged(&|r| {
        let i = r
            .results
            .iter()
            .position(|x| x.id == "mfa.servers")
            .unwrap();
        r.results[i].closures.pop();
    });
    forged(&|r| r.format = "maeverify-report/2".to_string());

    // Names the schema does not have.
    for n in [
        BasisNames {
            evidence: "evidense".to_string(),
            ..BasisNames::default()
        },
        BasisNames {
            method: "how".to_string(),
            ..BasisNames::default()
        },
        BasisNames {
            collected_at: "claim".to_string(),
            ..BasisNames::default()
        },
        BasisNames {
            measured: vec!["observed".to_string(), "declared".to_string()],
            ..BasisNames::default()
        },
    ] {
        assert!(basis(&snap, &report, &n).is_err(), "{n:?}");
    }
}

#[test]
fn the_evidence_names_are_parameters() {
    let rename = |t: &str| {
        t.replace("evidence", "record")
            .replace("method", "how")
            .replace("collected_at", "seen")
            .replace("\"observed\"", "\"probed\"")
            .replace("\\\"observed\\\"", "\\\"probed\\\"")
    };
    let s: Json = serde_json::from_str(&rename(SNAPSHOT)).unwrap();
    let c: Json = serde_json::from_str(&rename(CATALOGUE)).unwrap();
    let (snap, report) = decide(&s, &c);
    let names = BasisNames {
        evidence: "record".to_string(),
        method: "how".to_string(),
        collected_at: "seen".to_string(),
        measured: vec!["probed".to_string()],
        ..BasisNames::default()
    };
    let mfa = row(&basis(&snap, &report, &names).unwrap(), "mfa.servers");
    assert_eq!(mfa.verdict, Verdict::Pass);
    assert_eq!(mfa.class, Class::Measured);
    assert_eq!(ev_set(&mfa), set_of(&MFA_RECORDS));
    // The default names are not this schema's: refused, never "stated".
    assert!(basis(&snap, &report, &BasisNames::default()).is_err());
}

#[test]
fn a_no_path_rests_on_its_path_only() {
    let link = |s: &mut Json, id: &str, a: &str, b: &str| {
        push(s, json!({"id": id, "kind": "link", "from": a, "to": b}));
    };
    let mut s = base();
    s["schema"]["kinds"]["link"] = json!({"from": "asset", "to": "asset"});
    let t = instant(&s);
    s["closed"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "link", "basis": ["rec.inventory"], "as_of": t}));
    let f = "(no-path (s asset (= (attr s class) \"endpoint\")) \
                      (d asset (= (attr d class) \"server\")) (link) \
                      (unless (g asset (= (attr g class) \"firewall\"))))";

    let r = req(&s, "isolated", f);
    assert_eq!((r.verdict, r.class), (Verdict::Pass, Class::Stated));
    assert!(r.objects.is_empty());

    // Through a firewall: still a pass, and the firewall is not basis.
    let mut fw = s.clone();
    push(
        &mut fw,
        json!({"id": "fw-1", "kind": "asset", "attrs": {"class": "firewall"}}),
    );
    link(&mut fw, "l.1", "laptop-7", "fw-1");
    link(&mut fw, "l.2", "fw-1", "web-1");
    let r = req(&fw, "isolated", f);
    assert_eq!(r.verdict, Verdict::Pass);
    assert!(r.objects.is_empty(), "{:?}", r.objects);
    let c = with(json!([{"id": "isolated", "formula": f}]));
    assert!(cert_text(&fw, &c, "isolated").contains("\"blocked\":[{\"id\":\"fw-1\""));

    // A direct link: the fail rests on the path.
    let mut open = s.clone();
    link(&mut open, "l.3", "laptop-7", "db-1");
    let r = req(&open, "isolated", f);
    assert_eq!(r.verdict, Verdict::Fail);
    assert_eq!(r.objects, ["laptop-7", "l.3", "db-1"]);
}

#[test]
fn the_output_is_tagged_and_round_trips() {
    let (snap, report) = decide(&base(), &cat());
    let b = basis_report(&snap, &report, &BasisNames::default()).unwrap();
    assert_eq!(b.format, BASIS_FORMAT);
    assert_eq!(b.instant, instant(&base()));
    assert_eq!(b.rows.len(), report.results.len());
    let text = serde_json::to_string(&b).unwrap();
    let back: BasisReport = serde_json::from_str(&text).unwrap();
    assert_eq!(back, b);
    let j: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(j["rows"][0]["class"], "stated");
}

/// The snapshot assembler declares one evidence kind per asset kind
/// (`evidence-vm`): each is an evidence kind, and each must carry the
/// named attributes, or the basis would quietly weigh nothing.
#[test]
fn per_asset_evidence_kinds_are_evidence() {
    let attrs = json!({"claim": "sym", "holds": "bool", "method": "sym",
        "collected_at": "int", "verified": "bool"});
    let mut s = json!({
        "format": "maeverify/1", "instant": 1_000_000,
        "schema": {"kinds": {
            "vm": {"attrs": {}}, "host": {"attrs": {}}, "source": {"attrs": {}},
            "evidence-vm": {"from": "source", "to": "vm", "attrs": attrs},
            "evidence-host": {"from": "source", "to": "host", "attrs": attrs},
            "evidenced": {"attrs": {}}
        }},
        "closed": [],
        "objects": [
            {"id": "vm-1", "kind": "vm", "attrs": {}},
            {"id": "h-1", "kind": "host", "attrs": {}},
            {"id": "src", "kind": "source", "attrs": {}},
            {"id": "e1", "kind": "evidence-vm", "from": "src", "to": "vm-1", "attrs":
                {"claim": "up", "holds": true, "method": "declared", "collected_at": 999_000, "verified": true}},
            {"id": "e2", "kind": "evidence-host", "from": "src", "to": "h-1", "attrs":
                {"claim": "up", "holds": true, "method": "observed", "collected_at": 990_000, "verified": true}},
            {"id": "x", "kind": "evidenced", "attrs": {}}
        ]
    });
    let c = json!({"format": "maeverify-catalogue/1", "max_closure_age": 1000, "requirements": [
        {"id": "both", "formula": "(and (exists (e evidence-vm) (= (attr e claim) \"up\")) \
            (exists (e evidence-host) (= (attr e claim) \"up\")) (exists (x evidenced) #t))"}
    ]});
    let r = one(&s, &c, "both");
    assert_eq!(ev(&r), ["e1", "e2"], "`evidenced` is not `evidence-…`");
    assert_eq!(r.class, Class::Measured);
    assert_eq!((r.oldest_age, r.newest_age), (Some(10_000), Some(1_000)));
    // One of them without the method attribute: refused, not weighed as nothing.
    s["schema"]["kinds"]["evidence-host"]["attrs"]
        .as_object_mut()
        .unwrap()
        .remove("method");
    s["objects"][4]["attrs"]
        .as_object_mut()
        .unwrap()
        .remove("method");
    let (snap, report) = decide(&s, &c);
    let e = basis(&snap, &report, &BasisNames::default()).unwrap_err();
    assert!(e.contains("evidence-host") && e.contains("method"), "{e}");
}
