//! The assembler: every record becomes verified evidence, unverified
//! evidence with its reason, a refusal or an unresolved asset, never
//! nothing; a value is compared only in its claim's form; a credential never
//! reaches the output; and the evidence it adds decides requirements.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

use crate::assemble::{
    assemble, looks_secret, parse_utc, sha256_hex, Actual, Capture, Claims, FileState, Files,
    Listed, Log, WITHHELD,
};
use crate::assemble_fs::Store;
use crate::model::Snapshot;
use crate::oracle::Rng;
use crate::report::{run, Catalogue, Requirement, Verdict};

pub(crate) const H: &str = "1111111111111111111111111111111111111111111111111111111111111111";
pub(crate) const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

pub(crate) fn map() -> Json {
    json!({
        "format": "maeverify/1", "instant": 1_796_700_000,
        "schema": {"kinds": {
            "vm": {"attrs": {"vcenter_moref": "sym", "version": "sym", "vlan": "sym"}},
            "hypervisor": {"attrs": {"vcenter_moref": "sym"}},
            "source": {"attrs": {"name": "sym"}},
            "hosted-on": {"from": "vm", "to": "hypervisor", "attrs": {"vcenter_moref": "sym"}}
        }},
        "closed": [],
        "objects": [
            {"id": "vm:a", "kind": "vm", "attrs": {"vcenter_moref": "vm-1", "version": "8.0", "vlan": "30"}},
            {"id": "vm:b", "kind": "vm", "attrs": {"vcenter_moref": "vm-2", "version": "7.0", "vlan": "30"}},
            {"id": "vm:c", "kind": "vm", "attrs": {"vcenter_moref": "vm-dup"}},
            {"id": "vm:d", "kind": "vm", "attrs": {"vcenter_moref": "vm-dup"}},
            {"id": "host:h1", "kind": "hypervisor", "attrs": {"vcenter_moref": "host-1"}},
            {"id": "e:a-h1", "kind": "hosted-on", "from": "vm:a", "to": "host:h1", "attrs": {"vcenter_moref": "edge-1"}},
            {"id": "src:vcenter", "kind": "source", "attrs": {"name": "vcenter"}},
            {"id": "src:switch", "kind": "source", "attrs": {"name": "switch"}}
        ]
    })
}

pub(crate) fn claims() -> Claims {
    serde_json::from_value(json!({
        "format": "maeverify-claims/1",
        "claims": {
            "hosted_on": {"value": "node"},
            "version": {"value": "text"},
            "vlan": {"value": "decimal"},
            "powered_on": {"value": "none"},
            "name": {"value": "token"}
        }
    }))
    .unwrap()
}

/// Every file listed once, at the hash it has.
pub(crate) struct Good;
impl Files for Good {
    fn problems(&self, _: &str) -> usize {
        0
    }
    fn unread(&self) -> usize {
        0
    }
    fn state(&self, _: &str, _: &str) -> FileState {
        FileState {
            listed: Listed::Once(H.into()),
            actual: Actual::Sha256(H.into()),
        }
    }
}

/// Per-file states; anything not named is good.
pub(crate) struct Table(pub(crate) BTreeMap<String, FileState>);
impl Files for Table {
    fn problems(&self, _: &str) -> usize {
        0
    }
    fn unread(&self) -> usize {
        0
    }
    fn state(&self, _: &str, file: &str) -> FileState {
        self.0
            .get(file)
            .cloned()
            .unwrap_or_else(|| Good.state("", ""))
    }
}

/// `files`, with the capture's `manifest.json` listed at the hash of the
/// bytes given: the assembler hashes the bytes it parses.
pub(crate) struct Listing<'a> {
    pub(crate) files: &'a dyn Files,
    pub(crate) manifest: Listed,
}
impl Files for Listing<'_> {
    fn problems(&self, capture: &str) -> usize {
        self.files.problems(capture)
    }
    fn unread(&self) -> usize {
        self.files.unread()
    }
    fn state(&self, capture: &str, file: &str) -> FileState {
        let mut st = self.files.state(capture, file);
        if file == "manifest.json" {
            st.listed = self.manifest.clone();
        }
        st
    }
}

pub(crate) fn listed(bytes: &[u8]) -> Listed {
    Listed::Once(sha256_hex(bytes))
}

pub(crate) fn capture(records: Json) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "maeverify-capture/1",
        "source": "src:vcenter", "method": "observed",
        "collected_at": "2026-12-07T10:31:00Z", "collector": "operator-1",
        "records": records
    }))
    .unwrap()
}

