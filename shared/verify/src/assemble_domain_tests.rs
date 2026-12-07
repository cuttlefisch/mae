//! Domains: a kind's evidence is split by the part of the kind each object
//! is in, a capture closes only the part it read, every part is counted in
//! the log, and a requirement reaches every part through a kind family,
//! decided end to end by the kernel.

use serde_json::{json, Value as Json};

use crate::assemble::{Claims, Log};
use crate::assemble_close_tests::{assemble_all, cap, Store, T};
use crate::assemble_domain::DomainCount;
use crate::model::Snapshot;
use crate::report::{run, Catalogue, Requirement, Verdict, CATALOGUE_FORMAT};

/// Four hosts: two managed by one manager, one by another, one by none.
fn map() -> Json {
    let host = |id: &str, moref: &str, by: Option<&str>| {
        let mut attrs = json!({"vcenter_moref": moref});
        if let Some(by) = by {
            attrs["managed_by"] = json!(by);
        }
        json!({"id": id, "kind": "hypervisor", "attrs": attrs})
    };
    json!({
        "format": "maeverify/1", "instant": 1_796_700_000,
        "schema": {"kinds": {
            "hypervisor": {"attrs": {"vcenter_moref": "sym", "managed_by": "sym"}},
            "source": {"attrs": {"name": "sym"}},
            "runs-on": {"from": "hypervisor", "to": "hypervisor", "attrs": {}}
        }},
        // The map lists every host: a pass over every host is possible.
        "closed": [{"kind": "hypervisor", "basis": ["src:vcenter"], "as_of": 1_796_699_000}],
        "objects": [
            host("host:a", "h-1", Some("src:vcenter")),
            host("host:b", "h-2", Some("src:vcenter")),
            host("host:c", "h-3", Some("src:other")),
            host("host:d", "h-4", None),
            {"id": "src:vcenter", "kind": "source", "attrs": {"name": "vcenter"}}
        ]
    })
}

fn claims(domains: Json) -> Claims {
    serde_json::from_value(json!({
        "format": "maeverify-claims/1",
        "claims": {"version": {"value": "text"}},
        "domains": domains
    }))
    .unwrap()
}

fn vcenter() -> Json {
    json!({"vcenter": {"kind": "hypervisor", "where": {"managed_by": "src:vcenter"}}})
}

fn version(moref: &str) -> Json {
    json!({"file": "v.txt", "asset_ref": {"vcenter_moref": moref}, "claim": "version", "value": "8.0", "holds": true})
}

fn go(domains: Json, complete: Json, morefs: &[&str]) -> (Json, Log) {
    let records: Vec<Json> = morefs.iter().map(|m| version(m)).collect();
    let c = cap(T, complete, json!(records));
    let caps: Vec<(&str, &[u8])> = vec![("s/read", &c)];
    assemble_all(&map(), &claims(domains), &caps, &Store::of(&caps))
}

fn kind_of<'a>(snap: &'a Json, to: &str) -> &'a str {
    snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["to"] == to)
        .and_then(|o| o["kind"].as_str())
        .unwrap()
}

