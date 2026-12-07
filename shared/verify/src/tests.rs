//! Tests: the ADR's adversarial cases, then soundness of the kernel sampled
//! over random snapshots, formulas, completions and mutated certificates.

use serde_json::{json, Value as Json};

use crate::cert::{Cert, Item};
use crate::formula::{parse, typecheck, Formula};
use crate::kernel::{check, Policy};
use crate::model::Snapshot;
use crate::oracle::{candidates, complete, eval, Rng};
use crate::prove::{prove, Outcome};

pub(crate) const POLICY: Policy = Policy {
    max_closure_age: 1_000,
};

fn schema() -> Json {
    json!({"kinds": {
        "host": {"attrs": {"level": "int", "mfa": "bool", "zone": "sym"}},
        "flow": {"attrs": {"crosses": "bool", "port": "int"}, "from": "host", "to": "host"},
        "ev":   {"attrs": {"src": "sym", "at": "int", "ok": "bool"}}
    }})
}

fn snap(objects: Json, closed: Json) -> Snapshot {
    Snapshot::from_value(&json!({
        "format": "maeverify/1", "instant": 100, "schema": schema(),
        "closed": closed, "objects": objects
    }))
    .expect("a valid snapshot")
}

fn closed_all() -> Json {
    json!([
        {"kind": "host", "basis": ["r"], "as_of": 90},
        {"kind": "flow", "basis": ["r"], "as_of": 90},
        {"kind": "ev", "basis": ["r"], "as_of": 90}
    ])
}

fn decide(s: &Snapshot, text: &str) -> Outcome {
    let f = parse(text).expect("parses");
    typecheck(&s.kinds, &f).expect("type-checks");
    let o = prove(s, POLICY, &f);
    match &o {
        Outcome::True(c) => {
            check(s, POLICY, &f, true, c).expect("the kernel accepts the prover's pass");
            assert!(check(s, POLICY, &f, false, c).is_err());
        }
        Outcome::False(c) => {
            check(s, POLICY, &f, false, c).expect("the kernel accepts the prover's fail");
            assert!(check(s, POLICY, &f, true, c).is_err());
        }
        Outcome::Unknown(_) => {}
    }
    o
}

fn is_pass(o: &Outcome) -> bool {
    matches!(o, Outcome::True(_))
}
fn is_fail(o: &Outcome) -> bool {
    matches!(o, Outcome::False(_))
}
fn is_unknown(o: &Outcome) -> bool {
    matches!(o, Outcome::Unknown(_))
}

// ---------------------------------------------------------------------------
// Adversarial cases (ADR-123 "Adversarial tests")
// ---------------------------------------------------------------------------

const EVERY_HOST_HAS_MFA: &str = "(forall (h host) (= (attr h mfa) #t))";

#[test]
fn an_open_kind_never_passes_a_forall() {
    // Every host we know has MFA, but the inventory is not shown complete:
    // a host we missed could lack it.
    let s = snap(
        json!([{"id": "a", "kind": "host", "attrs": {"mfa": true}}, {"id": "r", "kind": "ev"}]),
        json!([]),
    );
    let o = decide(&s, EVERY_HOST_HAS_MFA);
    assert!(is_unknown(&o), "{o:?}");
    // Closed, it passes.
    let s = snap(
        json!([{"id": "a", "kind": "host", "attrs": {"mfa": true}}, {"id": "r", "kind": "ev"}]),
        closed_all(),
    );
    assert!(is_pass(&decide(&s, EVERY_HOST_HAS_MFA)));
}

#[test]
fn a_counterexample_fails_even_over_an_open_kind() {
    let s = snap(
        json!([{"id": "a", "kind": "host", "attrs": {"mfa": false}}]),
        json!([]),
    );
    assert!(is_fail(&decide(&s, EVERY_HOST_HAS_MFA)));
}