pub(crate) fn rec(file: &str, asset: &str, claim: &str, extra: Json) -> Json {
    let mut r =
        json!({"file": file, "asset_ref": {"vcenter_moref": asset}, "claim": claim, "holds": true});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

pub(crate) fn go(records: Json, files: &dyn Files) -> (Json, Log) {
    let bytes = capture(records);
    let caps = [Capture {
        label: "store/2026-12-07-read",
        manifest: &bytes,
    }];
    let files = Listing {
        files,
        manifest: listed(&bytes),
    };
    assemble(&map(), &claims(), "source", &caps, &files, "m").expect("assembles")
}

pub(crate) fn evidence(snap: &Json) -> Vec<&Json> {
    snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"].as_str().unwrap().starts_with("evidence-"))
        .collect()
}

// --- Records that become evidence ------------------------------------------

#[test]
fn a_good_record_becomes_verified_evidence_on_its_assets_kind() {
    let (snap, log) = go(
        json!([
            rec(
                "81-hw.txt",
                "vm-1",
                "hosted_on",
                json!({"value_ref": {"vcenter_moref": "host-1"}})
            ),
            rec(
                "81-hw.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "step": "proc/read/2"})
            ),
            rec(
                "83-net.txt",
                "vm-2",
                "vlan",
                json!({"value": "30", "holds": false})
            ),
            rec(
                "81-hw.txt",
                "host-1",
                "powered_on",
                json!({"method": "declared", "collected_at": "2026-12-07T10:33:00.250Z"})
            )
        ]),
        &Good,
    );
    assert_eq!(
        (log.records, log.evidence, log.verified),
        (4, 4, 4),
        "{log:?}"
    );
    Snapshot::from_value(&snap).expect("the assembled snapshot loads");
    let ev = evidence(&snap);
    assert_eq!(ev[0]["kind"], "evidence-vm/hosted_on");
    assert_eq!(ev[1]["kind"], "evidence-vm/version");
    assert_eq!(ev[0]["from"], "src:vcenter");
    assert_eq!(ev[0]["to"], "vm:a");
    assert_eq!(
        ev[0]["attrs"]["value"], "host:h1",
        "a node value resolves to the map id"
    );
    assert_eq!(ev[0]["attrs"]["integrity"], "manifest-sha256");
    assert_eq!(ev[0]["attrs"]["raw_sha256"], H);
    assert_eq!(ev[0]["attrs"]["collected_at"], 1_796_639_460);
    assert_eq!(ev[0]["attrs"]["collector"], "operator-1");
    assert_eq!(ev[1]["attrs"]["step"], "proc/read/2");
    assert_eq!(ev[2]["attrs"]["holds"], false);
    assert_eq!(ev[3]["kind"], "evidence-hypervisor/powered_on");
    assert_eq!(
        ev[3]["attrs"]["method"], "declared",
        "a record overrides the default"
    );
    assert_eq!(
        ev[3]["attrs"]["collected_at"], 1_796_639_580,
        "fraction dropped"
    );
    assert_eq!(
        ev[3]["attrs"]["value"],
        Json::Null,
        "a boolean claim has no value"
    );
    let ids: Vec<&str> = ev.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "evidence:store/2026-12-07-read/0",
            "evidence:store/2026-12-07-read/1",
            "evidence:store/2026-12-07-read/2",
            "evidence:store/2026-12-07-read/3"
        ]
    );
}

/// The point of the exercise: a measured value decides a requirement
/// against the map's own attribute, both ways, through the kernel.
#[test]
fn measured_values_decide_design_against_reality() {
    let measured = |a: &str, b: &str| {
        go(
            json!([
                rec("81-hw.txt", "vm-1", "version", json!({"value": a})),
                rec("81-hw.txt", "vm-2", "version", json!({"value": b}))
            ]),
            &Good,
        )
        .0
    };
    let mut snap = measured("8.0", "7.0");
    // Both kinds closed: every VM is listed, and so is every piece of
    // evidence about one, or a missing match is unknown rather than a fail.
    snap["closed"] = json!([
        {"kind": "vm", "basis": ["src:vcenter"], "as_of": 1_796_690_000},
        {"kind": "evidence-vm/version", "basis": ["src:vcenter"], "as_of": 1_796_690_000}
    ]);
    let req = Requirement {
        id: "version.matches".into(),
        formula: Some(
            "(forall (x vm) (exists (e evidence-vm/version) (and (same (to e) x) \
             (= (attr e claim) \"version\") (= (attr e holds) #t) (= (attr e verified) #t) \
             (= (attr e value) (attr x version)))))"
                .into(),
        ),
        ..Requirement::default()
    };
    let cat = |r: Requirement| Catalogue {
        format: crate::report::CATALOGUE_FORMAT.into(),
        max_closure_age: 7_948_800,
        levels: vec![],
        definitions: vec![],
        requirements: vec![r],
    };
    let decide = |s: &Json| {
        // vm:c and vm:d have no version and no evidence: drop them here.
        let mut s = s.clone();
        s["objects"]
            .as_array_mut()
            .unwrap()
            .retain(|o| o["id"] != "vm:c" && o["id"] != "vm:d");
        run(&Snapshot::from_value(&s).unwrap(), &cat(req.clone()), None)
            .unwrap()
            .results[0]
            .verdict
    };
    assert_eq!(decide(&snap), Verdict::Pass);
    let mut open = snap.clone();
    open["closed"] = json!([open["closed"][0].clone()]);
    assert_eq!(decide(&open), Verdict::Pass, "a witness needs no closure");
    let mut drift = measured("8.0", "7.1");
    drift["closed"] = snap["closed"].clone();
    assert_eq!(
        decide(&drift),
        Verdict::Fail,
        "a VM running other than the map says"
    );
    drift["closed"] = open["closed"].clone();
    assert_eq!(
        decide(&drift),
        Verdict::Unknown,
        "other evidence might yet match"
    );
}

