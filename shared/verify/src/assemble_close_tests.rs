//! Closing assembled evidence: a pair is closed only on a clean, complete,
//! latest, fresh reading; every other declared pair is left open with its
//! reason; and a closure turns "no record" from unknown into a fail, end
//! to end through the kernel.

use std::collections::BTreeMap;

use serde_json::{json, Value as Json};

use crate::assemble::{
    assemble, sha256_hex, Actual, Capture, Claims, FileState, Files, Listed, Log,
};
use crate::assemble_tests::{claims, map, rec, H, H2};
use crate::model::Snapshot;
use crate::report::{run, Catalogue, Requirement, Verdict};

/// 2026-12-07T10:31:00Z; the map's instant is 60,540 s later.
pub(crate) const T: i64 = 1_796_639_460;
pub(crate) const INSTANT: i64 = 1_796_700_000;

pub(crate) fn utc(t: i64) -> String {
    let (d, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // 2026-12-07 is day 20,794 since the epoch; these tests stay within it
    // and the next few days of December.
    let day = 7 + (d - 20_794);
    format!(
        "2026-12-{day:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// A capture's manifest.json at time `at`, declaring `complete`.
pub(crate) fn cap(at: i64, complete: Json, records: Json) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
        "collected_at": utc(at), "records": records, "complete_for": complete
    }))
    .unwrap()
}

fn version(asset: &str, value: &str) -> Json {
    rec("hw.txt", asset, "version", json!({"value": value}))
}

fn full(at: i64) -> Vec<u8> {
    cap(
        at,
        json!([{"claim": "version", "over": "vm"}]),
        json!([version("vm-1", "8.0"), version("vm-2", "7.0")]),
    )
}

/// Every file verifies; each capture's manifest.json is listed at the hash
/// of its bytes, unless named in `bad`; `unlisted` counts per capture.
pub(crate) struct Store<'a> {
    manifests: BTreeMap<&'a str, String>,
    bad: Vec<&'a str>,
    unlisted: BTreeMap<&'a str, usize>,
    changed: Vec<(&'a str, &'a str)>,
    unread: usize,
    unpublished: usize,
}

