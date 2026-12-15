//! Link integrity within reach. Synthetic KBs only: each test writes its own
//! files, so the oracle (which node's links are in scope at which depth) is
//! read off the fixture, not off the code.

use super::*;
use crate::check::report::{exit_code, to_jsonl};

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

fn kb(files: &[(&str, String)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    d
}

fn spec(s: &str) -> PathSpec {
    PathSpec::parse(s).unwrap()
}

/// `(node the link is written in, target)` of each dangling finding, sorted.
fn dangling_of(r: &ReachReport) -> Vec<(String, String)> {
    let mut v: Vec<_> = r
        .findings
        .iter()
        .filter(|f| f.class == "dangling")
        .map(|f| (f.node_id.clone().unwrap(), f.related[0].clone()))
        .collect();
    v.sort();
    v
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

/// A chain a -> b -> c -> d, each holding one broken link. The scope grows
/// one node per hop, and every node's own broken link enters with it: the
/// frontier node's links are checked even though the walk stops there.
fn chain() -> tempfile::TempDir {
    kb(&[
        ("a.org", note("a", "[[id:b][b]] and [[id:gone-a][x]]")),
        ("b.org", note("b", "[[id:c][c]] and [[id:gone-b][x]]")),
        ("c.org", note("c", "[[id:d][d]] and [[id:gone-c][x]]")),
        ("d.org", note("d", "[[id:gone-d][x]]")),
    ])
}

#[test]
fn the_scope_grows_one_node_per_hop() {
    let d = chain();
    let at = |n: u32| {
        dangling_within(
            d.path(),
            "a",
            &spec(&format!("over * depth {n}")),
            Limits::default(),
        )
        .unwrap()
    };
    assert_eq!(
        dangling_of(&at(1)),
        vec![pair("a", "gone-a"), pair("b", "gone-b")]
    );
    assert_eq!(at(2).checked, vec!["a", "b", "c"]);
    assert_eq!(dangling_of(&at(3)).len(), 4);
    // A broken link outside the scope is not reported from `a`; from `d` it is.
    let from_d =
        dangling_within(d.path(), "d", &spec("over * depth 3"), Limits::default()).unwrap();
    assert_eq!(dangling_of(&from_d), vec![pair("d", "gone-d")]);
}

/// Untyped `[[id:]]` links (relation `references`) are most of a real KB's
/// graph. A typed path alone does not walk them; `*` does.
#[test]
fn any_relation_walks_the_untyped_links() {
    let d = kb(&[
        (
            "a.org",
            note("a", "[[id:t?rel=has-step][t]] and [[id:u][u]]"),
        ),
        ("t.org", note("t", "[[id:gone-t][x]]")),
        ("u.org", note("u", "[[id:gone-u][x]]")),
    ]);
    let run = |s: &str| dangling_within(d.path(), "a", &spec(s), Limits::default()).unwrap();
    assert_eq!(
        dangling_of(&run("over has-step")),
        vec![pair("t", "gone-t")]
    );
    assert_eq!(
        dangling_of(&run("over references")),
        vec![pair("u", "gone-u")]
    );
    assert_eq!(
        dangling_of(&run("over *")),
        vec![pair("t", "gone-t"), pair("u", "gone-u")]
    );
}

/// `inverse` checks the nodes that link *to* the start: what a change to the
/// start could have broken.
#[test]
fn an_inverse_walk_checks_the_nodes_linking_in() {
    let d = chain();
    let r = dangling_within(
        d.path(),
        "c",
        &spec("over * inverse depth 1"),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(r.checked, vec!["b", "c"]);
    assert_eq!(
        dangling_of(&r),
        vec![pair("b", "gone-b"), pair("c", "gone-c")]
    );
}

/// The finding names the line the link is written on, so a reader goes
/// straight to it.
#[test]
fn a_finding_names_the_links_own_line() {
    let d = kb(&[(
        "a.org",
        format!("{}\nline 7\nline 8 has [[id:missing][m]]\n", note("a", "x")),
    )]);
    let r = dangling_within(d.path(), "a", &spec("over *"), Limits::default()).unwrap();
    let f = &r.findings[0];
    let text = std::fs::read_to_string(d.path().join("a.org")).unwrap();
    let want = text.lines().position(|l| l.contains("id:missing")).unwrap() + 1;
    assert_eq!((f.file.as_str(), f.line), ("a.org", Some(want)));
}

/// D6 budgets: a walk that runs out reports `not-evaluated`, and the exit
/// code says "not a pass" (3) — distinct from clean (0) and from an error
/// finding (1), which still wins when both are present.
#[test]
fn a_walk_out_of_budget_is_never_a_pass() {
    let fan: String = (0..20).map(|i| format!("[[id:n{i}][n]] ")).collect();
    let mut files = vec![("hub.org", note("hub", &fan))];
    let names: Vec<String> = (0..20).map(|i| format!("n{i}.org")).collect();
    for (i, name) in names.iter().enumerate() {
        files.push((name.as_str(), note(&format!("n{i}"), "clean")));
    }
    let d = kb(&files);
    let tight = Limits {
        max_nodes: 5,
        max_paths: 1_000,
    };
    let clean = dangling_within(d.path(), "hub", &spec("over *"), Limits::default()).unwrap();
    assert!(!clean.truncated);
    assert_eq!(exit_code(&clean.findings), 0);

    let cut = dangling_within(d.path(), "hub", &spec("over *"), tight).unwrap();
    assert!(cut.truncated);
    assert!(cut.findings.iter().any(|f| f.class == NOT_EVALUATED));
    assert_eq!(exit_code(&cut.findings), 3, "an incomplete walk passed");

    std::fs::write(
        d.path().join("hub.org"),
        note("hub", &format!("{fan} [[id:gone][g]]")),
    )
    .unwrap();
    let both = dangling_within(d.path(), "hub", &spec("over *"), tight).unwrap();
    assert_eq!(exit_code(&both.findings), 1);
}

/// A start the KB does not hold is a run that could not happen, not a
/// clean report.
#[test]
fn an_unknown_start_is_an_error() {
    let d = chain();
    assert!(dangling_within(d.path(), "nope", &spec("over *"), Limits::default()).is_err());
}

/// Same files, same start, same spec: the same bytes. A change to any file
/// read changes the corpus digest, even one outside the scope.
#[test]
fn the_report_is_reproducible_and_names_its_input() {
    let d = chain();
    let run =
        || dangling_within(d.path(), "a", &spec("over * depth 2"), Limits::default()).unwrap();
    let (r1, r2) = (run(), run());
    assert_eq!(to_jsonl(&r1.findings), to_jsonl(&r2.findings));
    assert_eq!(r1, r2);
    std::fs::write(d.path().join("d.org"), note("d", "changed")).unwrap();
    let r3 = run();
    assert_eq!(to_jsonl(&r1.findings), to_jsonl(&r3.findings));
    assert_ne!(r1.corpus_digest, r3.corpus_digest);
}

/// A cycle neither loops nor double-reports.
#[test]
fn a_cycle_is_walked_once() {
    let d = kb(&[
        ("a.org", note("a", "[[id:b][b]] [[id:gone][g]]")),
        ("b.org", note("b", "[[id:a][a]]")),
    ]);
    let r = dangling_within(d.path(), "a", &spec("over * depth 16"), Limits::default()).unwrap();
    assert_eq!(dangling_of(&r), vec![pair("a", "gone")]);
}

#[test]
fn the_any_relation_spec_parses() {
    assert_eq!(spec("over *").rels, vec!["*"]);
    assert_eq!(spec("over *, has-step depth 2").depth, 2);
    assert!(PathSpec::parse("over **").is_err());
}