// --- Integrity ---------------------------------------------------------------

#[test]
fn each_integrity_failure_leaves_unverified_evidence_with_its_reason() {
    let st = |listed: Listed, actual: Actual| FileState { listed, actual };
    let cases = [
        (
            "unlisted",
            st(Listed::No, Actual::Sha256(H.into())),
            "listed in no manifest",
        ),
        (
            "conflict",
            st(Listed::Conflict, Actual::Sha256(H.into())),
            "disagree",
        ),
        (
            "missing",
            st(Listed::Once(H.into()), Actual::Missing),
            "missing",
        ),
        (
            "link",
            st(Listed::Once(H.into()), Actual::NotRegular),
            "not a regular file",
        ),
        (
            "changed",
            st(Listed::Once(H.into()), Actual::Sha256(H2.into())),
            "no longer hashes",
        ),
        (
            "unreadable",
            st(Listed::Unreadable, Actual::Sha256(H.into())),
            "cannot be read",
        ),
        (
            "nested",
            st(Listed::Once(H.into()), Actual::InOtherCapture),
            "another capture's folder",
        ),
    ];
    for (name, state, why) in cases {
        let files = Table([(format!("{name}.txt"), state)].into());
        let (snap, log) = go(
            json!([rec(
                &format!("{name}.txt"),
                "vm-1",
                "version",
                json!({"value": "8.0"})
            )]),
            &files,
        );
        assert_eq!((log.evidence, log.verified), (1, 0), "{name}");
        assert!(
            log.unverified[0].reason.contains(why),
            "{name}: {:?}",
            log.unverified
        );
        assert_eq!(evidence(&snap)[0]["attrs"]["verified"], false, "{name}");
        // A hash is recorded only for a file it was checked against.
        assert_eq!(
            evidence(&snap)[0]["attrs"]["raw_sha256"],
            Json::Null,
            "{name}"
        );
    }
    // The capture's own metadata unverified makes every record unverified;
    // what is compared is the bytes parsed, whatever the file holds now.
    let bytes = capture(json!([rec(
        "ok.txt",
        "vm-1",
        "version",
        json!({"value": "8.0"})
    )]));
    let caps = [Capture {
        label: "s/c",
        manifest: &bytes,
    }];
    for (listing, why) in [
        (Listed::No, "listed in no manifest"),
        (Listed::Conflict, "disagree"),
        (Listed::Unreadable, "cannot be read"),
        (Listed::Once(H.into()), "no longer hashes"),
    ] {
        let files = Listing {
            files: &Good,
            manifest: listing,
        };
        let (snap, log) = assemble(&map(), &claims(), "source", &caps, &files, "m").unwrap();
        assert_eq!((log.evidence, log.verified), (1, 0), "{why}");
        assert_eq!(
            evidence(&snap)[0]["attrs"]["raw_sha256"],
            Json::Null,
            "{why}"
        );
        assert!(
            log.unverified[0].reason.contains("manifest.json")
                && log.unverified[0].reason.contains(why),
            "{log:?}"
        );
    }
    let files = Listing {
        files: &Good,
        manifest: listed(&bytes),
    };
    assert_eq!(
        assemble(&map(), &claims(), "source", &caps, &files, "m")
            .unwrap()
            .1
            .verified,
        1
    );
}

/// A map object whose kind is not a string is no asset, and does not stop
/// the assembly.
#[test]
fn an_object_with_no_kind_name_is_never_resolved() {
    let mut m = map();
    m["objects"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "odd", "kind": 5, "attrs": {"vcenter_moref": "vm-77"}}));
    let bytes = capture(json!([rec(
        "ok.txt",
        "vm-77",
        "version",
        json!({"value": "8.0"})
    )]));
    let caps = [Capture {
        label: "s/c",
        manifest: &bytes,
    }];
    let files = Listing {
        files: &Good,
        manifest: listed(&bytes),
    };
    let (_, log) = assemble(&m, &claims(), "source", &caps, &files, "m").unwrap();
    assert_eq!((log.evidence, log.unresolved.len()), (0, 1), "{log:?}");
}

// --- Refusals ------------------------------------------------------------------

