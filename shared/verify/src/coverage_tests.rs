//! Coverage: each requirement checked, evidence only or uncovered; each
//! evidence entry present, stale, unusable, missing, undated, of an unknown
//! kind or naming no kind; and nothing it reports changes a verdict.

use serde_json::{json, Value as Json};

use crate::coverage::{coverage, Coverage, NeedRow, Standing, Status};
use crate::model::Snapshot;
use crate::report::{run, Catalogue};

const T: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn snapshot() -> Snapshot {
    let ev = json!({"claim": "sym", "method": "sym", "collected_at": "int", "verified": "bool"});
    let rec = |id: &str, kind: &str, to: &str, method: &str, age: i64, verified: bool| {
        json!({"id": id, "kind": kind, "from": "src", "to": to, "attrs":
            {"claim": "restored", "method": method, "collected_at": T - age, "verified": verified}})
    };
    Snapshot::from_value(&json!({
        "format": "maeverify/1", "instant": T,
        "schema": {"kinds": {
            "vm": {"attrs": {}}, "source": {"attrs": {}},
            "procedure": {"attrs": {"period": "int"}},
            "execution": {"attrs": {"at": "int"}},
            "evidence-vm/restored": {"from": "source", "to": "vm", "attrs": ev},
            "evidence-vm@a/restored": {"from": "source", "to": "vm", "attrs": ev},
            "evidence-vm@b/restored": {"from": "source", "to": "vm", "attrs": ev},
            "register": {"attrs": {"entry": "sym"}},
            "log": {"attrs": {"kind": "sym"}}
        }},
        "closed": [],
        "objects": [
            {"id": "vm-1", "kind": "vm", "attrs": {}},
            {"id": "src", "kind": "source", "attrs": {}},
            {"id": "proc.restore", "kind": "procedure", "attrs": {"period": 180 * DAY}},
            {"id": "run.1", "kind": "execution", "attrs": {"at": T - 3 * DAY}},
            // The older first: the newest is found, not the first.
            rec("r.old", "evidence-vm/restored", "vm-1", "observed", 40 * DAY, true),
            rec("r.fresh", "evidence-vm/restored", "vm-1", "observed", 2 * DAY, true),
            {"id": "r.undated", "kind": "evidence-vm/restored", "from": "src", "to": "vm-1",
                "attrs": {"claim": "restored", "method": "manual", "verified": true}},
            rec("r.unverified", "evidence-vm/restored", "vm-1", "declared", DAY, false),
            rec("r.future", "evidence-vm/restored", "vm-1", "attested", -DAY, true),
            rec("a.1", "evidence-vm@a/restored", "vm-1", "observed", 10 * DAY, true),
            rec("b.1", "evidence-vm@b/restored", "vm-1", "observed", 5 * DAY, true),
            {"id": "reg.1", "kind": "register", "attrs": {"entry": "access-review"}}
        ]
    }))
    .unwrap()
}

fn catalogue(requirements: Json) -> Catalogue {
    serde_json::from_value(json!({
        "format": "maeverify-catalogue/1", "max_closure_age": 92 * DAY,
        "levels": ["basic", "medium", "high"],
        "requirements": requirements
    }))
    .unwrap()
}

/// The rows of a one-requirement, evidence-only catalogue over the
/// snapshot.
fn rows(entries: Json) -> Vec<NeedRow> {
    let cat = catalogue(json!([{"id": "r", "evidence": entries}]));
    let c = coverage(&cat, None, Some(&snapshot())).unwrap();
    c.requirements[0].evidence.clone()
}

fn one(entry: Json) -> NeedRow {
    rows(json!([entry])).remove(0)
}