#[test]
fn unknown_and_absent_are_not_false() {
    let unknown = snap(
        json!([{"id": "a", "kind": "host", "attrs": {}}, {"id": "r", "kind": "ev"}]),
        closed_all(),
    );
    let absent = snap(
        json!([{"id": "a", "kind": "host", "attrs": {"mfa": null}}, {"id": "r", "kind": "ev"}]),
        closed_all(),
    );
    // Unknown: a's mfa could be anything, so neither pass nor fail.
    assert!(is_unknown(&decide(&unknown, EVERY_HOST_HAS_MFA)));
    // Known absent is not #t: a fail.
    assert!(is_fail(&decide(&absent, EVERY_HOST_HAS_MFA)));
    // `has` tells absent from unknown.
    assert!(is_unknown(&decide(
        &unknown,
        "(forall (h host) (has h mfa))"
    )));
    assert!(is_fail(&decide(&absent, "(forall (h host) (has h mfa))")));
}

#[test]
fn a_closure_needs_a_basis_that_exists_and_is_recent() {
    let objects =
        json!([{"id": "a", "kind": "host", "attrs": {"mfa": true}}, {"id": "r", "kind": "ev"}]);
    let f = parse(EVERY_HOST_HAS_MFA).unwrap();
    let cert = Cert::Each {
        items: vec![Item {
            id: "a".into(),
            p: Cert::Atom,
        }],
    };
    for (closed, ok) in [
        (json!([{"kind": "host", "basis": ["r"], "as_of": 90}]), true),
        (json!([{"kind": "host", "basis": [], "as_of": 90}]), false),
        (
            json!([{"kind": "host", "basis": ["missing"], "as_of": 90}]),
            false,
        ),
        (
            json!([{"kind": "host", "basis": ["r"], "as_of": 101}]),
            false,
        ),
        (
            json!([{"kind": "host", "basis": ["r"], "as_of": -5_000}]),
            false,
        ),
    ] {
        let s = snap(objects.clone(), closed.clone());
        assert_eq!(check(&s, POLICY, &f, true, &cert).is_ok(), ok, "{closed}");
    }
}

#[test]
fn a_certificate_cannot_skip_an_object() {
    let s = snap(
        json!([
            {"id": "a", "kind": "host", "attrs": {"mfa": true}},
            {"id": "b", "kind": "host", "attrs": {"mfa": false}},
            {"id": "r", "kind": "ev"}
        ]),
        closed_all(),
    );
    let f = parse(EVERY_HOST_HAS_MFA).unwrap();
    let skip_b = Cert::Each {
        items: vec![Item {
            id: "a".into(),
            p: Cert::Atom,
        }],
    };
    let a_twice = Cert::Each {
        items: vec![
            Item {
                id: "a".into(),
                p: Cert::Atom,
            },
            Item {
                id: "a".into(),
                p: Cert::Atom,
            },
        ],
    };
    assert!(check(&s, POLICY, &f, true, &skip_b).is_err());
    assert!(check(&s, POLICY, &f, true, &a_twice).is_err());
}

const NO_UNGUARDED_PATH: &str =
    "(no-path (s host (= (attr s zone) \"out\")) (d host (= (attr d level) 2)) (flow) (unless (g host (= (attr g mfa) #t))))";

#[test]
fn a_blocked_destination_is_not_reached() {
    // s -> d, and d itself demands a second factor: no unguarded path.
    let s = snap(
        json!([
            {"id": "s", "kind": "host", "attrs": {"zone": "out", "level": 0, "mfa": false}},
            {"id": "d", "kind": "host", "attrs": {"zone": "in", "level": 2, "mfa": true}},
            {"id": "e", "kind": "flow", "from": "s", "to": "d", "attrs": {}},
            {"id": "r", "kind": "ev"}
        ]),
        closed_all(),
    );
    assert!(is_pass(&decide(&s, NO_UNGUARDED_PATH)));
}