/// Each of these is refused: reported once, never evidence, never dropped.
fn refused_cases() -> Vec<(&'static str, Json)> {
    vec![
        (
            "unregistered claim",
            rec("a.txt", "vm-1", "colour", json!({})),
        ),
        (
            "value on a boolean claim",
            rec("a.txt", "vm-1", "powered_on", json!({"value": "yes"})),
        ),
        (
            "valued claim without value",
            rec("a.txt", "vm-1", "vlan", json!({})),
        ),
        (
            "decimal with zero",
            rec("a.txt", "vm-1", "vlan", json!({"value": "030"})),
        ),
        (
            "decimal with words",
            rec("a.txt", "vm-1", "vlan", json!({"value": "VLAN 30"})),
        ),
        (
            "decimal with space",
            rec("a.txt", "vm-1", "vlan", json!({"value": " 30"})),
        ),
        (
            "text with edge space",
            rec("a.txt", "vm-1", "version", json!({"value": "8.0 "})),
        ),
        (
            "text with control",
            rec("a.txt", "vm-1", "version", json!({"value": "8.0\n9"})),
        ),
        (
            "token with space",
            rec("a.txt", "vm-1", "name", json!({"value": "a b"})),
        ),
        (
            "value_ref on text",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value_ref": {"vcenter_moref": "host-1"}}),
            ),
        ),
        (
            "pem value",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "-----BEGIN CERTIFICATE-----"}),
            ),
        ),
        (
            "password value",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "password=hunter2"}),
            ),
        ),
        (
            "base64 key value",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts"}),
            ),
        ),
        (
            "hex key value",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "0123456789abcdef0123456789abcdef01234567"}),
            ),
        ),
        (
            "key file",
            rec(
                "backup-claves.txt",
                "vm-1",
                "version",
                json!({"value": "8.0"}),
            ),
        ),
        (
            "pem file",
            rec("certs/host.pem", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "ssh key file",
            rec("id_ed25519", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "parent path",
            rec("../other/a.txt", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "absolute path",
            rec("/etc/hosts", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "empty segment",
            rec("a//b.txt", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "backslash",
            rec("a\\b.txt", "vm-1", "version", json!({"value": "8.0"})),
        ),
        (
            "bad method",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "method": "guessed"}),
            ),
        ),
        (
            "local time",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collected_at": "2026-12-07T11:31:00+01:00"}),
            ),
        ),
        (
            "no zone",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collected_at": "2026-12-07 10:31:00"}),
            ),
        ),
        (
            "no such day",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collected_at": "2026-02-29T10:31:00Z"}),
            ),
        ),
        (
            "source not a source",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "source": "vm:a"}),
            ),
        ),
        (
            "unknown field",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "trust": "high"}),
            ),
        ),
        (
            "secret collector",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collector": "token abc"}),
            ),
        ),
        (
            "both asset forms",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "asset": "vm:a"}),
            ),
        ),
        (
            "two-key asset_ref",
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "asset_ref": {"vcenter_moref": "vm-1", "x": "y"}}),
            ),
        ),
        (
            "secret asset_ref",
            rec(
                "a.txt",
                "-----BEGIN KEY",
                "version",
                json!({"value": "8.0"}),
            ),
        ),
    ]
}

#[test]
fn each_malformed_record_is_refused_and_named() {
    for (name, r) in refused_cases() {
        let (snap, log) = go(
            json!([r, rec("ok.txt", "vm-1", "version", json!({"value": "8.0"}))]),
            &Good,
        );
        assert_eq!(
            (log.records, log.evidence, log.refused.len()),
            (2, 1, 1),
            "{name}: {log:?}"
        );
        assert_eq!(log.refused[0].record, Some(0), "{name}");
        assert_eq!(evidence(&snap).len(), 1, "{name}");
    }
}

