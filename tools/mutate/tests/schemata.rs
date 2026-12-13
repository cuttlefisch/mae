//! Mutant schemata (#1247) against the fixture crate: the same verdicts as
//! building each mutant alone, from one build.

mod common;
use common::*;

fn count(calls: &[String], line: &str) -> usize {
    calls.iter().filter(|c| c.as_str() == line).count()
}

/// Its wrapper cannot compile: `one()` returns an `i32`, the mutant a string.
fn unviable_c() -> String {
    mutant("c", "{ 5 }", "{ \"five\" }", "one_is_one")
}

/// Caught through a test of a second file, so the build spans two files.
fn caught_d() -> String {
    mutant_in("d", "src/other.rs", "{ 7 }", "{ 8 }", "seven_is_seven")
}

const OTHER: &str = "pub fn seven() -> i32 { 7 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
                     fn seven_is_seven() {\n        assert_eq!(super::seven(), 7);\n    }\n}\n";

fn verdicts(out: &Out) -> Vec<String> {
    let mut v: Vec<String> = out
        .stdout()
        .lines()
        .filter(|l| {
            ["caught\t", "SURVIVED\t", "unviable\t", "no-result\t"]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .map(|l| l.split('\t').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    v.sort();
    v
}

fn fixture(name: &str) -> Fx {
    let fx = Fx::new(
        name,
        &(caught_a() + &survives_b() + &unviable_c() + &caught_d()),
    );
    fx.write("src/other.rs", OTHER);
    fx.commit("fixture");
    fx
}

#[test]
fn schemata_give_the_verdicts_each_mutant_gets_built_alone() {
    let alone = fixture("schemata-alone");
    let classic = alone.mutate(&["run", "--no-schemata"]);
    let wrapped_fx = fixture("schemata-wrapped");
    let wrapped = wrapped_fx.mutate(&["run"]);
    let expected = ["SURVIVED b", "caught a", "caught d", "unviable c"];
    assert_eq!(verdicts(&classic), expected, "{}", classic.all());
    assert_eq!(verdicts(&wrapped), expected, "{}", wrapped.all());
    // And schemata really judged them: a session sent back to building
    // alone would give the same verdicts and prove nothing.
    assert!(
        wrapped.stdout().contains("schemata: 3 mutants built once"),
        "{}",
        wrapped.all()
    );
    for fx in [&alone, &wrapped_fx] {
        assert_eq!(fx.read("src/lib.rs"), FIXTURE_LIB, "restored");
        assert_eq!(fx.read("src/other.rs"), OTHER, "restored");
        assert_eq!(
            fx.git(&["status", "--porcelain"]),
            "",
            "nothing left behind"
        );
    }
}

#[test]
fn wrapped_mutants_share_one_build_and_an_unviable_wrapper_builds_alone() {
    let fx = fixture("schemata-builds");
    let out = fx.mutate(&["run"]);
    let calls = fx.calls();
    assert!(
        out.stdout().contains("c's wrapper did not compile"),
        "{}",
        out.all()
    );
    // Round one fails on c's wrapper; round two builds a, b and d together.
    assert_eq!(count(&calls, "schemata build"), 2, "{calls:?}");
    for id in ["a", "b", "d"] {
        assert_eq!(
            count(&calls, &format!("{id} build")),
            0,
            "{id} built alone: {calls:?}"
        );
        assert_eq!(
            count(&calls, &format!("{id} test")),
            1,
            "{id} judged once: {calls:?}"
        );
    }
    assert_eq!(count(&calls, "c build"), 1, "c built alone: {calls:?}");
    assert!(
        out.stdout().contains("schemata: 3 mutants built once"),
        "{}",
        out.all()
    );
}

#[test]
fn a_wrapper_seen_by_a_test_while_off_sends_every_mutant_to_build_alone() {
    // The hook stands in for a wrapper that changes behaviour while switched
    // off: the inert check's tests fail. Nothing may be judged from that
    // build.
    let fx = Fx::new("schemata-not-inert", &(caught_a() + &survives_b()));
    fx.write(
        "hook.sh",
        // The tests run, and pass, and the step still fails: a count of
        // tests run alone would not notice.
        "if [ \"$1\" = test ] && [ \"$MUTATE_ID\" = schemata-off ]; then\n\
         cargo test -- \"$2\"; exit 1; fi\n",
    );
    fx.commit("fixture");
    let out = fx.mutate(&["run"]);
    assert!(
        out.stdout().contains("with every mutant off"),
        "{}",
        out.all()
    );
    assert_eq!(verdicts(&out), ["SURVIVED b", "caught a"], "{}", out.all());
    let calls = fx.calls();
    assert_eq!(count(&calls, "a build"), 1, "{calls:?}");
    assert_eq!(count(&calls, "b build"), 1, "{calls:?}");
    assert_eq!(fx.read("src/lib.rs"), FIXTURE_LIB);
}

#[test]
fn the_switch_is_left_off_after_a_run() {
    let fx = Fx::committed("schemata-switch", &(caught_a() + &survives_b()));
    fx.mutate(&["run"]);
    assert!(
        !fx.state("schemata-active").exists(),
        "a switch left on would turn a mutant on in the next build's tests"
    );
}

#[test]
fn a_failing_test_on_healthy_code_stops_a_schemata_run_and_judges_nothing() {
    // The inert check is a schemata run's control. A test that fails with
    // every switch off is a broken harness or a broken test, never a catch:
    // the session falls back, the healthy control fails, the run stops.
    let fx = Fx::committed(
        "schemata-control-fails",
        &(mutant("a", "{ 1 }", "{ 2 }", "always_fails")
            + &mutant("b", "{ 5 }", "{ 6 }", "always_fails")),
    );
    let out = fx.mutate(&["run"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stdout().contains("with every mutant off"),
        "{}",
        out.all()
    );
    assert!(out.stdout().contains("CONTROL FAILED"), "{}", out.all());
    assert_eq!(
        verdicts(&out),
        Vec::<String>::new(),
        "nothing judged: {}",
        out.all()
    );
    let calls = fx.calls();
    for id in ["a", "b"] {
        assert_eq!(count(&calls, &format!("{id} test")), 0, "{calls:?}");
    }
    assert_eq!(fx.read("src/lib.rs"), FIXTURE_LIB);
    // And nothing is recorded as judged.
    let results = fx.read(".git/mae-mutate/results.tsv");
    assert!(
        !results.contains("caught") && !results.contains("SURVIVED"),
        "{results}"
    );
}