#[test]
fn an_unguarded_path_fails_and_an_unknown_guard_is_unknown() {
    let path = |mfa: Json| {
        snap(
            json!([
                {"id": "s", "kind": "host", "attrs": {"zone": "out", "level": 0, "mfa": false}},
                {"id": "m", "kind": "host", "attrs": {"zone": "dmz", "level": 1, "mfa": mfa}},
                {"id": "d", "kind": "host", "attrs": {"zone": "in", "level": 2, "mfa": false}},
                {"id": "e1", "kind": "flow", "from": "s", "to": "m", "attrs": {}},
                {"id": "e2", "kind": "flow", "from": "m", "to": "d", "attrs": {}},
                {"id": "r", "kind": "ev"}
            ]),
            closed_all(),
        )
    };
    assert!(is_fail(&decide(&path(json!(false)), NO_UNGUARDED_PATH)));
    assert!(is_pass(&decide(&path(json!(true)), NO_UNGUARDED_PATH)));
    // Whether m stops the path is unknown: so is the verdict.
    let s = snap(
        json!([
            {"id": "s", "kind": "host", "attrs": {"zone": "out", "level": 0, "mfa": false}},
            {"id": "m", "kind": "host", "attrs": {"zone": "dmz", "level": 1}},
            {"id": "d", "kind": "host", "attrs": {"zone": "in", "level": 2, "mfa": false}},
            {"id": "e1", "kind": "flow", "from": "s", "to": "m", "attrs": {}},
            {"id": "e2", "kind": "flow", "from": "m", "to": "d", "attrs": {}},
            {"id": "r", "kind": "ev"}
        ]),
        closed_all(),
    );
    assert!(is_unknown(&decide(&s, NO_UNGUARDED_PATH)));
}

#[test]
fn an_invariant_must_be_closed_under_its_edges() {
    // s -> m -> d is unguarded. A forged invariant holding only s, with m
    // certified as no destination, says nothing about the edge out of m.
    let s = snap(
        json!([
            {"id": "s", "kind": "host", "attrs": {"zone": "out", "level": 0, "mfa": false}},
            {"id": "m", "kind": "host", "attrs": {"zone": "dmz", "level": 1, "mfa": false}},
            {"id": "d", "kind": "host", "attrs": {"zone": "in", "level": 2, "mfa": false}},
            {"id": "e1", "kind": "flow", "from": "s", "to": "m", "attrs": {}},
            {"id": "e2", "kind": "flow", "from": "m", "to": "d", "attrs": {}},
            {"id": "r", "kind": "ev"}
        ]),
        closed_all(),
    );
    let f = parse(NO_UNGUARDED_PATH).unwrap();
    let atom = |id: &str| Item {
        id: id.to_string(),
        p: Cert::Atom,
    };
    let forged = Cert::NoPathTrue {
        inv: vec!["s".into()],
        src_out: vec![atom("m"), atom("d")],
        blocked: vec![],
        dst_out: vec![atom("m")],
    };
    assert!(check(&s, POLICY, &f, true, &forged).is_err());
    // With m in the invariant the edge to d is seen, and d is a destination.
    let widened = Cert::NoPathTrue {
        inv: vec!["s".into(), "m".into()],
        src_out: vec![atom("d")],
        blocked: vec![],
        dst_out: vec![atom("m")],
    };
    assert!(check(&s, POLICY, &f, true, &widened).is_err());
    assert!(is_fail(&decide(&s, NO_UNGUARDED_PATH)));
}

#[test]
fn open_edges_never_prove_a_separation() {
    let s = snap(
        json!([
            {"id": "s", "kind": "host", "attrs": {"zone": "out", "level": 0, "mfa": false}},
            {"id": "d", "kind": "host", "attrs": {"zone": "in", "level": 2, "mfa": false}},
            {"id": "r", "kind": "ev"}
        ]),
        json!([{"kind": "host", "basis": ["r"], "as_of": 90}]),
    );
    // No edge is known, but flows are not shown complete.
    assert!(is_unknown(&decide(&s, NO_UNGUARDED_PATH)));
}

const FRESH_OK: &str = "(exists (e ev) (and (= (attr e ok) #t) (<= (attr e at) instant) (<= (- instant (attr e at)) 30)))";

#[test]
fn evidence_from_the_future_is_not_fresh() {
    let s = snap(
        json!([{"id": "x", "kind": "ev", "attrs": {"ok": true, "at": 150, "src": "probe"}}]),
        closed_all(),
    );
    assert!(!is_pass(&decide(&s, FRESH_OK)));
    let s = snap(
        json!([{"id": "x", "kind": "ev", "attrs": {"ok": true, "at": 90, "src": "probe"}}]),
        closed_all(),
    );
    assert!(is_pass(&decide(&s, FRESH_OK)));
}

const TWO_SOURCES: &str = "(at-least 2 (e ev) (= (attr e ok) #t) src)";