/// A credential, refused, appears nowhere in what the assembler writes: not
/// in the snapshot, and not in the log, whichever field carried it (a
/// reason may quote a field; serde quotes a wrongly typed value).
#[test]
fn a_refused_credential_never_reaches_the_output() {
    let secrets = [
        "-----BEGIN CERTIFICATE-----",
        "password=hunter2",
        "Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts",
    ];
    for s in secrets {
        let records = json!([
            rec("a.txt", "vm-1", "version", json!({"value": s})),
            rec("a.txt", "vm-1", "name", json!({"value": s})),
            rec(s, "vm-1", "version", json!({"value": "8.0"})),
            rec(
                &format!("dir/{s}"),
                "vm-1",
                "version",
                json!({"value": "8.0"})
            ),
            rec("a.txt", s, "version", json!({"value": "8.0"})),
            rec("a.txt", "vm-1", s, json!({"value": "8.0"})),
            rec("a.txt", "vm-1", "hosted_on", json!({"value": s})),
            rec(
                "a.txt",
                "vm-1",
                "hosted_on",
                json!({"value_ref": {"vcenter_moref": s}})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "source": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "method": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collector": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "step": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "collected_at": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "holds": s})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "asset": s, "asset_ref": null})
            ),
            json!({"file": "a.txt", "asset": s, "claim": "version", "value": "8.0", "holds": true}),
            json!({"file": "a.txt", "asset_ref": {s: "vm-1"}, "claim": "version", "value": "8.0", "holds": true}),
        ]);
        let n = records.as_array().unwrap().len();
        let bytes = serde_json::to_vec(&json!({
            "format": "maeverify-capture/1", "source": "src:vcenter", "method": "observed",
            "collected_at": "2026-12-07T10:31:00Z", "records": records, "unresolved": [s]
        }))
        .unwrap();
        let bad_cap = serde_json::to_vec(&json!({"format": s, "records": []})).unwrap();
        let typed =
            serde_json::to_vec(&json!({"format": "maeverify-capture/1", "records": s})).unwrap();
        let caps = [
            Capture {
                label: "s/a",
                manifest: &bytes,
            },
            Capture {
                label: "s/b",
                manifest: &bad_cap,
            },
            Capture {
                label: "s/c",
                manifest: &typed,
            },
        ];
        let (snap, log) = assemble(&map(), &claims(), "source", &caps, &Good, "m").unwrap();
        let out = format!("{snap}{}", serde_json::to_string(&log).unwrap());
        assert!(!out.contains(s), "{s} leaked: {log:#?}");
        assert_eq!(log.records, n);
        assert_eq!(log.evidence, 0, "{s}: {log:#?}");
        assert_eq!(log.refused.len() + log.unresolved.len(), n + 2, "{s}");
        // A label is withheld, and only its capture refused.
        let good = capture(json!([rec(
            "a.txt",
            "vm-1",
            "version",
            json!({"value": "8.0"})
        )]));
        let label = format!("store/{s}");
        let caps = [
            Capture {
                label: &label,
                manifest: &good,
            },
            Capture {
                label: "store/read-2",
                manifest: &good,
            },
        ];
        let (snap, log) = assemble(&map(), &claims(), "source", &caps, &Good, "m").unwrap();
        let out = format!("{snap}{}", serde_json::to_string(&log).unwrap());
        assert!(!out.contains(s), "{s} leaked: {log:#?}");
        assert_eq!(log.captures, 2, "{s}");
        assert_eq!(log.records, 1, "{s}: only the other capture is read");
        assert_eq!(evidence(&snap).len(), 1, "{s}");
        assert_eq!(log.refused.len(), 1, "{s}");
        assert_eq!(log.refused[0].capture, WITHHELD, "{s}");
        assert_eq!(log.refused[0].record, None, "{s}");
    }
}

/// A label's parts are checked one by one: the `/` joining a store root's
/// name to a capture folder's is not part of either name, and joined they
/// would read as one long base64 run. Each part is still checked whole, so
/// a credential in any one of them is withheld.
#[test]
fn a_label_is_checked_part_by_part() {
    let good = capture(json!([rec(
        "a.txt",
        "vm-1",
        "version",
        json!({"value": "8.0"})
    )]));
    let folder = "20261208T084224Z-SW_SYNTH";
    let joined = format!("captures/{folder}");
    assert!(looks_secret(&joined), "the joined label is the trap");
    assert!(!looks_secret("captures") && !looks_secret(folder));
    let key = "Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts";
    for (label, refused) in [
        (joined.clone(), false),
        (format!("captures/nested/{folder}"), false),
        (format!("{key}/{folder}"), true),
        (format!("captures/{key}"), true),
        (format!("captures/{key}/read"), true),
    ] {
        let caps = [Capture {
            label: &label,
            manifest: &good,
        }];
        let (snap, log) = assemble(&map(), &claims(), "source", &caps, &Good, "m").unwrap();
        assert_eq!(log.refused.len(), usize::from(refused), "{label}: {log:#?}");
        assert_eq!(evidence(&snap).len(), usize::from(!refused), "{label}");
    }
}

/// A value in a field of the wrong type is never quoted, even one that does
/// not look like a credential: a password in the wrong field is still one.
#[test]
fn a_wrongly_typed_value_is_never_quoted() {
    let plain = "correct-horse-battery";
    assert!(!looks_secret(plain));
    let (_, log) = go(
        json!([
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "holds": plain})
            ),
            rec(
                "a.txt",
                "vm-1",
                "version",
                json!({"value": "8.0", "asset_ref": plain})
            ),
            json!({"file": "a.txt", "asset": "vm:a", "claim": "version", "value": "8.0", "holds": true, "step": [plain]})
        ]),
        &Good,
    );
    assert_eq!(log.refused.len(), 3, "{log:?}");
    let text = serde_json::to_string(&log).unwrap();
    assert!(!text.contains(plain), "{text}");
    // A missing or unknown field is still named.
    let (_, log) = go(
        json!([{"file": "a.txt", "asset": "vm:a", "claim": "version", "value": "8.0"}]),
        &Good,
    );
    assert!(log.refused[0].reason.contains("holds"), "{log:?}");
}

// --- Resolution ---------------------------------------------------------------