fn closed(snap: &Json) -> Vec<&str> {
    snap["closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .filter(|k| k.starts_with("evidence-"))
        .collect()
}

#[test]
fn each_hosts_evidence_lands_in_its_part_and_every_part_is_counted() {
    let (snap, log) = go(vcenter(), json!([]), &["h-1", "h-3", "h-4"]);
    assert_eq!(log.verified, 3, "{log:?}");
    assert_eq!(
        kind_of(&snap, "host:a"),
        "evidence-hypervisor@vcenter/version"
    );
    assert_eq!(kind_of(&snap, "host:c"), "evidence-hypervisor/version");
    assert_eq!(kind_of(&snap, "host:d"), "evidence-hypervisor/version");
    let decl = &snap["schema"]["kinds"]["evidence-hypervisor@vcenter/version"];
    assert_eq!(decl["to"], "hypervisor", "a part is of its kind");
    assert_eq!(
        log.domains,
        [
            DomainCount {
                kind: "hypervisor".into(),
                domain: Some("vcenter".into()),
                objects: 2
            },
            DomainCount {
                kind: "hypervisor".into(),
                domain: None,
                objects: 2
            },
        ]
    );
    Snapshot::from_value(&snap).expect("the assembled snapshot loads");
    // An empty domain shows, with nothing in it.
    let empty = json!({
        "vcenter": {"kind": "hypervisor", "where": {"managed_by": "src:vcenter"}},
        "lab": {"kind": "hypervisor", "where": {"managed_by": "src:nothing"}}
    });
    let (_, log) = go(empty, json!([]), &["h-1"]);
    assert!(log.domains.contains(&DomainCount {
        kind: "hypervisor".into(),
        domain: Some("lab".into()),
        objects: 0
    }));
    // Every `where` entry must hold, not any one of them.
    let one = json!({"one": {"kind": "hypervisor",
        "where": {"managed_by": "src:vcenter", "vcenter_moref": "h-1"}}});
    let (snap, log) = go(one, json!([]), &["h-1", "h-2"]);
    assert_eq!(log.domains[0].objects, 1);
    assert_eq!(kind_of(&snap, "host:b"), "evidence-hypervisor/version");
    // With no domains, nothing is counted and evidence keeps its kind.
    let (snap, log) = go(json!({}), json!([]), &["h-1"]);
    assert!(log.domains.is_empty());
    assert_eq!(kind_of(&snap, "host:a"), "evidence-hypervisor/version");
}

#[test]
fn a_reading_complete_over_a_part_closes_that_part_only() {
    let over = |o: &str| json!([{"claim": "version", "over": o}]);
    let (snap, log) = go(vcenter(), over("hypervisor@vcenter"), &["h-1", "h-2"]);
    assert_eq!(
        closed(&snap),
        ["evidence-hypervisor@vcenter/version"],
        "{log:?}"
    );
    assert_eq!((log.closed[0].in_scope, log.closed[0].with_record), (2, 2));
    // Over the whole kind: every part closes, each with its own count.
    let (snap, log) = go(vcenter(), over("hypervisor"), &["h-1", "h-2", "h-3"]);
    assert_eq!(
        closed(&snap),
        [
            "evidence-hypervisor/version",
            "evidence-hypervisor@vcenter/version"
        ],
        "{log:?}"
    );
    let counts: Vec<(usize, usize)> = log
        .closed
        .iter()
        .map(|c| (c.in_scope, c.with_record))
        .collect();
    assert_eq!(counts, [(2, 1), (2, 2)]);
    // A domain the registry does not declare: the declaration is refused.
    let (snap, log) = go(vcenter(), over("hypervisor@nope"), &["h-1"]);
    assert!(closed(&snap).is_empty());
    assert!(log.refused[0].reason.contains("nor a domain"), "{log:?}");
}

/// Every host has a version, looked for in every part through a family.
const EVERY_HOST: &str = "(forall (h hypervisor) (exists (e evidence-hypervisor@*/version) \
    (and (same (to e) h) (= (attr e verified) #t))))";

fn decide(snap: &Json, formula: &str) -> Verdict {
    decide_with(snap, json!([]), formula)
}

fn decide_with(snap: &Json, definitions: Json, formula: &str) -> Verdict {
    let cat = Catalogue {
        format: CATALOGUE_FORMAT.into(),
        max_closure_age: 7_948_800,
        levels: vec![],
        definitions: serde_json::from_value(definitions).unwrap(),
        requirements: vec![Requirement {
            id: "r".into(),
            formula: Some(formula.into()),
            ..Requirement::default()
        }],
    };
    let snap = Snapshot::from_value(snap).expect("loads");
    run(&snap, &cat, None).unwrap().results[0].verdict
}

#[test]
fn a_family_reaches_every_part_and_the_kernel_decides() {
    let over = |o: &str| json!([{"claim": "version", "over": o}]);
    let all = ["h-1", "h-2", "h-3", "h-4"];
    // Every host read, every part closed: pass.
    let (snap, _) = go(vcenter(), over("hypervisor"), &all);
    assert_eq!(decide(&snap, EVERY_HOST), Verdict::Pass);
    // host:d missing, every part closed: the absence is a fail.
    let (snap, _) = go(vcenter(), over("hypervisor"), &all[..3]);
    assert_eq!(decide(&snap, EVERY_HOST), Verdict::Fail);
    // Only the vcenter part closed: host:d's absence is unknown, not a fail.
    let (snap, _) = go(vcenter(), over("hypervisor@vcenter"), &all[..3]);
    assert_eq!(decide(&snap, EVERY_HOST), Verdict::Unknown);
    // Only the vcenter part read and closed, nothing read outside it: the
    // unread part is still in the family (declared, open), so host:c's
    // absence is unknown. Were its kind left undeclared, the family would
    // reach the closed part alone and fabricate a fail.
    let (snap, _) = go(vcenter(), over("hypervisor@vcenter"), &all[..2]);
    assert!(snap["schema"]["kinds"]["evidence-hypervisor/version"].is_object());
    assert_eq!(decide(&snap, EVERY_HOST), Verdict::Unknown);
    // The hash the API gives a family formula is the report's.
    let (snap, _) = go(vcenter(), over("hypervisor"), &all);
    let cat = Catalogue {
        format: CATALOGUE_FORMAT.into(),
        max_closure_age: 7_948_800,
        levels: vec![],
        definitions: vec![],
        requirements: vec![Requirement {
            id: "r".into(),
            formula: Some(EVERY_HOST.into()),
            ..Requirement::default()
        }],
    };
    let loaded = Snapshot::from_value(&snap).unwrap();
    let report = run(&loaded, &cat, None).unwrap();
    assert_eq!(
        crate::api::formula_hash(&snap.to_string(), EVERY_HOST).unwrap(),
        report.results[0].formula_sha256.clone().unwrap()
    );
    // Naming one part instead of the family misses the hosts outside it.
    let (snap, _) = go(vcenter(), over("hypervisor"), &all);
    let only_vcenter = "(forall (h hypervisor) (exists (e evidence-hypervisor@vcenter/version) \
        (same (to e) h)))";
    assert_eq!(decide(&snap, only_vcenter), Verdict::Fail);
    // Written once as a catalogue definition, the family is expanded where
    // it is used, against the snapshot's parts: a domain added later is
    // reached without editing the definition or any requirement.
    let defs = json!([{"name": "has-version", "params": ["?h"],
        "body": "(exists (e evidence-hypervisor@*/version) (same (to e) ?h))"}]);
    let uses = "(forall (h hypervisor) (has-version h))";
    for domains in [json!({}), vcenter()] {
        let (snap, _) = go(domains, over("hypervisor"), &all);
        assert_eq!(decide_with(&snap, defs.clone(), uses), Verdict::Pass);
    }
}

#[test]
fn domains_that_cannot_partition_the_map_are_refused() {
    let both = json!({
        "vcenter": {"kind": "hypervisor", "where": {"managed_by": "src:vcenter"}},
        "first": {"kind": "hypervisor", "where": {"vcenter_moref": "h-1"}}
    });
    let caps: Vec<(&str, &[u8])> = vec![];
    for (name, domains, why) in [
        ("overlap", both, "\"host:a\" is in two domains"),
        (
            "unknown kind",
            json!({"x": {"kind": "switch", "where": {"a": "b"}}}),
            "not an entity kind",
        ),
        (
            "relation kind",
            json!({"x": {"kind": "runs-on", "where": {"a": "b"}}}),
            "not an entity kind",
        ),
        (
            "bad name",
            json!({"V": {"kind": "hypervisor", "where": {"a": "b"}}}),
            "domain name",
        ),
        (
            "empty where",
            json!({"x": {"kind": "hypervisor", "where": {}}}),
            "needs a kind",
        ),
        (
            "kind with @",
            json!({"x": {"kind": "a@b", "where": {"a": "b"}}}),
            "needs a kind",
        ),
        (
            "secret value",
            json!({"x": {"kind": "hypervisor", "where": {"a": "Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts"}}}),
            "not plain",
        ),
    ] {
        let c = claims(domains);
        let caps: Vec<crate::assemble::Capture> = caps
            .iter()
            .map(|(label, manifest)| crate::assemble::Capture { label, manifest })
            .collect();
        let err = crate::assemble::assemble(&map(), &c, "source", &caps, &Store::of(&[]), "m")
            .unwrap_err();
        assert!(err.contains(why), "{name}: {err}");
    }
    // A map kind named with @ would read as a part, whatever the domains.
    let mut m = map();
    m["schema"]["kinds"]["hypervisor@vcenter"] = json!({"attrs": {}});
    let err =
        crate::assemble::assemble(&m, &claims(json!({})), "source", &[], &Store::of(&[]), "m")
            .unwrap_err();
    assert!(err.contains("has @ in its name"), "{err}");
    let err =
        crate::assemble::assemble(&m, &claims(vcenter()), "source", &[], &Store::of(&[]), "m")
            .unwrap_err();
    assert!(err.contains("has @ in its name"), "{err}");
}