#[test]
fn independent_sources_are_counted_by_distinct_source() {
    let two = snap(
        json!([
            {"id": "x", "kind": "ev", "attrs": {"ok": true, "src": "probe"}},
            {"id": "y", "kind": "ev", "attrs": {"ok": true, "src": "config"}}
        ]),
        closed_all(),
    );
    assert!(is_pass(&decide(&two, TWO_SOURCES)));
    // Two records from one source are one source.
    let same = snap(
        json!([
            {"id": "x", "kind": "ev", "attrs": {"ok": true, "src": "probe"}},
            {"id": "y", "kind": "ev", "attrs": {"ok": true, "src": "probe"}},
            {"id": "r", "kind": "host"}
        ]),
        closed_all(),
    );
    assert!(is_fail(&decide(&same, TWO_SOURCES)));
    // Open evidence: another source may exist.
    let open = snap(
        json!([{"id": "x", "kind": "ev", "attrs": {"ok": true, "src": "probe"}}]),
        json!([]),
    );
    assert!(is_unknown(&decide(&open, TWO_SOURCES)));
}

#[test]
fn ill_typed_formulas_are_refused_before_evaluation() {
    let s = snap(json!([]), json!([]));
    for bad in [
        "(forall (h host) (= (attr h nonexistent) 1))",
        "(forall (h host) (< (attr h zone) 3))",
        "(forall (h host) (= (attr h level) #t))",
        "(forall (h host) (= (attr (from h) level) 1))",
        "(forall (h nokind) #t)",
        "(= (attr h level) 1)",
        "(no-path (s host #t) (d host #t) (host))",
    ] {
        let f = parse(bad).expect("parses");
        assert!(typecheck(&s.kinds, &f).is_err(), "{bad}");
        // And the kernel refuses it too, whatever the certificate.
        assert!(check(&s, POLICY, &f, true, &Cert::Atom).is_err());
    }
}

#[test]
fn snapshots_that_lie_about_their_shape_are_refused() {
    let base = |objects: Json| {
        Snapshot::from_value(
            &json!({"format": "maeverify/1", "instant": 1, "schema": schema(), "objects": objects}),
        )
    };
    assert!(base(json!([{"id": "a", "kind": "host"}, {"id": "a", "kind": "host"}])).is_err());
    assert!(base(json!([{"id": "a", "kind": "host", "attrs": {"level": "high"}}])).is_err());
    assert!(base(json!([{"id": "a", "kind": "host", "attrs": {"colour": "red"}}])).is_err());
    assert!(base(json!([{"id": "e", "kind": "flow", "from": "a", "to": "b"}])).is_err());
    assert!(base(
        json!([{"id": "x", "kind": "ev"}, {"id": "e", "kind": "flow", "from": "x", "to": "x"}])
    )
    .is_err());
    assert!(base(json!([{"id": "a", "kind": "martian"}])).is_err());
}

#[test]
fn the_formula_hash_is_pinned() {
    // The hash binds a reported verdict to the formula decided; it is part of
    // the report format and must not drift.
    let f = parse(EVERY_HOST_HAS_MFA).unwrap();
    assert_eq!(
        serde_json::to_string(&f).unwrap(),
        r#"{"f":"forall","var":"h","kind":"host","body":{"f":"eq","a":{"t":"attr","of":{"o":"var","v":"h"},"key":"mfa"},"b":{"t":"bool","v":true}}}"#
    );
    assert_eq!(f.hash(), f.clone().hash());
    assert_eq!(f.hash().len(), 64);
}

#[test]
fn printing_reads_back_as_the_same_formula() {
    for text in [
        EVERY_HOST_HAS_MFA,
        NO_UNGUARDED_PATH,
        FRESH_OK,
        TWO_SOURCES,
        "(implies (or #t #f) (not (and)))",
    ] {
        let f = parse(text).unwrap();
        assert_eq!(parse(&f.to_string()).unwrap(), f, "{text}");
    }
}

// ---------------------------------------------------------------------------
// Random soundness (sampled; the Lean proof is the general argument)
// ---------------------------------------------------------------------------

struct Gen<'r> {
    rng: &'r mut Rng,
    vars: Vec<(String, &'static str)>,
    next: usize,
}