#[test]
fn an_asset_that_names_no_entity_or_several_is_unresolved() {
    let cases = [
        (
            "no match",
            rec("a.txt", "vm-404", "version", json!({"value": "8.0"})),
            0,
        ),
        (
            "two matches",
            rec("a.txt", "vm-dup", "version", json!({"value": "8.0"})),
            2,
        ),
        (
            "an edge",
            rec("a.txt", "edge-1", "version", json!({"value": "8.0"})),
            0,
        ),
        (
            "unknown id",
            json!({"file": "a.txt", "asset": "vm:zz", "claim": "version", "value": "8.0", "holds": true}),
            0,
        ),
        (
            "edge id",
            json!({"file": "a.txt", "asset": "e:a-h1", "claim": "version", "value": "8.0", "holds": true}),
            0,
        ),
        (
            "ambiguous value",
            rec(
                "a.txt",
                "vm-1",
                "hosted_on",
                json!({"value_ref": {"vcenter_moref": "vm-dup"}}),
            ),
            2,
        ),
    ];
    for (name, r, n) in cases {
        let (snap, log) = go(json!([r]), &Good);
        assert_eq!(
            (log.evidence, log.unresolved.len()),
            (0, 1),
            "{name}: {log:?}"
        );
        assert_eq!(log.unresolved[0].matches, n, "{name}");
        assert!(evidence(&snap).is_empty(), "{name}");
    }
    let direct = json!({"file": "a.txt", "asset": "vm:b", "claim": "version", "value": "7.0", "holds": true});
    assert_eq!(evidence(&go(json!([direct]), &Good).0)[0]["to"], "vm:b");
}

/// Over random mixes: every record is counted exactly once, and the
/// snapshot holds exactly the evidence the log counts.
#[test]
fn every_record_is_accounted_for_exactly_once() {
    let bad = refused_cases();
    for seed in 0..200 {
        let mut rng = Rng::new(seed);
        let n = rng.below(12);
        let records: Vec<Json> = (0..n)
            .map(|_| match rng.below(3) {
                0 => bad[rng.below(bad.len())].1.clone(),
                1 => rec(
                    "a.txt",
                    ["vm-404", "vm-dup"][rng.below(2)],
                    "version",
                    json!({"value": "8.0"}),
                ),
                _ => rec(
                    "a.txt",
                    ["vm-1", "vm-2", "host-1"][rng.below(3)],
                    "version",
                    json!({"value": "8.0"}),
                ),
            })
            .collect();
        let (snap, log) = go(json!(records), &Good);
        assert_eq!(log.records, n);
        assert_eq!(
            log.evidence + log.refused.len() + log.unresolved.len(),
            n,
            "seed {seed}"
        );
        assert_eq!(evidence(&snap).len(), log.evidence, "seed {seed}");
        Snapshot::from_value(&snap).expect("loads");
    }
}

// --- Captures ------------------------------------------------------------------

#[test]
fn a_capture_that_cannot_be_read_is_one_refusal() {
    let cases: [(&str, &[u8]); 4] = [
        ("not json", b"{"),
        (
            "duplicate key",
            br#"{"format": "maeverify-capture/1", "format": "x", "records": []}"#,
        ),
        (
            "wrong format",
            br#"{"format": "maeverify-capture/0", "records": [{}]}"#,
        ),
        (
            "unknown field",
            br#"{"format": "maeverify-capture/1", "records": [], "extra": 1}"#,
        ),
    ];
    for (name, bytes) in cases {
        let caps = [Capture {
            label: "s/c",
            manifest: bytes,
        }];
        let (_, log) = assemble(&map(), &claims(), "source", &caps, &Good, "m").unwrap();
        assert_eq!((log.records, log.refused.len()), (0, 1), "{name}");
        assert_eq!(log.refused[0].record, None, "{name}");
    }
    let ok = capture(json!([]));
    let twice = [
        Capture {
            label: "s/c",
            manifest: &ok,
        },
        Capture {
            label: "s/c",
            manifest: &ok,
        },
    ];
    assert!(
        assemble(&map(), &claims(), "source", &twice, &Good, "m").is_err(),
        "a label twice"
    );
    let unparsed = serde_json::to_vec(
        &json!({"format": "maeverify-capture/1", "records": [], "unresolved": ["network-2002"]}),
    )
    .unwrap();
    let caps = [Capture {
        label: "s/c",
        manifest: &unparsed,
    }];
    let (_, log) = assemble(&map(), &claims(), "source", &caps, &Good, "m").unwrap();
    assert_eq!(log.capture_unresolved.len(), 1);
}

#[test]
fn an_evidence_kind_the_map_already_declares_is_refused() {
    let mut m = map();
    m["schema"]["kinds"]["evidence-vm/version"] = json!({"attrs": {}});
    let bytes = capture(json!([rec(
        "a.txt",
        "vm-1",
        "version",
        json!({"value": "8.0"})
    )]));
    let caps = [Capture {
        label: "s/c",
        manifest: &bytes,
    }];
    assert!(assemble(&m, &claims(), "source", &caps, &Good, "m").is_err());
    let mut wrong = claims();
    wrong.format = "maeverify-claims/0".into();
    assert!(assemble(&map(), &wrong, "source", &caps, &Good, "m").is_err());
    assert!(assemble(&map(), &claims(), "no-such-kind", &caps, &Good, "m").is_err());
}