#[test]
fn each_requirement_is_checked_evidence_only_or_uncovered() {
    let cat = catalogue(json!([
        {"id": "a", "formula": "#t"},
        {"id": "b", "formula": "#t"},
        {"id": "a-or-b", "any_of": ["a", "b"]},
        {"id": "e", "evidence": [{"procedure": "proc.restore", "kind": "execution", "dated_by": "at"}]},
        {"id": "u"},
        {"id": "high-only", "level": "high"}
    ]));
    let c = coverage(&cat, None, None).unwrap();
    let standing: Vec<(&str, Standing)> = c
        .requirements
        .iter()
        .map(|r| (r.id.as_str(), r.standing))
        .collect();
    use Standing::*;
    assert_eq!(
        standing,
        [
            ("a", Checked),
            ("b", Checked),
            ("a-or-b", Checked),
            ("e", EvidenceOnly),
            ("u", Uncovered),
            ("high-only", Uncovered)
        ]
    );
    let s = &c.summary;
    assert_eq!(
        (s.requirements, s.checked, s.evidence_only, s.uncovered),
        (6, 3, 1, 2)
    );
    assert_eq!(
        c.headline(),
        "3 of 6 applicable requirements machine-checked; 1 more have evidence listed; 2 have neither"
    );
    assert!(c.has_gaps());
    assert!(!c.headline().contains("compliant"));

    // At a lower level the high-only requirement does not apply.
    let c = coverage(&cat, Some("medium"), None).unwrap();
    assert_eq!((c.summary.requirements, c.summary.uncovered), (5, 1));
    assert_eq!(c.level.as_deref(), Some("medium"));
    // At its own level it does.
    let c = coverage(&cat, Some("high"), None).unwrap();
    assert_eq!(c.summary.requirements, 6);
}

#[test]
fn without_a_snapshot_only_a_step_naming_no_record_is_a_gap() {
    let cat = catalogue(json!([
        {"id": "e", "evidence": [
            {"procedure": "proc.restore", "step": "restore test", "kind": "evidence-vm/restored"},
            {"procedure": "proc.restore", "step": "sign-off"}
        ]}
    ]));
    let c = coverage(&cat, None, None).unwrap();
    let st: Vec<Option<Status>> = c.requirements[0]
        .evidence
        .iter()
        .map(|n| n.status)
        .collect();
    assert_eq!(st, [None, Some(Status::NoKind)]);
    assert!(c.has_gaps());
    assert_eq!(c.summary.entries["no-kind"], 1);
    assert_eq!(c.instant, None);

    let ok = catalogue(json!([{"id": "e", "evidence": [{"kind": "evidence-vm/restored"}]}]));
    assert!(!coverage(&ok, None, None).unwrap().has_gaps());
}

#[test]
fn a_fresh_verified_record_is_present_and_its_age_is_the_newest() {
    let n = one(json!({"kind": "evidence-vm/restored", "max_age": 30 * DAY}));
    assert_eq!(n.status, Some(Status::Present));
    // Five records; the unverified, the future and the undated one do not
    // count where an age is asked for.
    assert_eq!((n.records, n.counting, n.future), (5, 2, 1));
    assert_eq!(n.newest_age, Some(2 * DAY));
    assert_eq!(n.kinds, ["evidence-vm/restored"]);
}

#[test]
fn an_undated_record_counts_only_where_no_age_is_asked() {
    let k = "evidence-vm/restored";
    let n = one(json!({"kind": k, "where": {"method": "manual"}, "max_age": 30 * DAY}));
    assert_eq!((n.status, n.counting), (Some(Status::Unusable), 0));
    let n = one(json!({"kind": k, "where": {"method": "manual"}}));
    assert_eq!(
        (n.status, n.counting, n.newest_age),
        (Some(Status::Present), 1, None)
    );
}

#[test]
fn any_entry_short_of_present_is_a_gap() {
    let snap = snapshot();
    let with = |entry: Json| {
        let cat = catalogue(json!([{"id": "r", "evidence": [entry]}]));
        coverage(&cat, None, Some(&snap)).unwrap().has_gaps()
    };
    let k = "evidence-vm/restored";
    assert!(!with(json!({"kind": k, "max_age": 30 * DAY})));
    assert!(with(json!({"kind": k, "max_age": DAY})), "stale");
    assert!(
        with(json!({"kind": k, "where": {"method": "declared"}})),
        "unusable"
    );
    assert!(
        with(json!({"kind": k, "where": {"method": "inferred"}})),
        "missing"
    );
    assert!(with(json!({"kind": "register", "max_age": DAY})), "undated");
    assert!(
        with(json!({"kind": "evidence-vm/backed_up"})),
        "unknown kind"
    );
}