impl Gen<'_> {
    fn fresh(&mut self) -> String {
        self.next += 1;
        format!("v{}", self.next)
    }

    fn var_of(&mut self, kind: &str) -> Option<String> {
        let vs: Vec<String> = self
            .vars
            .iter()
            .filter(|(_, k)| *k == kind)
            .map(|(v, _)| v.clone())
            .collect();
        (!vs.is_empty()).then(|| vs[self.rng.below(vs.len())].clone())
    }

    fn atom(&mut self) -> String {
        let n = self.rng.below(3) as i64;
        match self.rng.below(9) {
            0 if self.var_of("host").is_some() => {
                let h = self.var_of("host").unwrap();
                format!("(<= (attr {h} level) {n})")
            }
            1 if self.var_of("host").is_some() => {
                let h = self.var_of("host").unwrap();
                format!("(= (attr {h} mfa) #t)")
            }
            2 if self.var_of("host").is_some() => {
                let h = self.var_of("host").unwrap();
                format!("(= (attr {h} zone) \"z{n}\")")
            }
            3 if self.var_of("host").is_some() => {
                let h = self.var_of("host").unwrap();
                format!("(has {h} level)")
            }
            4 if self.var_of("flow").is_some() => {
                let f = self.var_of("flow").unwrap();
                format!("(= (attr (from {f}) zone) \"z{n}\")")
            }
            5 if self.var_of("flow").is_some() && self.var_of("host").is_some() => {
                let f = self.var_of("flow").unwrap();
                let h = self.var_of("host").unwrap();
                format!("(same (to {f}) {h})")
            }
            6 if self.var_of("ev").is_some() => {
                let e = self.var_of("ev").unwrap();
                format!("(<= (- instant (attr e at)) {})", 5 + n * 5)
                    .replace("attr e", &format!("attr {e}"))
            }
            7 if self.var_of("ev").is_some() => {
                let e = self.var_of("ev").unwrap();
                format!("(= (attr {e} ok) #t)")
            }
            _ => if self.rng.chance(50) { "#t" } else { "#f" }.to_string(),
        }
    }

    fn formula(&mut self, depth: usize) -> String {
        if depth == 0 {
            return self.atom();
        }
        match self.rng.below(10) {
            0 => format!("(not {})", self.formula(depth - 1)),
            1 => format!(
                "(and {} {})",
                self.formula(depth - 1),
                self.formula(depth - 1)
            ),
            2 => format!(
                "(or {} {})",
                self.formula(depth - 1),
                self.formula(depth - 1)
            ),
            3 => format!(
                "(implies {} {})",
                self.formula(depth - 1),
                self.formula(depth - 1)
            ),
            4 | 5 => {
                let kind = ["host", "flow", "ev"][self.rng.below(3)];
                let q = if self.rng.chance(50) {
                    "forall"
                } else {
                    "exists"
                };
                let v = self.fresh();
                self.vars.push((v.clone(), kind));
                let body = self.formula(depth - 1);
                self.vars.pop();
                format!("({q} ({v} {kind}) {body})")
            }
            6 => {
                let v = self.fresh();
                self.vars.push((v.clone(), "ev"));
                let body = self.formula(depth - 1);
                self.vars.pop();
                format!("(at-least {} ({v} ev) {body} src)", 1 + self.rng.below(3))
            }
            7 => {
                let sel = |g: &mut Self| {
                    let v = g.fresh();
                    g.vars.push((v.clone(), "host"));
                    let body = g.formula(depth - 1);
                    g.vars.pop();
                    format!("({v} host {body})")
                };
                let (s, d) = (sel(self), sel(self));
                let unless = if self.rng.chance(60) {
                    format!(" (unless {})", sel(self))
                } else {
                    String::new()
                };
                format!("(no-path {s} {d} (flow){unless})")
            }
            _ => self.atom(),
        }
    }
}

/// A random formula over the test schema's kinds (`host`, `flow`, `ev`).
pub(crate) fn random_formula(rng: &mut Rng, depth: usize) -> String {
    Gen {
        rng,
        vars: Vec::new(),
        next: 0,
    }
    .formula(depth)
}

fn random_cell(rng: &mut Rng, val: Json) -> Option<Json> {
    match rng.below(4) {
        0 => None,             // unknown
        1 => Some(Json::Null), // known absent
        _ => Some(val),
    }
}