// --- Time and secrets ------------------------------------------------------------

#[test]
fn utc_times_parse_exactly() {
    for (s, want) in [
        ("1970-01-01T00:00:00Z", 0),
        ("1969-12-31T23:59:59Z", -1),
        ("2000-02-29T00:00:00Z", 951_782_400),
        ("1999-12-31T23:59:59Z", 946_684_799),
        ("2100-03-01T00:00:00Z", 4_107_542_400),
        ("2026-12-07T10:31:00Z", 1_796_639_460),
        ("2026-12-07T10:31:00.999Z", 1_796_639_460),
        ("2026-12-07T10:31:00+00:00", 1_796_639_460),
    ] {
        assert_eq!(parse_utc(s), Ok(want), "{s}");
    }
    for s in [
        "2100-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-12-07T24:00:00Z",
        "2026-12-07T10:31:00z",
        "2026-12-07T10:31:00-00:00",
        "2026-12-07T10:31:00.Z",
        "2026-12-07T10:31Z",
        "2026-12-07",
        "",
    ] {
        assert!(parse_utc(s).is_err(), "{s}");
    }
}

#[test]
fn ordinary_values_are_not_mistaken_for_credentials() {
    for v in [
        "nightly_full_backup_of_everything_please_keep",
        "vm-1001",
        "8.0.3 build 24022515",
        "564d2f8e-1c3b-4a5d-9e7f-0123456789ab",
        "564D2F8E-1C3B-4A5D-9E7F-0123456789AB",
        "Gi1/0/42",
        "veeam-job-nightly-01",
        "vlan99-admin",
    ] {
        assert!(!looks_secret(v), "{v}");
    }
}

// --- A store on disk ----------------------------------------------------------------

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mae-verify-assemble-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_store_on_disk_verifies_what_its_manifests_list() {
    let root = dir("store").join("kept");
    let cap = root.join("2026-12-07-read");
    std::fs::create_dir_all(&cap).unwrap();
    let manifest = capture(json!([
        rec("81-hw.txt", "vm-1", "version", json!({"value": "8.0"})),
        rec("83-net.txt", "vm-2", "vlan", json!({"value": "30"})),
        rec("84-link.txt", "vm-2", "version", json!({"value": "7.0"})),
        rec("via/85-out.txt", "vm-2", "version", json!({"value": "7.0"}))
    ]));
    std::fs::write(cap.join("manifest.json"), &manifest).unwrap();
    std::fs::write(cap.join("81-hw.txt"), b"hardware").unwrap();
    std::fs::write(cap.join("83-net.txt"), b"networks").unwrap();
    std::os::unix::fs::symlink(cap.join("81-hw.txt"), cap.join("84-link.txt")).unwrap();
    // A folder that is a link: its file is regular, but reached through it.
    let elsewhere = root.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("85-out.txt"), b"outside").unwrap();
    std::os::unix::fs::symlink(&elsewhere, cap.join("via")).unwrap();
    // A root manifest covers the capture's folder; a historical one is ignored.
    let sums = format!(
        "{}  2026-12-07-read/manifest.json\n{}  2026-12-07-read/81-hw.txt\n{} *2026-12-07-read/83-net.txt\n{}  2026-12-07-read/84-link.txt\n{}  2026-12-07-read/via/85-out.txt\n",
        sha256_hex(&manifest), sha256_hex(b"hardware"), sha256_hex(b"networks"), sha256_hex(b"hardware"), sha256_hex(b"outside")
    );
    std::fs::write(root.join("SHA256SUMS"), sums).unwrap();
    std::fs::write(
        root.join("files.before-redaction.sha256"),
        format!("{H}  2026-12-07-read/81-hw.txt\n"),
    )
    .unwrap();
    let store = Store::scan(std::slice::from_ref(&root)).unwrap();
    let labels: Vec<&str> = store.captures().map(|(l, _)| l).collect();
    assert_eq!(labels, ["kept/2026-12-07-read"]);
    let caps = [Capture {
        label: labels[0],
        manifest: &manifest,
    }];
    let (_, log) = assemble(&map(), &claims(), "source", &caps, &store, "m").unwrap();
    assert_eq!((log.evidence, log.verified), (4, 2), "{log:?}");
    assert!(
        log.unverified
            .iter()
            .all(|u| u.reason.contains("not a regular file")),
        "a link, of a file or of a folder on the way, never verifies: {log:?}"
    );
    // The linked folder `via`, which no manifest lists (a link counts, and
    // is not walked), and the two listed files that are links. Not the
    // manifests themselves, not a nested capture's files.
    assert_eq!(store.problems(labels[0]), 3);
    let nested = cap.join("inner");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("manifest.json"), b"{}").unwrap();
    std::fs::write(nested.join("x.txt"), b"x").unwrap();
    std::fs::write(cap.join("notes.sha256"), "").unwrap();
    let store = Store::scan(std::slice::from_ref(&root)).unwrap();
    assert_eq!(
        store.problems("kept/2026-12-07-read"),
        4,
        "inside a capture, notes.sha256 is a raw output, not a manifest"
    );
    assert_eq!(
        store.problems("kept/2026-12-07-read/inner"),
        2,
        "its manifest.json and x.txt"
    );
    std::fs::write(cap.join("stray.txt"), b"?").unwrap();
    let store = Store::scan(std::slice::from_ref(&root)).unwrap();
    assert_eq!(store.problems("kept/2026-12-07-read"), 5);
    assert_eq!(store.problems("kept/no-such-capture"), 1);
    std::fs::remove_dir_all(&nested).unwrap();
    std::fs::remove_file(cap.join("stray.txt")).unwrap();
    std::fs::remove_file(cap.join("notes.sha256")).unwrap();
    // Change a listed file: it no longer verifies.
    std::fs::write(cap.join("83-net.txt"), b"networks, edited").unwrap();
    let store = Store::scan(std::slice::from_ref(&root)).unwrap();
    let (_, log) = assemble(&map(), &claims(), "source", &caps, &store, "m").unwrap();
    assert_eq!(log.verified, 1);
    // A second manifest disagreeing on a file makes it a conflict.
    std::fs::write(cap.join("SHA256SUMS"), format!("{H}  81-hw.txt\n")).unwrap();
    let store = Store::scan(std::slice::from_ref(&root)).unwrap();
    let (_, log) = assemble(&map(), &claims(), "source", &caps, &store, "m").unwrap();
    assert_eq!(log.verified, 0, "{log:?}");
    assert!(
        log.unverified
            .iter()
            .any(|u| u.id.ends_with("/0") && u.reason.contains("disagree")),
        "{log:?}"
    );
    std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

