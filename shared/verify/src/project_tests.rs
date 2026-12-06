//! Tests for the KB projection (ADR-123 D10): each way information can be
//! lost must leave a verdict unknown, never flip it.

use serde_json::{json, Value as Json};

use crate::api::project_json;
use crate::formula::{parse, typecheck};
use crate::kernel::{check, Policy};
use crate::model::Snapshot;
use crate::oracle::Rng;
use crate::project::{project, read_date, KbNodes, Mapping, Projection};
use crate::prove::{prove, Outcome};
use crate::tests::{holds_on_completions, random_formula};

const POLICY: Policy = Policy {
    max_closure_age: 1_000,
};

/// The mapping onto the kernel tests' schema, plus `recon`, the basis.
fn mapping() -> Json {
    json!({
        "format": "maeverify-map/1",
        "kinds": {
            "host": {"select": {"tag": "host"}, "attrs": {
                "level": {"type": "int", "property": "LEVEL", "null": ["none"]},
                "mfa": {"type": "bool", "property": "MFA", "null": ["none"]},
                "zone": {"type": "sym", "property": "ZONE", "null": ["none"]}}},
            "flow": {"select": {"tag": "flow"},
                "from": "host", "to": "host", "from_property": "FROM", "to_property": "TO",
                "attrs": {
                    "crosses": {"type": "bool", "property": "CROSSES"},
                    "port": {"type": "int", "property": "PORT"}}},
            "ev": {"select": {"property": {"key": "TYPE", "equals": "evidence"}}, "attrs": {
                "src": {"type": "sym", "property": "SOURCE"},
                "at": {"type": "int", "property": "AT"},
                "ok": {"type": "bool", "property": "OK"}}},
            "recon": {"select": {"tag": "recon"}}
        },
        "closed": [
            {"kind": "host", "basis": ["recon"], "as_of_property": "AS_OF", "count_property": "HOSTS"},
            {"kind": "flow", "basis": ["recon"], "as_of_property": "AS_OF", "count_property": "FLOWS"},
            {"kind": "ev", "basis": ["recon"], "as_of_property": "AS_OF", "count_property": "EVS"}
        ]
    })
}

/// A reconciliation, as of 90, that counted what `list` holds.
fn recon_of(list: &[Json]) -> Json {
    let count = |f: &dyn Fn(&Json) -> usize| list.iter().map(f).sum::<usize>().to_string();
    let tagged = |t: &'static str| {
        move |n: &Json| usize::from(n["tags"].as_array().is_some_and(|a| a.contains(&json!(t))))
    };
    let mut covers: Vec<(Json, Json)> = list
        .iter()
        .flat_map(|n| {
            n["links"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |l| (n["id"].clone(), l))
        })
        .filter(|(_, l)| l["rel"] == "covers")
        .map(|(src, l)| (src, l["dst"].clone()))
        .collect();
    covers.sort_by_key(|p| p.0.to_string() + &p.1.to_string());
    covers.dedup();
    json!({"id": "recon", "tags": ["recon"], "properties": {
        "AS_OF": "90",
        "HOSTS": count(&tagged("host")),
        "FLOWS": count(&tagged("flow")),
        "EVS": count(&|n: &Json| usize::from(n["properties"]["TYPE"] == "evidence")),
        "COVERS": covers.len().to_string()}})
}

fn recon() -> Json {
    recon_of(&[])
}

fn nodes(list: Vec<Json>) -> Json {
    json!({"format": "maeverify-kbnodes/1", "nodes": list})
}

/// `list` and a reconciliation that counted it.
fn kb(mut list: Vec<Json>) -> Json {
    list.push(recon_of(&list));
    nodes(list)
}

fn run(nodes: &Json, map: &Json) -> Result<Projection, String> {
    let n: KbNodes = serde_json::from_value(nodes.clone()).map_err(|e| e.to_string())?;
    let m: Mapping = serde_json::from_value(map.clone()).map_err(|e| e.to_string())?;
    project(&n, &m, 100)
}

fn snapshot(p: &Projection) -> Snapshot {
    Snapshot::from_value(&p.snapshot).expect("a projection is a valid snapshot")
}

fn object<'a>(p: &'a Projection, id: &str) -> Option<&'a Json> {
    p.snapshot["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
}