pub(crate) fn random_snapshot(rng: &mut Rng) -> Snapshot {
    let mut objects = Vec::new();
    let hosts = 1 + rng.below(4);
    for i in 0..hosts {
        let mut attrs = serde_json::Map::new();
        if let Some(v) = {
            let v0 = json!(rng.below(3));
            random_cell(rng, v0)
        } {
            attrs.insert("level".into(), v);
        }
        if let Some(v) = {
            let v0 = json!(rng.chance(50));
            random_cell(rng, v0)
        } {
            attrs.insert("mfa".into(), v);
        }
        if let Some(v) = {
            let v0 = json!(format!("z{}", rng.below(3)));
            random_cell(rng, v0)
        } {
            attrs.insert("zone".into(), v);
        }
        objects.push(json!({"id": format!("h{i}"), "kind": "host", "attrs": attrs}));
    }
    for i in 0..rng.below(5) {
        objects.push(json!({"id": format!("f{i}"), "kind": "flow", "from": format!("h{}", rng.below(hosts)), "to": format!("h{}", rng.below(hosts)), "attrs": {}}));
    }
    for i in 0..rng.below(4) {
        let mut attrs = serde_json::Map::new();
        if let Some(v) = {
            let v0 = json!(format!("s{}", rng.below(3)));
            random_cell(rng, v0)
        } {
            attrs.insert("src".into(), v);
        }
        if let Some(v) = {
            let v0 = json!(80 + rng.below(30) as i64);
            random_cell(rng, v0)
        } {
            attrs.insert("at".into(), v);
        }
        if let Some(v) = {
            let v0 = json!(rng.chance(70));
            random_cell(rng, v0)
        } {
            attrs.insert("ok".into(), v);
        }
        objects.push(json!({"id": format!("e{i}"), "kind": "ev", "attrs": attrs}));
    }
    objects
        .push(json!({"id": "r", "kind": "host", "attrs": {"level": 0, "mfa": true, "zone": "z9"}}));
    let mut closed = Vec::new();
    for k in ["host", "flow", "ev"] {
        if rng.chance(60) {
            let as_of = if rng.chance(85) { 90 } else { 101 };
            closed.push(json!({"kind": k, "basis": ["r"], "as_of": as_of}));
        }
    }
    Snapshot::from_value(&json!({"format": "maeverify/1", "instant": 100, "schema": schema(), "closed": closed, "objects": objects}))
        .expect("a valid random snapshot")
}

/// Every verdict the kernel accepts holds on `n` random completions.
pub(crate) fn holds_on_completions(
    s: &Snapshot,
    f: &Formula,
    claim: bool,
    rng: &mut Rng,
    n: usize,
) {
    let cands = candidates(s, f);
    for _ in 0..n {
        let m = complete(s, POLICY, &cands, 3, rng);
        assert_eq!(
            eval(&m, &mut Vec::new(), f),
            claim,
            "unsound: {f} accepted as {claim}"
        );
    }
}

/// Perturb one node of a certificate's JSON.
pub(crate) fn mutate(rng: &mut Rng, v: &mut Json, ids: &[String]) -> bool {
    match v {
        Json::Array(a) if !a.is_empty() => match rng.below(4) {
            0 => {
                let i = rng.below(a.len());
                a.remove(i);
                true
            }
            1 if a.len() > 1 => {
                let (i, j) = (rng.below(a.len()), rng.below(a.len()));
                a.swap(i, j);
                i != j
            }
            2 => {
                let i = rng.below(a.len());
                let dup = a[i].clone();
                a.push(dup);
                true
            }
            _ => {
                let i = rng.below(a.len());
                mutate(rng, &mut a[i], ids)
            }
        },
        Json::Object(o) => {
            let keys: Vec<String> = o.keys().cloned().collect();
            let k = &keys[rng.below(keys.len())];
            let field = o.get_mut(k).unwrap();
            match field {
                Json::String(s) if k == "id" && !ids.is_empty() => {
                    *s = ids[rng.below(ids.len())].clone();
                    true
                }
                Json::String(s) if k == "c" => {
                    let tags = [
                        "atom",
                        "imp-left",
                        "imp-right",
                        "all",
                        "pick",
                        "each",
                        "witness",
                    ];
                    *s = tags[rng.below(tags.len())].to_string();
                    true
                }
                Json::Number(n) => {
                    let x = n.as_u64().unwrap_or(0);
                    *field = json!(if rng.chance(50) {
                        x + 1
                    } else {
                        x.saturating_sub(1)
                    });
                    true
                }
                _ => mutate(rng, field, ids),
            }
        }
        _ => false,
    }
}