/// A store `root` holding a capture `a` (with `x.txt`) under folder `bad`,
/// and a capture `b` beside it, each listed by its own `SHA256SUMS`.
fn two_folders(root: &Path) -> (String, String) {
    for (folder, cap) in [("bad", "a"), ("good", "b")] {
        let c = root.join(folder).join(cap);
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("manifest.json"), b"{}").unwrap();
        std::fs::write(c.join("x.txt"), b"x").unwrap();
        let sums = format!(
            "{}  {cap}/manifest.json\n{}  {cap}/x.txt\n",
            sha256_hex(b"{}"),
            sha256_hex(b"x")
        );
        std::fs::write(root.join(folder).join("SHA256SUMS"), sums).unwrap();
    }
    let name = root.file_name().unwrap().to_str().unwrap();
    (format!("{name}/bad/a"), format!("{name}/good/b"))
}

#[test]
fn a_manifest_that_cannot_be_read_makes_its_folder_unreadable() {
    for (name, text) in [
        ("short", "abc  a.txt\n".to_string()),
        ("one space", format!("{H} a.txt\n")),
        ("not hex", format!("{}  a.txt\n", "g".repeat(64))),
        ("leaves", format!("{H}  ../a.txt\n")),
        ("absolute", format!("{H}  /etc/hosts\n")),
    ] {
        let root = dir(&format!("bad-{}", name.replace(' ', "-")));
        let (a, b) = two_folders(&root);
        let store = Store::scan(std::slice::from_ref(&root)).unwrap();
        assert_eq!((store.problems(&a), store.problems(&b)), (0, 0), "{name}");
        // A valid line first, then the bad one: nothing of it is kept.
        let sums = root.join("bad").join("SHA256SUMS");
        let mut text_all = std::fs::read_to_string(&sums).unwrap();
        text_all.push_str(&text);
        std::fs::write(&sums, text_all).unwrap();
        let store = Store::scan(std::slice::from_ref(&root)).unwrap();
        let st = store.state(&a, "x.txt");
        assert_eq!(st.listed, Listed::Unreadable, "{name}");
        assert!(store.problems(&a) > 0, "{name}");
        assert_eq!(
            store.problems(&b),
            0,
            "{name}: the other folder is untouched"
        );
        assert_eq!(
            store.state(&b, "x.txt").listed,
            Listed::Once(sha256_hex(b"x"))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
    // A linked folder is not walked: its manifest.json makes no capture.
    let root = dir("linked");
    let real = dir("linked-target");
    std::fs::write(real.join("manifest.json"), b"{}").unwrap();
    std::os::unix::fs::symlink(&real, root.join("cap")).unwrap();
    assert_eq!(
        Store::scan(std::slice::from_ref(&root))
            .unwrap()
            .captures()
            .count(),
        0
    );
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&real).unwrap();
}