fn decide(s: &Snapshot, text: &str) -> Outcome {
    let f = parse(text).expect("parses");
    typecheck(&s.kinds, &f).expect("type-checks");
    let o = prove(s, POLICY, &f);
    match &o {
        Outcome::True(c) => {
            check(s, POLICY, &f, true, c).expect("kernel accepts");
        }
        Outcome::False(c) => {
            check(s, POLICY, &f, false, c).expect("kernel accepts");
        }
        Outcome::Unknown(_) => {}
    }
    o
}

fn host(id: &str, props: Json) -> Json {
    json!({"id": id, "tags": ["host"], "properties": props})
}

fn flow(id: &str, from: &str, to: &str) -> Json {
    json!({"id": id, "tags": ["flow"], "properties": {"FROM": from, "TO": to}})
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

#[test]
fn absent_is_unknown_a_null_word_is_null_and_garbage_is_unknown() {
    let p = run(
        &kb(vec![
            host("a", json!({"MFA": "true", "LEVEL": " 3 "})),
            host("b", json!({})),
            host("c", json!({"MFA": "none"})),
            host("d", json!({"MFA": "yes", "LEVEL": "3.5"})),
        ]),
        &mapping(),
    )
    .unwrap();
    assert_eq!(
        object(&p, "a").unwrap()["attrs"],
        json!({"mfa": true, "level": 3})
    );
    assert_eq!(object(&p, "b").unwrap()["attrs"], json!({}));
    assert_eq!(object(&p, "c").unwrap()["attrs"], json!({"mfa": null}));
    assert_eq!(object(&p, "d").unwrap()["attrs"], json!({}));
    let about_d: Vec<_> = p.diagnostics.iter().filter(|d| d.subject == "d").collect();
    assert_eq!(about_d.len(), 2, "{:?}", p.diagnostics);

    // The garbage is unknown, so a forall over hosts is not decided by it.
    let s = snapshot(&p);
    let o = decide(&s, "(forall (h host) (= (attr h mfa) #t))");
    assert!(
        matches!(o, Outcome::False(_)),
        "c's known-absent mfa fails it"
    );
    let o = decide(&s, "(exists (h host) (= (attr h mfa) #f))");
    assert!(matches!(o, Outcome::Unknown(_)), "b and d might be #f");
}

#[test]
fn keys_read_case_insensitively_and_a_key_set_twice_is_unknown() {
    let p = run(
        &kb(vec![
            host("a", json!({"mfa": "true"})),
            host("b", json!({"MFA": "true", "Mfa": "false"})),
        ]),
        &mapping(),
    )
    .unwrap();
    assert_eq!(object(&p, "a").unwrap()["attrs"], json!({"mfa": true}));
    assert_eq!(object(&p, "b").unwrap()["attrs"], json!({}));
}

#[test]
fn a_values_table_maps_words_and_refuses_the_rest() {
    let mut m = mapping();
    m["kinds"]["host"]["attrs"]["mfa"]["values"] = json!({"sí": true, "no": false});
    let p = run(
        &kb(vec![
            host("a", json!({"MFA": "sí"})),
            host("b", json!({"MFA": "true"})),
        ]),
        &m,
    )
    .unwrap();
    assert_eq!(object(&p, "a").unwrap()["attrs"], json!({"mfa": true}));
    assert_eq!(object(&p, "b").unwrap()["attrs"], json!({}));

    m["kinds"]["host"]["attrs"]["mfa"]["values"] = json!({"sí": "yes"});
    assert!(
        run(&nodes(vec![recon()]), &m).is_err(),
        "a value of the wrong type"
    );
}

#[test]
fn symbols_are_normalised_to_nfc() {
    let p = run(
        &kb(vec![host("a", json!({"ZONE": "zo\u{301}na"}))]),
        &mapping(),
    )
    .unwrap();
    assert_eq!(object(&p, "a").unwrap()["attrs"]["zone"], json!("zóna"));
}

/// The limit, stated: a mistyped symbol is a valid symbol. Two sources,
/// one misspelt, count as two, and nothing in the projection can know. An
/// enumerated vocabulary is the defence: under a `values` table the typo
/// is unknown, and the count is no longer decided.
#[test]
fn a_values_table_turns_a_symbol_typo_into_unknown() {
    const TWO_SOURCES: &str = "(at-least 2 (e ev) #t src)";
    let ev =
        |id: &str, src: &str| json!({"id": id, "properties": {"TYPE": "evidence", "SOURCE": src}});
    let list = || kb(vec![ev("e1", "scanner"), ev("e2", "scaner")]);
    let p = run(&list(), &mapping()).unwrap();
    assert!(matches!(
        decide(&snapshot(&p), TWO_SOURCES),
        Outcome::True(_)
    ));

    let mut m = mapping();
    m["kinds"]["ev"]["attrs"]["src"]["values"] =
        json!({"scanner": "scanner", "inventory": "inventory"});
    let p = run(&list(), &m).unwrap();
    let o = decide(&snapshot(&p), TWO_SOURCES);
    assert!(matches!(o, Outcome::Unknown(_)), "{o:?}");
    assert!(p.diagnostics.iter().any(|d| d.subject == "e2"));
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

#[test]
fn org_dates_read_against_python_datetime() {
    // Oracle values from Python's datetime, not from this code.
    assert_eq!(read_date("2026-12-01", 0), Some(1_796_083_200));
    assert_eq!(read_date("<2026-12-01 Tue 10:30>", 60), Some(1_796_117_400));
    assert_eq!(read_date("[2026-12-01 mar.]", 0), Some(1_796_083_200));
    assert_eq!(read_date("2000-03-01", 0), Some(11_017 * 86_400));
    assert_eq!(read_date("1969-12-31", 0), Some(-86_400));
    assert_eq!(read_date("2024-02-29", 0), Some(19_782 * 86_400));
    for bad in [
        "2026-02-29",
        "2026-13-01",
        "2026-12-00",
        "2026-12-1",
        "<2026-12-01 Tue>--<2026-12-02 Wed>",
        "<2026-12-01 Tue +1w>",
        "<2026-12-01 Tue 25:00>",
        "1 Dec 2026",
        "",
        "+202-12-01",
        "2026-+1-01",
        "2026-12-01 10:30 11:30",
        "<2026-12-01 Tue 10:5>",
        "2026-12-01 +1:30",
        "2026-12-01 Tue Wed",
        "2026-12-01 10:30 Tue",
    ] {
        assert_eq!(read_date(bad, 0), None, "{bad:?}");
    }
    assert_eq!(read_date("<2026-12-01 9:30>", 0), Some(1_796_117_400));
    // An offset far outside any zone cannot wrap into a plausible time.
    assert_eq!(read_date("2026-12-01", i64::MAX), None);
    assert_eq!(read_date("2026-12-01", i64::MIN), None);
}

#[test]
fn the_offset_must_be_a_real_utc_offset() {
    for (offset, ok) in [
        (840, true),
        (-720, true),
        (841, false),
        (-721, false),
        (i64::MAX, false),
    ] {
        let mut m = mapping();
        m["utc_offset_minutes"] = json!(offset);
        assert_eq!(run(&kb(vec![]), &m).is_ok(), ok, "{offset}");
    }
}

/// A null word belongs to one attribute: "none" is known-absent for a
/// host's zone and a real symbol for evidence's source, which declares none.
#[test]
fn null_words_are_per_attribute() {
    let p = run(
        &kb(vec![
            host("h", json!({"ZONE": "none"})),
            json!({"id": "e", "properties": {"TYPE": "evidence", "SOURCE": "none"}}),
        ]),
        &mapping(),
    )
    .unwrap();
    assert_eq!(object(&p, "h").unwrap()["attrs"], json!({"zone": null}));
    assert_eq!(object(&p, "e").unwrap()["attrs"], json!({"src": "none"}));
    let mut m = mapping();
    m["null"] = json!(["none"]);
    assert!(
        run(&kb(vec![]), &m).is_err(),
        "a mapping-wide null list is refused"
    );
}

#[test]
fn a_selector_key_set_twice_selects_nothing_and_says_so() {
    let e = json!({"id": "e", "properties": {"TYPE": "evidence", "type": "evidence"}});
    let p = run(&nodes(vec![e, recon()]), &mapping()).unwrap();
    assert!(object(&p, "e").is_none());
    assert!(
        p.diagnostics.iter().any(|d| d.subject == "e"),
        "{:?}",
        p.diagnostics
    );
}

#[test]
fn keys_fold_case_beyond_ascii() {
    let mut m = mapping();
    m["kinds"]["host"]["attrs"]["year"] = json!({"type": "int", "property": "AÑO"});
    let p = run(
        &kb(vec![
            host("a", json!({"año": "2026"})),
            host("b", json!({"AÑO": "2026", "año": "2025"})),
        ]),
        &m,
    )
    .unwrap();
    assert_eq!(object(&p, "a").unwrap()["attrs"], json!({"year": 2026}));
    assert_eq!(object(&p, "b").unwrap()["attrs"], json!({}));
}

#[test]
fn a_date_needs_the_mapping_to_say_its_offset() {
    let mut m = mapping();
    m["kinds"]["ev"]["attrs"]["at"]["format"] = json!("date");
    let err = run(&nodes(vec![recon()]), &m).unwrap_err();
    assert!(err.contains("utc_offset_minutes"), "{err}");
    m["utc_offset_minutes"] = json!(60);
    let p = run(
        &kb(vec![
            json!({"id": "e", "properties": {"TYPE": "evidence", "AT": "<2026-12-01 Tue 10:30>"}}),
        ]),
        &m,
    )
    .unwrap();
    assert_eq!(
        object(&p, "e").unwrap()["attrs"]["at"],
        json!(1_796_117_400)
    );
}

// ---------------------------------------------------------------------------
// Edges
// ---------------------------------------------------------------------------

#[test]
fn a_node_backed_edge_reads_org_links_to_its_ends() {
    let p = run(
        &kb(vec![
            host("h1", json!({})),
            host("h2", json!({})),
            flow("f", "[[id:h1][the web host]]", "[[h2]]"),
        ]),
        &mapping(),
    )
    .unwrap();
    let f = object(&p, "f").unwrap();
    assert_eq!((&f["from"], &f["to"]), (&json!("h1"), &json!("h2")));
    assert_eq!(p.closures_dropped, vec![]);
}

const NO_PATH_TO_DB: &str = "(no-path (a host (= (attr a zone) \"internet\")) \
                             (b host (= (attr b zone) \"db\")) (flow))";

/// The attack: one mistyped end. Dropping the edge from a kind still
/// claimed closed would prove a separation the system does not have.
#[test]
fn an_edge_that_cannot_be_placed_drops_its_kinds_closure() {
    let kb = |to: &str| {
        kb(vec![
            host("web", json!({"ZONE": "internet"})),
            host("db", json!({"ZONE": "db"})),
            flow("f", "web", to),
        ])
    };
    let whole = run(&kb("db"), &mapping()).unwrap();
    assert!(matches!(
        decide(&snapshot(&whole), NO_PATH_TO_DB),
        Outcome::False(_)
    ));

    for broken in ["dbb", "[[id:db]] [[id:web]]", "recon", ""] {
        let p = run(&kb(broken), &mapping()).unwrap();
        assert!(object(&p, "f").is_none(), "{broken:?}");
        assert!(
            p.closures_dropped.iter().any(|d| d.subject == "flow"),
            "{broken:?}: {:?}",
            p.closures_dropped
        );
        let o = decide(&snapshot(&p), NO_PATH_TO_DB);
        assert!(matches!(o, Outcome::Unknown(_)), "{broken:?}: {o:?}");
    }
}

/// A stale reconciliation whose count happens to match what was projected:
/// the count cannot notice the lost edge, so the lost edge itself must
/// drop the claim.
#[test]
fn a_lost_edge_drops_the_closure_even_when_the_count_matches() {
    let mut list = vec![
        host("web", json!({"ZONE": "internet"})),
        host("mid", json!({})),
        host("db", json!({"ZONE": "db"})),
        flow("g", "web", "mid"),
        flow("f", "mid", "dbb"),
    ];
    let mut r = recon_of(&list);
    r["properties"]["FLOWS"] = json!("1");
    list.push(r);
    let p = run(&nodes(list), &mapping()).unwrap();
    assert!(object(&p, "g").is_some() && object(&p, "f").is_none());
    let flow_drops: Vec<_> = p
        .closures_dropped
        .iter()
        .filter(|d| d.subject == "flow")
        .collect();
    assert_eq!(flow_drops.len(), 1);
    assert!(
        flow_drops[0].what.contains("could not be placed"),
        "{flow_drops:?}"
    );
    let o = decide(&snapshot(&p), NO_PATH_TO_DB);
    assert!(matches!(o, Outcome::Unknown(_)), "{o:?}");
}

fn link_mapping() -> Json {
    let mut m = mapping();
    m["kinds"]["doc"] = json!({"select": {"tag": "doc"}});
    m["links"] = json!({"covers": {"rel": "covers", "from": "doc", "to": "host"}});
    m["closed"].as_array_mut().unwrap().push(json!(
        {"kind": "covers", "basis": ["recon"], "as_of_property": "AS_OF", "count_property": "COVERS"}
    ));
    m
}

fn doc(id: &str, links: Json) -> Json {
    json!({"id": id, "tags": ["doc"], "links": links})
}

#[test]
fn links_become_edges_and_a_stray_link_opens_its_kind() {
    let covers =
        |dst: &str| json!([{"dst": dst, "rel": "covers"}, {"dst": dst, "rel": "mentions"}]);
    let good = run(
        &kb(vec![host("h", json!({})), doc("d", covers("h"))]),
        &link_mapping(),
    )
    .unwrap();
    assert!(object(&good, "covers:d->h").is_some());
    assert_eq!(good.closures_dropped, vec![]);
    let o = decide(&snapshot(&good), "(forall (c covers) (same (to c) (to c)))");
    assert!(matches!(o, Outcome::True(_)));

    // A link to a node that does not exist, and one to a node of another kind.
    for dst in ["gone", "recon"] {
        let p = run(
            &kb(vec![host("h", json!({})), doc("d", covers(dst))]),
            &link_mapping(),
        )
        .unwrap();
        assert!(
            p.closures_dropped.iter().any(|d| d.subject == "covers"),
            "{dst}"
        );
        let o = decide(&snapshot(&p), "(not (exists (c covers) #t))");
        assert!(matches!(o, Outcome::Unknown(_)), "{dst}: {o:?}");
    }
}

#[test]
fn an_edge_id_that_is_a_nodes_id_is_refused() {
    let p = run(
        &kb(vec![
            host("h", json!({})),
            doc("d", json!([{"dst": "h", "rel": "covers"}])),
            json!({"id": "covers:d->h", "tags": ["doc"]}),
        ]),
        &link_mapping(),
    );
    assert!(p.unwrap_err().contains("covers:d->h"));
}

// ---------------------------------------------------------------------------
// Selection and closure
// ---------------------------------------------------------------------------

#[test]
fn a_node_two_kinds_select_is_refused() {
    let err = run(
        &kb(vec![json!({"id": "x", "tags": ["host", "flow"]})]),
        &mapping(),
    )
    .unwrap_err();
    assert!(err.contains("\"x\""), "{err}");
}

/// The mapping with `host` chosen by the kind as written.
fn kind_mapping() -> Json {
    let mut m = mapping();
    m["kinds"]["host"]["select"] = json!({"kind": "host"});
    m
}

/// Only a known written kind that is exactly the selector's is chosen: an
/// unknown one is never read as anything, and is named.
#[test]
fn a_kind_selector_chooses_by_the_kind_as_written_only() {
    let list = vec![
        json!({"id": "a", "kind": "host"}),
        json!({"id": "b"}),
        json!({"id": "c", "kind": "Host"}),
        json!({"id": "d", "kind": "hostess"}),
    ];
    let p = run(&nodes([list, vec![recon()]].concat()), &kind_mapping()).unwrap();
    assert!(object(&p, "a").is_some());
    for id in ["b", "c", "d"] {
        assert!(object(&p, id).is_none(), "{id}");
    }
    let said = |s: &str| p.diagnostics.iter().filter(|d| d.subject == s).count();
    assert_eq!(said("b"), 1, "{:?}", p.diagnostics);
    assert_eq!(said("a") + said("c") + said("d"), 0, "{:?}", p.diagnostics);
}

#[test]
fn a_kind_and_a_tag_choosing_one_node_is_refused() {
    let err = run(
        &kb(vec![json!({"id": "x", "kind": "host", "tags": ["flow"]})]),
        &kind_mapping(),
    )
    .unwrap_err();
    assert!(err.contains("\"x\""), "{err}");
}

/// A selector that matches nothing reads, in every verdict, like an empty
/// kind: the projection says which kinds chose no node.
#[test]
fn every_kind_that_chose_no_node_is_said() {
    let empty = |p: &Projection| -> Vec<String> {
        p.diagnostics
            .iter()
            .filter(|d| d.what.contains("chose no node"))
            .map(|d| d.subject.clone())
            .collect()
    };
    let p = run(&nodes(vec![recon()]), &mapping()).unwrap();
    assert_eq!(empty(&p), ["ev", "flow", "host"]);
    let p = run(&kb(vec![host("h", json!({}))]), &mapping()).unwrap();
    assert_eq!(empty(&p), ["ev", "flow"]);
}

/// A host whose written kind is unknown leaves its kind unseen; only the
/// basis's count notices, and the claim is dropped: never a pass over one
/// host where there are two.
#[test]
fn the_count_catches_a_node_a_kind_selector_cannot_see() {
    let r = json!({"id": "recon", "tags": ["recon"], "properties": {
        "AS_OF": "90", "HOSTS": "2", "FLOWS": "0", "EVS": "0"}});
    let list = vec![
        json!({"id": "h1", "kind": "host", "properties": {"MFA": "true"}}),
        json!({"id": "h2", "properties": {"MFA": "false"}}),
        r,
    ];
    let p = run(&nodes(list), &kind_mapping()).unwrap();
    assert!(
        p.closures_dropped.iter().any(|d| d.subject == "host"),
        "{:?}",
        p.closures_dropped
    );
    assert!(matches!(
        decide(&snapshot(&p), "(forall (h host) (= (attr h mfa) #t))"),
        Outcome::Unknown(_)
    ));
}

#[test]
fn a_closure_needs_a_whole_read_a_projected_basis_and_a_readable_date() {
    let base = || {
        let mut list = vec![host("h", json!({"MFA": "true"}))];
        list.push(recon_of(&list));
        list
    };
    let p = run(&nodes(base()), &mapping()).unwrap();
    assert_eq!(p.closures_dropped, vec![]);
    let o = decide(&snapshot(&p), "(forall (h host) (= (attr h mfa) #t))");
    assert!(matches!(o, Outcome::True(_)));

    let mut incomplete = nodes(base());
    incomplete["incomplete"] = json!(["3 rows could not be read"]);
    let mut no_date = base();
    no_date[1]["properties"]["AS_OF"] = json!("soon");
    let mut not_projected = base();
    not_projected[1]["tags"] = json!([]);
    let mut miscounted = base();
    miscounted[1]["properties"]["FLOWS"] = json!("1");
    miscounted[1]["properties"]["EVS"] = json!("x");
    miscounted[1]["properties"]["HOSTS"] = json!("2");
    for kb in [
        incomplete,
        nodes(no_date),
        nodes(not_projected),
        nodes(miscounted),
    ] {
        let p = run(&kb, &mapping()).unwrap();
        assert_eq!(p.closures_dropped.len(), 3, "{:?}", p.closures_dropped);
        let o = decide(&snapshot(&p), "(forall (h host) (= (attr h mfa) #t))");
        assert!(matches!(o, Outcome::Unknown(_)), "{o:?}");
    }
}

#[test]
fn the_oldest_basis_date_is_the_claims() {
    let mut m = mapping();
    m["closed"] = json!([
        {"kind": "host", "basis": ["r1", "r2"], "as_of_property": "AS_OF", "count_property": "HOSTS"}
    ]);
    let r = |id: &str, at: &str| json!({"id": id, "tags": ["recon"], "properties": {"AS_OF": at, "HOSTS": "0"}});
    let p = run(&nodes(vec![r("r1", "95"), r("r2", "40")]), &m).unwrap();
    assert_eq!(p.snapshot["closed"][0]["as_of"], json!(40));
}

// ---------------------------------------------------------------------------
// Strict inputs
// ---------------------------------------------------------------------------

#[test]
fn unknown_fields_are_refused_at_every_level() {
    let n = nodes(vec![recon()]).to_string();
    let m = mapping().to_string();
    assert!(project_json(&n, &m, 100).is_ok());
    let edits: [(&str, &str); 7] = [
        (
            "\"format\": \"maeverify-map/1\"",
            "\"format\": \"maeverify-map/1\", \"x\": 1",
        ),
        (
            "\"select\": {\"tag\": \"recon\"}",
            "\"select\": {\"tag\": \"recon\"}, \"x\": 1",
        ),
        ("{\"tag\": \"recon\"}", "{\"tag\": \"recon\", \"x\": 1}"),
        (
            "\"equals\": \"evidence\"",
            "\"equals\": \"evidence\", \"x\": 1",
        ),
        (
            "\"property\": \"LEVEL\"",
            "\"property\": \"LEVEL\", \"x\": 1",
        ),
        (
            "\"count_property\": \"HOSTS\"",
            "\"count_property\": \"HOSTS\", \"x\": 1",
        ),
        ("\"maeverify-map/1\"", "\"maeverify-map/2\""),
    ];
    let m = serde_json::to_string(&mapping()).unwrap();
    for (from, to) in edits {
        let compact_from = from.replace(": ", ":").replace(", ", ",");
        let compact_to = to.replace(": ", ":").replace(", ", ",");
        assert!(m.contains(&compact_from), "the edit {from} applies");
        let bad = m.replacen(&compact_from, &compact_to, 1);
        assert!(project_json(&n, &bad, 100).is_err(), "{to}");
    }
    for bad in [
        json!({"format": "maeverify-kbnodes/1", "nodes": [], "x": 1}),
        nodes(vec![json!({"id": "a", "x": 1})]),
        nodes(vec![
            json!({"id": "a", "links": [{"dst": "b", "rel": "r", "x": 1}]}),
        ]),
        nodes(vec![recon(), recon()]),
        json!({"format": "maeverify-kbnodes/2", "nodes": []}),
    ] {
        assert!(project_json(&bad.to_string(), &m, 100).is_err(), "{bad}");
    }
    let dup = r#"{"format": "maeverify-kbnodes/1", "nodes": [], "nodes": []}"#;
    assert!(project_json(dup, &m, 100).is_err());
}

#[test]
fn explicit_empty_lists_are_accepted() {
    let mut m = mapping();
    m["links"] = json!({});
    m["kinds"]["ev"]["attrs"]["ok"]["null"] = json!([]);
    let mut n = nodes(vec![
        json!({"id": "z", "tags": [], "properties": {}, "links": []}),
    ]);
    n["incomplete"] = json!([]);
    assert!(project_json(&n.to_string(), &m.to_string(), 100).is_ok());
}

#[test]
fn malformed_mappings_are_refused() {
    let mut cases = Vec::new();
    let mut m = mapping();
    m["kinds"]["flow"]
        .as_object_mut()
        .unwrap()
        .remove("to_property");
    cases.push(("an edge kind missing one end", m));
    let mut m = mapping();
    m["kinds"]["flow"]["to"] = json!("flow");
    cases.push(("an end that is a relation kind", m));
    let mut m = mapping();
    m["closed"][1]["kind"] = json!("host");
    cases.push(("a kind closed twice", m));
    let mut m = mapping();
    m["closed"][0]["basis"] = json!([]);
    cases.push(("an empty basis", m));
    let mut m = link_mapping();
    m["links"]["also"] = json!({"rel": "covers", "from": "doc", "to": "host"});
    cases.push(("two link kinds with one rel and ends", m));
    let mut m = link_mapping();
    m["links"]["host"] = json!({"rel": "x", "from": "doc", "to": "host"});
    cases.push(("a link kind named like a kind", m));
    let mut m = mapping();
    m["kinds"]["host"]["attrs"]["mfa"]["type"] = json!("boolean");
    cases.push(("an unknown type", m));
    let mut m = mapping();
    m["kinds"]["host"]["attrs"]["zone"]["format"] = json!("date");
    cases.push(("a date on a sym", m));
    for (what, m) in cases {
        assert!(run(&nodes(vec![recon()]), &m).is_err(), "{what}");
    }
}

// ---------------------------------------------------------------------------
// Losing information never flips a verdict
// ---------------------------------------------------------------------------

fn random_kb(rng: &mut Rng) -> Vec<Json> {
    let mut out = Vec::new();
    let hosts = 1 + rng.below(4);
    for i in 0..hosts {
        let mut p = serde_json::Map::new();
        let mut maybe = |rng: &mut Rng, k: &str, v: String| {
            match rng.below(4) {
                0 => {}
                1 => {
                    p.insert(k.into(), json!("none"));
                }
                _ => {
                    p.insert(k.into(), json!(v));
                }
            };
        };
        let level = rng.below(3).to_string();
        maybe(rng, "LEVEL", level);
        let mfa = rng.chance(50).to_string();
        maybe(rng, "MFA", mfa);
        let zone = format!("z{}", rng.below(3));
        maybe(rng, "ZONE", zone);
        out.push(host(&format!("h{i}"), Json::Object(p)));
    }
    for i in 0..rng.below(5) {
        let (a, b) = (rng.below(hosts), rng.below(hosts));
        let mut f = flow(&format!("f{i}"), &format!("h{a}"), &format!("h{b}"));
        if rng.chance(60) {
            f["properties"]["CROSSES"] = json!(rng.chance(50).to_string());
        }
        out.push(f);
    }
    for i in 0..rng.below(4) {
        out.push(json!({"id": format!("e{i}"), "properties": {
            "TYPE": "evidence", "SOURCE": format!("s{}", rng.below(2)),
            "AT": (80 + rng.below(30)).to_string(), "OK": rng.chance(70).to_string()}}));
    }
    out.push(recon_of(&out));
    out
}

/// Symbol properties: any text is a valid symbol, so a typo there is a
/// different fact, not lost information (see
/// `a_values_table_turns_a_symbol_typo_into_unknown`).
const SYMBOLS: [&str; 2] = ["ZONE", "SOURCE"];

/// Lose information the ways a real KB does: a node deleted, a tag
/// dropped, a value mistyped (where the type can tell) or deleted (ends,
/// selectors and the reconciliation's date and count included), a read that
/// was not whole.
fn damage(rng: &mut Rng, kb: &[Json]) -> Json {
    let mut kb: Vec<Json> = kb.iter().filter(|_| !rng.chance(5)).cloned().collect();
    for n in kb.iter_mut() {
        if rng.chance(5) {
            n["tags"] = json!([]);
        }
        let Some(props) = n["properties"].as_object_mut() else {
            continue;
        };
        let keys: Vec<String> = props.keys().cloned().collect();
        for k in keys {
            match rng.below(8) {
                0 if !SYMBOLS.contains(&k.as_str()) => {
                    props.insert(k, json!("¿?"));
                }
                1 => {
                    props.remove(&k);
                }
                _ => {}
            }
        }
    }
    let mut out = nodes(kb);
    if rng.chance(10) {
        out["incomplete"] = json!(["a row could not be read"]);
    }
    out
}

#[test]
fn losing_information_never_flips_a_verdict() {
    let mut rng = Rng::new(0x9e0_1ec7);
    let (mut decided, mut kept) = (0, 0);
    for _ in 0..300 {
        let kb = random_kb(&mut rng);
        let whole = snapshot(&run(&nodes(kb.clone()), &mapping()).unwrap());
        let damaged = snapshot(&run(&damage(&mut rng, &kb), &mapping()).unwrap());
        for _ in 0..8 {
            let text = random_formula(&mut rng, 3);
            let f = parse(&text).unwrap();
            let (a, b) = (prove(&whole, POLICY, &f), prove(&damaged, POLICY, &f));
            let claim = match b {
                Outcome::True(c) => (true, c),
                Outcome::False(c) => (false, c),
                Outcome::Unknown(_) => continue,
            };
            decided += 1;
            check(&damaged, POLICY, &f, claim.0, &claim.1).expect("kernel accepts");
            // The damaged KB's verdict holds on the whole one's completions:
            // the whole KB is one of the systems the damaged one describes.
            holds_on_completions(&whole, &f, claim.0, &mut rng, 4);
            match (claim.0, a) {
                (true, Outcome::False(_)) | (false, Outcome::True(_)) => {
                    panic!("flipped: {text}")
                }
                (_, Outcome::Unknown(_)) => {}
                _ => kept += 1,
            }
        }
    }
    assert!(
        decided > 200 && kept > 200,
        "too few decided: {decided}, {kept}"
    );
}