#[test]
fn accepted_verdicts_hold_in_every_sampled_completion() {
    let (mut decided, mut unknown, mut mutants_accepted, mut mutants) = (0, 0, 0, 0);
    for seed in 0..1_500u64 {
        let mut rng = Rng::new(seed);
        let s = random_snapshot(&mut rng);
        let text = Gen {
            rng: &mut rng,
            vars: Vec::new(),
            next: 0,
        }
        .formula(3);
        let f = parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        typecheck(&s.kinds, &f).unwrap_or_else(|e| panic!("{text}: {e}"));
        let (claim, cert) = match prove(&s, POLICY, &f) {
            Outcome::True(c) => (true, c),
            Outcome::False(c) => (false, c),
            Outcome::Unknown(_) => {
                unknown += 1;
                continue;
            }
        };
        decided += 1;
        check(&s, POLICY, &f, claim, &cert)
            .unwrap_or_else(|e| panic!("seed {seed}: prover defect on {f}: {e}"));
        assert!(
            check(&s, POLICY, &f, !claim, &cert).is_err(),
            "seed {seed}: one certificate proves both"
        );
        holds_on_completions(&s, &f, claim, &mut rng, 30);

        // Mutated certificates: whatever the kernel accepts must be sound.
        let ids: Vec<String> = s.objects.iter().map(|o| o.id.clone()).collect();
        for _ in 0..6 {
            let mut j = serde_json::to_value(&cert).unwrap();
            if !mutate(&mut rng, &mut j, &ids) {
                continue;
            }
            let Ok(m) = serde_json::from_value::<Cert>(j) else {
                continue;
            };
            mutants += 1;
            for c in [true, false] {
                if check(&s, POLICY, &f, c, &m).is_ok() {
                    mutants_accepted += 1;
                    holds_on_completions(&s, &f, c, &mut rng, 30);
                }
            }
        }
    }
    // The generator must exercise both outcomes, or this test proves little.
    assert!(decided > 300, "only {decided} decided");
    assert!(unknown > 100, "only {unknown} unknown");
    assert!(mutants > 1_000, "only {mutants} mutants");
    eprintln!("decided {decided}, unknown {unknown}, mutants {mutants}, accepted mutants {mutants_accepted}");
}

/// Forged certificates, of every shape and for either claim: whatever the
/// kernel accepts holds in every sampled completion. This attacks the
/// kernel's rules at their boundaries, which the prover never visits.
#[test]
fn forged_certificates_the_kernel_accepts_are_sound() {
    let (mut forged, mut accepted) = (0, 0);
    let mut accepted_by_rule = std::collections::BTreeMap::<&str, usize>::new();
    for seed in 0..1_500u64 {
        let mut rng = Rng::new(seed ^ 0x5eed_f0f0);
        let s = random_snapshot(&mut rng);
        let text = Gen {
            rng: &mut rng,
            vars: Vec::new(),
            next: 0,
        }
        .formula(3);
        let f = parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        for _ in 0..20 {
            let claim = rng.chance(50);
            let cert = crate::forge::Forger {
                rng: &mut rng,
                snap: &s,
            }
            .forge(&f, claim);
            forged += 1;
            if check(&s, POLICY, &f, claim, &cert).is_ok() {
                accepted += 1;
                let rule = match (&f, claim) {
                    (Formula::AtLeast { .. }, false) => "at-least false",
                    (Formula::AtLeast { .. }, true) => "at-least true",
                    (Formula::NoPath { .. }, true) => "no-path true",
                    (Formula::NoPath { .. }, false) => "no-path false",
                    (Formula::Forall { .. }, true) | (Formula::Exists { .. }, false) => "each",
                    _ => "other",
                };
                *accepted_by_rule.entry(rule).or_default() += 1;
                holds_on_completions(&s, &f, claim, &mut rng, 30);
            }
        }
    }
    eprintln!("forged {forged}, accepted {accepted}: {accepted_by_rule:?}");
    // Each boundary rule must be reached, or this test proves little there.
    for rule in [
        "at-least false",
        "at-least true",
        "no-path true",
        "no-path false",
        "each",
    ] {
        let n = accepted_by_rule.get(rule).copied().unwrap_or(0);
        assert!(n >= 20, "only {n} accepted forgeries of {rule}");
    }
}