impl<'a> Store<'a> {
    pub(crate) fn of(caps: &[(&'a str, &[u8])]) -> Store<'a> {
        Store {
            manifests: caps.iter().map(|(l, b)| (*l, sha256_hex(b))).collect(),
            bad: Vec::new(),
            unlisted: BTreeMap::new(),
            changed: Vec::new(),
            unread: 0,
            unpublished: 0,
        }
    }
}

impl Files for Store<'_> {
    fn problems(&self, capture: &str) -> usize {
        self.unlisted.get(capture).copied().unwrap_or(0)
    }
    fn unread(&self) -> usize {
        self.unread
    }
    fn unpublished(&self) -> usize {
        self.unpublished
    }
    fn state(&self, capture: &str, file: &str) -> FileState {
        let listed = match file {
            "manifest.json" if self.bad.contains(&capture) => Listed::Once(H.into()),
            "manifest.json" => Listed::Once(self.manifests[capture].clone()),
            _ => Listed::Once(H.into()),
        };
        let changed = self.changed.contains(&(capture, file));
        FileState {
            listed,
            actual: Actual::Sha256(if changed { H2 } else { H }.into()),
        }
    }
}

/// Captures by label, with their manifest.json bytes.
type Caps<'a> = Vec<(&'a str, &'a [u8])>;

pub(crate) fn assemble_all(
    m: &Json,
    c: &Claims,
    caps: &[(&str, &[u8])],
    files: &dyn Files,
) -> (Json, Log) {
    let caps: Vec<Capture> = caps
        .iter()
        .map(|(label, manifest)| Capture { label, manifest })
        .collect();
    assemble(m, c, "source", &caps, files, "m").expect("assembles")
}

fn simple(caps: &[(&str, &[u8])]) -> (Json, Log) {
    assemble_all(&map(), &claims(), caps, &Store::of(caps))
}

fn closed_kinds(snap: &Json) -> Vec<&str> {
    snap["closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect()
}

fn decide(snap: &Json, formula: &str) -> Verdict {
    let mut s = snap.clone();
    // vm:c and vm:d share a vendor id in the fixture; drop one so each VM
    // is distinct and the formula's subjects are a, b, c.
    s["objects"]
        .as_array_mut()
        .unwrap()
        .retain(|o| o["id"] != "vm:d");
    let cat = Catalogue {
        format: crate::report::CATALOGUE_FORMAT.into(),
        max_closure_age: 7_948_800,
        levels: vec![],
        definitions: vec![],
        requirements: vec![Requirement {
            id: "r".into(),
            formula: Some(formula.into()),
            ..Requirement::default()
        }],
    };
    let snap = Snapshot::from_value(&s).expect("the assembled snapshot loads");
    run(&snap, &cat, None).unwrap().results[0].verdict
}

const EVERY_VM_HAS_A_VERSION: &str = "(forall (x vm) (exists (e evidence-vm/version) \
    (and (same (to e) x) (= (attr e verified) #t))))";

#[test]
fn a_clean_complete_reading_closes_its_pair_and_no_other() {
    let full = full(T);
    // An older spot reading of vm:c whose file changed: evidence, but not
    // verified, so it counts for nothing in `with_record`.
    let old = cap(
        T - 60,
        json!([]),
        json!([{"file": "c.txt", "asset": "vm:c", "claim": "version", "value": "1.0", "holds": true}]),
    );
    let caps: [(&str, &[u8]); 2] = [("s/full", &full), ("s/old", &old)];
    let mut store = Store::of(&caps);
    store.changed.push(("s/old", "c.txt"));
    let (snap, log) = assemble_all(&map(), &claims(), &caps, &store);
    assert_eq!((log.evidence, log.verified), (3, 2));
    assert_eq!(closed_kinds(&snap), ["evidence-vm/version"]);
    assert!(log.not_closed.is_empty(), "{log:?}");
    let c = &log.closed[0];
    assert_eq!((c.as_of, c.in_scope, c.with_record), (T, 4, 2));
    assert_eq!(c.captures, ["s/full"]);
    let check = snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "assembly-check")
        .unwrap();
    assert_eq!(check["id"], "assembly-check:vm/version");
    assert_eq!(
        snap["closed"][0]["basis"],
        json!(["assembly-check:vm/version"])
    );
    assert_eq!(check["attrs"]["map_sha256"], "m");
    assert_eq!(
        check["attrs"]["captures"],
        format!("s/full@{}", sha256_hex(&full))
    );
    // vm:c has no version record. Closed, that is a fail; the same records
    // from a capture that did not enumerate leave it unknown.
    assert_eq!(decide(&snap, EVERY_VM_HAS_A_VERSION), Verdict::Fail);
    let spot = cap(
        T,
        json!([]),
        json!([version("vm-1", "8.0"), version("vm-2", "7.0")]),
    );
    let (open, log) = simple(&[("s/spot", &spot)]);
    assert!(log.closed.is_empty() && log.not_closed.is_empty());
    assert_eq!(decide(&open, EVERY_VM_HAS_A_VERSION), Verdict::Unknown);
}

#[test]
fn a_declared_pair_with_no_record_is_an_empty_closed_kind() {
    let bytes = cap(
        T,
        json!([{"claim": "powered_on", "over": "vm"}]),
        json!([version("vm-1", "8.0")]),
    );
    let (snap, log) = simple(&[("s/c", &bytes)]);
    assert_eq!(closed_kinds(&snap), ["evidence-vm/powered_on"]);
    assert_eq!(log.closed[0].with_record, 0);
    assert!(snap["schema"]["kinds"]["evidence-vm/powered_on"].is_object());
    assert_eq!(
        decide(&snap, "(exists (e evidence-vm/powered_on) #t)"),
        Verdict::Fail
    );
}

/// Each way a reading cannot close, and the reason the log gives for it.
#[test]
fn each_reason_leaves_the_pair_open_and_says_why() {
    let full_t = full(T);
    let refused = cap(
        T,
        json!([{"claim": "version", "over": "vm"}]),
        json!([
            version("vm-1", "8.0"),
            rec("n.txt", "vm-2", "vlan", json!({"value": "030"}))
        ]),
    );
    let unresolved = cap(
        T,
        json!([{"claim": "version", "over": "vm"}]),
        json!([version("vm-1", "8.0"), version("vm-404", "1.0")]),
    );
    let unparsed = serde_json::to_vec(&json!({
        "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
        "collected_at": utc(T), "records": [version("vm-1", "8.0")],
        "complete_for": [{"claim": "version", "over": "vm"}], "unresolved": ["network-2002"]
    }))
    .unwrap();
    let spot = cap(T + 60, json!([]), json!([version("vm-1", "8.1")]));
    let late = full(INSTANT + 1);
    type Setup<'a> = Box<dyn Fn(&mut Store<'a>)>;
    let none: Setup = Box::new(|_| {});
    let cases: Vec<(&str, Caps, Setup, &str)> = vec![
        (
            "manifest",
            vec![("s/full", &full_t)],
            Box::new(|s| s.bad.push("s/full")),
            "manifest.json",
        ),
        (
            "unlisted",
            vec![("s/full", &full_t)],
            Box::new(|s| {
                s.unlisted.insert("s/full", 1);
            }),
            "do not match its manifests",
        ),
        (
            "unverified",
            vec![("s/full", &full_t)],
            Box::new(|s| s.changed.push(("s/full", "hw.txt"))),
            "is not verified",
        ),
        ("refused", vec![("s/full", &refused)], none, "was refused"),
        (
            "unresolved",
            vec![("s/full", &unresolved)],
            Box::new(|_| {}),
            "is unresolved",
        ),
        (
            "unparsed",
            vec![("s/full", &unparsed)],
            Box::new(|_| {}),
            "could not parse",
        ),
        (
            "voided",
            vec![("s/full", &full_t), ("s/spot", &spot)],
            Box::new(|_| {}),
            "voided by a newer record in capture s/spot",
        ),
        (
            "future",
            vec![("s/full", &late)],
            Box::new(|_| {}),
            "after the snapshot's instant",
        ),
        (
            "unread",
            vec![("s/full", &full_t)],
            Box::new(|s| s.unread = 1),
            "may be a capture but could not be read",
        ),
        (
            "withheld",
            vec![
                ("s/full", &full_t),
                ("s/Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts", &spot),
            ],
            Box::new(|_| {}),
            "voided by capture (withheld: it looks like a credential)",
        ),
        (
            "unpublished",
            vec![("s/full", &full_t)],
            Box::new(|s| s.unpublished = 1),
            "hold a capture not yet published",
        ),
    ];
    for (name, caps, setup, why) in cases {
        let mut store = Store::of(&caps);
        setup(&mut store);
        let (snap, log) = assemble_all(&map(), &claims(), &caps, &store);
        assert!(log.closed.is_empty(), "{name}: {log:?}");
        assert_eq!(log.not_closed.len(), 1, "{name}");
        assert_eq!(log.not_closed[0].kind, "evidence-vm/version", "{name}");
        assert!(
            log.not_closed[0].reason.contains(why),
            "{name}: {}",
            log.not_closed[0].reason
        );
        assert!(closed_kinds(&snap).is_empty(), "{name}");
        assert!(
            snap["schema"]["kinds"]["evidence-vm/version"].is_object(),
            "{name}"
        );
    }
}

/// The near misses: none of these may stop a closure.
#[test]
fn what_does_not_void_a_closure() {
    let full_t = full(T);
    let other_claim = cap(
        T + 60,
        json!([]),
        json!([rec("n.txt", "vm-1", "vlan", json!({"value": "30"}))]),
    );
    let older = cap(T - 60, json!([]), json!([version("vm-1", "8.0")]));
    let own_later = cap(
        T,
        json!([{"claim": "version", "over": "vm"}]),
        json!([
            version("vm-1", "8.0"),
            rec(
                "hw.txt",
                "vm-2",
                "version",
                json!({"value": "7.0", "collected_at": utc(T + 30)})
            )
        ]),
    );
    let older_unclean = cap(
        T - 60,
        json!([{"claim": "version", "over": "vm"}]),
        json!([version("vm-404", "1.0")]),
    );
    let cases: Vec<(&str, Caps, i64)> = vec![
        (
            "another claim, later",
            vec![("s/full", &full_t), ("s/x", &other_claim)],
            T,
        ),
        (
            "the same claim, earlier",
            vec![("s/full", &full_t), ("s/x", &older)],
            T,
        ),
        ("its own later record", vec![("s/full", &own_later)], T + 30),
        (
            "an older unclean complete reading",
            vec![("s/full", &full_t), ("s/old", &older_unclean)],
            T,
        ),
    ];
    for (name, caps, as_of) in cases {
        let (snap, log) = simple(&caps);
        assert!(log.not_closed.is_empty(), "{name}: {log:?}");
        assert_eq!(closed_kinds(&snap), ["evidence-vm/version"], "{name}");
        assert_eq!(log.closed[0].as_of, as_of, "{name}");
    }
    // And the reverse: the newest complete reading unclean, an older one clean.
    let (_, log) = simple(&[("s/old", &full(T - 60)), ("s/new", &older_unclean_at(T))]);
    assert!(log.closed.is_empty(), "{log:?}");
    assert!(log.not_closed[0].reason.contains("s/new"), "{log:?}");
}

/// A capture beside the complete reading, at `at`, with `records` and
/// extra top-level fields.
fn beside(at: i64, records: Json, extra: Json) -> Vec<u8> {
    let mut m = json!({
        "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
        "collected_at": utc(at), "records": records
    });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    serde_json::to_vec(&m).unwrap()
}

/// Captures beside a complete reading at `T`, and whether each voids it.
fn trouble_cases() -> Vec<(&'static str, Vec<u8>, bool)> {
    let unregistered = |at: Json| rec("n.txt", "vm-1", "nope", json!({"collected_at": at}));
    let none = json!({});
    let cases: Vec<(&str, Vec<u8>, bool)> = vec![
        ("refused whole", b"not json".to_vec(), true),
        (
            "refused whole, wrong format",
            serde_json::to_vec(&json!({"format": "other/1"})).unwrap(),
            true,
        ),
        (
            "an unresolved record, later",
            beside(T + 60, json!([version("vm-404", "1")]), none.clone()),
            true,
        ),
        (
            "a refused record, later",
            beside(T + 60, json!([unregistered(Json::Null)]), none.clone()),
            true,
        ),
        (
            "a refused record dated after its capture",
            beside(
                T - 60,
                json!([unregistered(json!(utc(T + 60)))]),
                none.clone(),
            ),
            true,
        ),
        (
            "a refused record with an unreadable date",
            beside(
                T - 60,
                json!([unregistered(json!("yesterday"))]),
                none.clone(),
            ),
            true,
        ),
        (
            "a refused record with no date at all",
            serde_json::to_vec(&json!({
                "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
                "records": [unregistered(Json::Null)]
            }))
            .unwrap(),
            true,
        ),
        (
            "unparsed ids, later",
            beside(T + 60, json!([]), json!({"unresolved": ["x"]})),
            true,
        ),
        (
            "a refused declaration, later",
            beside(
                T + 60,
                json!([]),
                json!({"complete_for": [{"claim": "nope", "over": "vm"}]}),
            ),
            true,
        ),
        (
            "an unresolved record, earlier",
            beside(T - 60, json!([version("vm-404", "1")]), none.clone()),
            false,
        ),
        (
            "a refused record, at the same time",
            beside(T, json!([unregistered(Json::Null)]), none.clone()),
            false,
        ),
        (
            "unparsed ids, earlier",
            beside(T - 60, json!([]), json!({"unresolved": ["x"]})),
            false,
        ),
        (
            "a refused declaration, earlier",
            beside(
                T - 60,
                json!([]),
                json!({"complete_for": [{"claim": "nope", "over": "vm"}]}),
            ),
            false,
        ),
    ];
    cases
}

/// What could not be read may be a later record of the pair: it voids the
/// closure unless it is dated no later than the complete reading.
#[test]
fn a_part_that_could_not_be_read_voids_what_it_may_postdate() {
    let full_t = full(T);
    // An unverified record was read: it is a reading, not a hidden part.
    // Later and of another claim, it voids nothing.
    let other_claim = beside(
        T + 60,
        json!([rec("n.txt", "vm-1", "vlan", json!({"value": "30"}))]),
        json!({}),
    );
    let caps: Caps = vec![("s/full", &full_t), ("s/other", &other_claim)];
    let mut store = Store::of(&caps);
    store.changed.push(("s/other", "n.txt"));
    let (snap, log) = assemble_all(&map(), &claims(), &caps, &store);
    assert_eq!(log.unverified.len(), 1, "{log:?}");
    assert_eq!(closed_kinds(&snap), ["evidence-vm/version"], "{log:?}");
    for (name, other, voids) in &trouble_cases() {
        let caps: Caps = vec![("s/full", &full_t), ("s/other", other)];
        let (snap, log) = simple(&caps);
        if *voids {
            assert!(closed_kinds(&snap).is_empty(), "{name}: {log:?}");
            assert_eq!(log.not_closed.len(), 1, "{name}: {log:?}");
            assert!(
                log.not_closed[0]
                    .reason
                    .contains("voided by capture s/other"),
                "{name}: {}",
                log.not_closed[0].reason
            );
        } else {
            assert_eq!(
                closed_kinds(&snap),
                ["evidence-vm/version"],
                "{name}: {log:?}"
            );
        }
    }
}

fn older_unclean_at(at: i64) -> Vec<u8> {
    cap(
        at,
        json!([{"claim": "version", "over": "vm"}]),
        json!([version("vm-404", "1.0")]),
    )
}

/// An absence ages like a reading: a closure older than its claim's
/// `max_age` is not made, and one exactly that old is.
#[test]
fn a_closure_is_as_fresh_as_its_claim_requires() {
    let full_t = full(T);
    let age = INSTANT - T;
    for (max, closes) in [(age, true), (age - 1, false), (age + 1, true)] {
        let mut c = claims();
        c.claims.get_mut("version").unwrap().max_age = Some(max);
        let caps = [("s/full", full_t.as_slice())];
        let (_, log) = assemble_all(&map(), &c, &caps, &Store::of(&caps));
        assert_eq!(log.closed.len() == 1, closes, "max_age {max}: {log:?}");
        if !closes {
            assert!(log.not_closed[0].reason.contains("max_age"), "{log:?}");
        }
    }
}

/// A declaration that names something unusable, or that has no time of its
/// own, is refused whole: nothing is declared, nothing closed, and the
/// capture's records are still evidence.
#[test]
fn a_declaration_that_cannot_hold_is_refused_whole() {
    let mk = |complete: Json, at: Option<i64>| {
        let mut m = json!({
            "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
            "records": [rec("hw.txt", "vm-1", "version", json!({"value": "8.0", "collected_at": utc(T)}))],
            "complete_for": complete
        });
        if let Some(at) = at {
            m["collected_at"] = json!(utc(at));
        }
        serde_json::to_vec(&m).unwrap()
    };
    let ok = json!({"claim": "version", "over": "vm"});
    for (name, bytes) in [
        (
            "unregistered claim",
            mk(json!([ok, {"claim": "colour", "over": "vm"}]), Some(T)),
        ),
        (
            "a relation",
            mk(json!([{"claim": "version", "over": "hosted-on"}]), Some(T)),
        ),
        (
            "no such kind",
            mk(json!([{"claim": "version", "over": "vms"}]), Some(T)),
        ),
        ("no time of its own", mk(json!([ok]), None)),
        (
            "unknown field",
            mk(
                json!([{"claim": "version", "over": "vm", "all": true}]),
                Some(T),
            ),
        ),
    ] {
        let (snap, log) = simple(&[("s/c", &bytes)]);
        assert!(
            log.closed.is_empty() && log.not_closed.is_empty(),
            "{name}: {log:?}"
        );
        assert!(closed_kinds(&snap).is_empty(), "{name}");
        if name != "unknown field" {
            assert_eq!(log.evidence, 1, "{name}");
            assert_eq!(log.refused.len(), 1, "{name}: {log:?}");
            assert_eq!(log.refused[0].record, None, "{name}");
        }
    }
}

#[test]
fn a_registry_that_cannot_name_kinds_is_refused() {
    let bytes = full(T);
    let caps = [Capture {
        label: "s/c",
        manifest: &bytes,
    }];
    for (name, decl) in [
        ("Version", json!({"value": "text"})),
        ("a/b", json!({"value": "text"})),
        ("a-b", json!({"value": "text"})),
        ("", json!({"value": "text"})),
        ("_x", json!({"value": "text"})),
        ("x", json!({"value": "text", "max_age": 0})),
        ("x", json!({"value": "text", "max_age": -1})),
    ] {
        let c: Claims = serde_json::from_value(json!({
            "format": "maeverify-claims/1", "claims": {name: decl}
        }))
        .unwrap();
        assert!(
            assemble(&map(), &c, "source", &caps, &Store::of(&[]), "m").is_err(),
            "{name} {decl}"
        );
    }
    let mut m = map();
    m["schema"]["kinds"]["assembly-check"] = json!({"attrs": {}});
    let caps = [("s/c", bytes.as_slice())];
    let store = Store::of(&caps);
    let caps = [Capture {
        label: "s/c",
        manifest: &bytes,
    }];
    assert!(
        assemble(&m, &claims(), "source", &caps, &store, "m").is_err(),
        "a kind clash"
    );
}

/// The order captures arrive in changes nothing.
#[test]
fn closing_does_not_depend_on_capture_order() {
    let a = full(T);
    let b = cap(
        T - 60,
        json!([{"claim": "vlan", "over": "vm"}]),
        json!([rec("n.txt", "vm-1", "vlan", json!({"value": "30"}))]),
    );
    let c = cap(
        T + 60,
        json!([]),
        json!([rec("n.txt", "vm-2", "vlan", json!({"value": "31"}))]),
    );
    let d = older_unclean_at(T - 120);
    let caps: Vec<(&str, &[u8])> = vec![("s/a", &a), ("s/b", &b), ("s/c", &c), ("s/d", &d)];
    let (want_snap, want) = simple(&caps);
    assert_eq!(closed_kinds(&want_snap), ["evidence-vm/version"]);
    assert_eq!(want.not_closed.len(), 1, "vlan is voided by s/c: {want:?}");
    let mut rng = crate::oracle::Rng::new(7);
    for _ in 0..20 {
        let mut shuffled = caps.clone();
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, rng.below(i + 1));
        }
        let (snap, log) = simple(&shuffled);
        assert_eq!(log.closed, want.closed);
        assert_eq!(log.not_closed, want.not_closed);
        assert_eq!(snap["closed"], want_snap["closed"]);
    }
}