#[test]
fn each_shortfall_has_its_status() {
    let k = "evidence-vm/restored";
    let r = rows(json!([
        {"kind": k, "max_age": DAY},
        {"kind": k, "where": {"method": "declared"}},
        {"kind": k, "where": {"method": "attested"}},
        {"kind": k, "where": {"method": "inferred"}},
        {"kind": "evidence-vm/backed_up"},
        {"kind": "register", "max_age": DAY},
        {"step": "sign-off"}
    ]));
    let st: Vec<Status> = r.iter().map(|n| n.status.unwrap()).collect();
    use Status::*;
    assert_eq!(
        st,
        [
            Stale,
            Unusable,
            Unusable,
            Missing,
            UnknownKind,
            Undated,
            NoKind
        ]
    );
    assert_eq!(r[0].newest_age, Some(2 * DAY), "stale by its newest record");
    assert_eq!(
        (r[2].records, r[2].future),
        (1, 1),
        "only dated after the instant"
    );
}

#[test]
fn a_family_reads_every_part_and_takes_the_newest() {
    let n = one(json!({"kind": "evidence-vm@*/restored", "max_age": 7 * DAY}));
    assert_eq!(
        n.kinds,
        [
            "evidence-vm/restored",
            "evidence-vm@a/restored",
            "evidence-vm@b/restored"
        ]
    );
    assert_eq!((n.records, n.counting), (7, 4));
    assert_eq!(n.newest_age, Some(2 * DAY));
    assert_eq!(n.status, Some(Status::Present));
    // One part alone: b's newest record is five days old.
    let n = one(json!({"kind": "evidence-vm@b/restored", "max_age": 4 * DAY}));
    assert_eq!(
        (n.status, n.newest_age),
        (Some(Status::Stale), Some(5 * DAY))
    );
    let none = one(json!({"kind": "evidence-host@*/restored"}));
    assert_eq!(none.status, Some(Status::UnknownKind));
}

#[test]
fn an_unverifiable_kind_counts_every_record_and_dated_by_names_the_date() {
    let n = one(json!({"kind": "register", "where": {"entry": "access-review"}}));
    assert_eq!((n.status, n.counting), (Some(Status::Present), 1));
    let n = one(
        json!({"procedure": "proc.restore", "kind": "execution", "dated_by": "at", "max_age": 7 * DAY}),
    );
    assert_eq!(n.status, Some(Status::Present));
    assert_eq!(n.newest_age, Some(3 * DAY));
    assert_eq!(n.procedure_in_map, Some(true));
    let n = one(
        json!({"procedure": "proc.nowhere", "kind": "execution", "dated_by": "at", "max_age": DAY}),
    );
    assert_eq!(n.status, Some(Status::Stale));
    assert_eq!(n.procedure_in_map, Some(false));
}

#[test]
fn a_bad_entry_or_catalogue_is_refused() {
    let snap = snapshot();
    for bad in [
        json!([{"id": "r", "evidence": [{"kind": "x", "max_age": 0}]}]),
        json!([{"id": "r", "evidence": [{"kind": ""}]}]),
        json!([{"id": "r"}, {"id": "r"}]),
        json!([{"id": "r", "level": "top"}]),
    ] {
        let cat = catalogue(bad.clone());
        assert!(coverage(&cat, None, Some(&snap)).is_err(), "{bad}");
    }
    assert!(coverage(&catalogue(json!([])), Some("top"), None).is_err());
    let typo = json!({"format": "maeverify-catalogue/1", "max_closure_age": 1,
        "requirements": [{"id": "r", "evidence": [{"kinds": "x"}]}]});
    assert!(serde_json::from_value::<Catalogue>(typo).is_err());
}

/// Listing evidence decides nothing: the same verdicts with or without it.
#[test]
fn evidence_entries_change_no_verdict() {
    let snap = snapshot();
    let f = "(exists (e evidence-vm/restored) (= (attr e verified) #t))";
    let bare = catalogue(json!([{"id": "r", "formula": f}, {"id": "s"}]));
    let listed = catalogue(json!([
        {"id": "r", "formula": f, "evidence": [{"kind": "evidence-vm/restored"}]},
        {"id": "s", "evidence": [{"kind": "evidence-vm/backed_up"}]}
    ]));
    let a = run(&snap, &bare, None).unwrap();
    let b = run(&snap, &listed, None).unwrap();
    assert_eq!(a.results, b.results);
    assert_eq!(a.counts, b.counts);
    let c: Coverage = coverage(&listed, None, Some(&snap)).unwrap();
    assert_eq!(c.summary.entries["unknown-kind"], 1);
    let text = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<Coverage>(&text).unwrap(), c);
}
