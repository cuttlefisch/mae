//! The commands that run no cargo: `--check`, `list`, `--since`, `--shard`,
//! the lock and the dirty-file refusal.

mod common;
use common::*;
use std::collections::BTreeSet;

#[test]
fn an_anchor_found_zero_times_is_refused() {
    let fx = Fx::committed("anchor-zero", &mutant("z", "{ 9 }", "{ 2 }", "one_is_one"));
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr()
            .contains("z: anchor found 0 times in src/lib.rs"),
        "{}",
        out.all()
    );
}

#[test]
fn an_anchor_found_twice_is_refused() {
    let fx = Fx::committed("anchor-twice", &mutant("t", "pub fn", "fn", "one_is_one"));
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr()
            .contains("t: anchor found 2 times in src/lib.rs"),
        "{}",
        out.all()
    );
}

#[test]
fn a_second_edit_is_checked_against_the_first_ones_result() {
    // Alone, each anchor occurs once; after the first edit the second's text
    // occurs twice, which is what the mutant would really meet.
    let two = "[[mutant]]\nid = \"m\"\nrunner = \"fx\"\nfilter = \"one_is_one\"\n\
               [[mutant.edit]]\nfile = \"src/lib.rs\"\nfind = '{ 5 }'\nreplace = '{ 1 }'\n\
               [[mutant.edit]]\nfile = \"src/lib.rs\"\nfind = '{ 1 }'\nreplace = '{ 2 }'\n";
    let fx = Fx::committed("anchor-sequential", two);
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr().contains("m: anchor found 2 times"),
        "{}",
        out.all()
    );
}

#[test]
fn a_filter_naming_no_test_is_refused_and_a_real_one_passes() {
    // #1145: a renamed test left a filter that selected nothing, and only the
    // nightly run's control step noticed.
    let stale = mutant(
        "f",
        "{ 5 }",
        "{ 6 }",
        "test(one_was_one) | test(one_is_one)",
    );
    let out = Fx::committed("filter-stale", &stale).mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr()
            .contains("f: filter names \"one_was_one\", which no test in . contains"),
        "{}",
        out.all()
    );
    assert!(!out.stderr().contains("\"one_is_one\""), "{}", out.all());

    let real = mutant(
        "f",
        "{ 5 }",
        "{ 6 }",
        "test(/^one_is_one$/) | test(=always_fails)",
    );
    let out = Fx::committed("filter-real", &real).mutate(&["--check"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
}

#[test]
fn a_valid_list_passes_the_check() {
    let fx = Fx::committed("check-ok", &(caught_a() + &survives_b()));
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
    assert!(out.stdout().contains("2 mutants"), "{}", out.all());
}

#[test]
fn duplicate_ids_and_unknown_runners_are_refused() {
    let dup = caught_a() + &mutant("a", "{ 5 }", "{ 6 }", "one_is_one");
    let out = Fx::committed("dup-id", &dup).mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(out.stderr().contains("duplicate id a"), "{}", out.all());

    let unknown = caught_a().replace("runner = \"fx\"", "runner = \"nope\"");
    let out = Fx::committed("unknown-runner", &unknown).mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(out.stderr().contains("unknown runner"), "{}", out.all());
}

#[test]
fn a_dirty_file_a_mutant_touches_is_refused_before_anything_runs() {
    let fx = Fx::committed("dirty", &caught_a());
    let edited = FIXTURE_LIB.to_string() + "// local edit\n";
    fx.write("src/lib.rs", &edited);
    let out = fx.mutate(&["run"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr().contains("uncommitted changes"),
        "{}",
        out.all()
    );
    assert!(fx.calls().is_empty(), "nothing may run: {:?}", fx.calls());
    assert_eq!(
        fx.read("src/lib.rs"),
        edited,
        "the local edit must be untouched"
    );
}

fn ids(out: &Out) -> Vec<String> {
    out.stdout()
        .lines()
        .map(|l| l.split('\t').next().unwrap().to_string())
        .collect()
}

#[test]
fn since_selects_by_the_files_a_mutant_edits() {
    let area = caught_a() + &mutant_in("o", "src/other.rs", "{ 7 }", "{ 8 }", "one_is_one");
    let fx = Fx::committed("since", &area);
    fx.git(&["tag", "base"]);
    fx.write("src/other.rs", "pub fn seven() -> i32 { 7 }\n// changed\n");
    fx.commit("touch other");
    assert_eq!(
        ids(&fx.mutate(&["list", "--since", "base"])),
        ["o"],
        "committed change"
    );
    assert!(
        ids(&fx.mutate(&["list", "--since", "HEAD"])).is_empty(),
        "nothing since HEAD"
    );

    fx.write("src/lib.rs", &(FIXTURE_LIB.to_string() + "// wip\n"));
    assert_eq!(
        ids(&fx.mutate(&["list", "--since", "HEAD"])),
        ["a"],
        "working tree change"
    );
    fx.git(&["checkout", "--", "src/lib.rs"]);

    fx.write("mutants/fx.toml", &(area + "# edited\n"));
    assert_eq!(
        ids(&fx.mutate(&["list", "--since", "HEAD"])),
        ["a", "o"],
        "list change"
    );
}

#[test]
fn shards_partition_by_id_and_are_stable() {
    let area: String = (0..24)
        .map(|i| mutant(&format!("m{i}"), "{ 1 }", "{ 2 }", "x"))
        .collect();
    let fx = Fx::committed("shard", &area);
    let all: BTreeSet<String> = ids(&fx.mutate(&["list"])).into_iter().collect();
    assert_eq!(all.len(), 24);
    let mut seen = BTreeSet::new();
    for i in 1..=3 {
        let arg = format!("{i}/3");
        let shard = ids(&fx.mutate(&["list", "--shard", &arg]));
        assert!(
            !shard.is_empty() && shard.len() < 24,
            "shard {i}: {shard:?}"
        );
        assert_eq!(shard, ids(&fx.mutate(&["list", "--shard", &arg])), "stable");
        for id in shard {
            assert!(seen.insert(id.clone()), "{id} in two shards");
        }
    }
    assert_eq!(seen, all, "every mutant in exactly one shard");
    assert_eq!(fx.mutate(&["list", "--shard", "0/3"]).code(), Some(2));
    assert_eq!(fx.mutate(&["list", "--shard", "4/3"]).code(), Some(2));
}

#[test]
fn a_live_lock_is_refused_and_a_dead_ones_is_taken_over() {
    let fx = Fx::committed("lock", &caught_a());
    assert_eq!(fx.mutate(&["--check"]).code(), Some(0));
    fx.write(".git/mae-mutate/lock", &std::process::id().to_string());
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(
        out.stderr().contains("another mae-mutate run"),
        "{}",
        out.all()
    );

    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    fx.write(".git/mae-mutate/lock", &dead.to_string());
    let out = fx.mutate(&["--check"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
    assert!(!fx.state("lock").exists(), "released on exit");
}

/// Inside a Slurm job the default `trabajo` prefix deadlocks: each step asks
/// for room in the job the tool already fills, and waits out its time limit.
/// The real binary refuses before it runs or edits anything.
#[test]
fn a_run_inside_a_slurm_job_is_refused_before_anything_runs() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::committed("nested", &caught_a());
    let bin = fx.dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("trabajo");
    let marker = fx.dir.join("trabajo-called");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let out = Out(fx
        .command(&["run"])
        .env_remove("MUTATE_QUEUE")
        .env("SLURM_JOB_ID", "4242")
        .env("PATH", path)
        .output()
        .unwrap());
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(out.stderr().contains("Slurm job 4242"), "{}", out.all());
    assert!(!marker.exists(), "trabajo must not be called");
    assert!(fx.calls().is_empty(), "nothing may run: {:?}", fx.calls());
    assert_eq!(fx.read("src/lib.rs"), FIXTURE_LIB, "nothing edited");
}

/// Every runner in this repository's own list ends a hung test, one of two
/// ways. A nextest runner runs the `mutate` profile, and that profile, in the
/// runner's workspace, terminates a slow test (reported `TIMEOUT [`, read as
/// caught). The Scheme runner passes `mae --test` a positive `--test-timeout`,
/// which ends the run as TAP `Bail out!`, and reads that as caught. Without
/// either, a mutant that made a guarding test hang held a queue slot for the
/// job's whole time limit.
#[test]
fn every_repo_runner_ends_a_hung_test() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |p: std::path::PathBuf| -> toml::Value {
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        toml::from_str(&text).unwrap()
    };
    let runners = read(repo.join("mutants/runners.toml"));
    let runners = runners
        .get("runner")
        .and_then(|r| r.as_table())
        .expect("[runner.*]");
    assert!(!runners.is_empty());
    for (name, r) in runners {
        let test: Vec<&str> = r["test"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if let Some(w) = test.windows(2).find(|w| w[0] == "--test-timeout") {
            assert!(
                w[1].parse::<u64>().is_ok_and(|n| n > 0),
                "{name}: --test-timeout {}",
                w[1]
            );
            let caught: Vec<&str> = r["caught"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert!(
                caught.contains(&"Bail out!"),
                "{name}: a bailed-out run must read as caught: {caught:?}"
            );
            continue;
        }
        assert!(
            test.windows(2).any(|w| w == ["--profile", "mutate"]),
            "{name}: {test:?}"
        );
        let ws = r["workspace"].as_str().unwrap();
        let cfg = read(repo.join(ws).join(".config/nextest.toml"));
        let after = cfg
            .get("profile")
            .and_then(|p| p.get("mutate"))
            .and_then(|m| m.get("slow-timeout"))
            .and_then(|s| s.get("terminate-after"))
            .and_then(|t| t.as_integer());
        assert!(
            after.is_some_and(|n| n > 0),
            "{name}: {ws}/.config/nextest.toml has no [profile.mutate] that terminates"
        );
    }
}

/// `require`, through the real binary and real git: a branch that changes a
/// guarded file fails until it adds a mutant in it; an unchanged mutant that
/// was already declared does not count; a missing guard list is an error.
#[test]
fn require_fails_a_guarded_change_until_a_mutant_is_added_in_it() {
    const GUARDS: &str = "[[guard]]\nname = \"lib\"\nreason = \"guarded in the fixture\"\npaths = [\"src/lib.rs\"]\n";
    let fx = Fx::new(
        "require",
        &mutant("old", "{ 9 }", "{ 8 }", "one_is_one").replace("{ 9 }", "{ 1 }"),
    );
    fx.write("mutants/guarded.toml", GUARDS);
    fx.commit("base");
    fx.git(&["checkout", "-q", "-b", "change"]);

    // Nothing guarded changed yet.
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
    assert!(
        out.stdout().contains("no guarded source file changed"),
        "{}",
        out.all()
    );

    // A guarded change with only the existing, unchanged mutant fails, naming it.
    let lib = fx.read("src/lib.rs");
    fx.write(
        "src/lib.rs",
        &format!("{lib}\npub fn eight() -> i32 {{ 8 }}\n"),
    );
    fx.write("src/other.rs", &format!("{}\n", fx.read("src/other.rs")));
    fx.commit("change lib");
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(1), "{}", out.all());
    assert!(
        out.stderr()
            .contains("src/lib.rs\t[lib] guarded in the fixture"),
        "{}",
        out.all()
    );
    assert!(!out.stderr().contains("src/other.rs"), "{}", out.all());

    // A new mutant in the changed file passes, and is named.
    let area = fx.read("mutants/fx.toml");
    fx.write(
        "mutants/fx.toml",
        &format!("{area}{}", mutant("new", "{ 8 }", "{ 0 }", "one_is_one")),
    );
    fx.commit("add mutant");
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
    assert!(
        out.stdout().contains("mutants in them: new"),
        "{}",
        out.all()
    );

    // Deleting the guard list does not switch the check off.
    std::fs::remove_file(fx.dir.join("mutants/guarded.toml")).unwrap();
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(2), "{}", out.all());
    assert!(out.stderr().contains("guarded.toml"), "{}", out.all());
}

#[test]
fn require_needs_a_base_and_only_require_takes_one() {
    let fx = Fx::committed("require-args", &caught_a());
    assert_eq!(fx.mutate(&["require"]).code(), Some(2));
    assert_eq!(fx.mutate(&["--check", "--base", "main"]).code(), Some(2));
}

/// Exemptions through the real binary: read from the working tree and, for
/// the base, from git. One carried over from the base excuses nothing.
#[test]
fn require_counts_only_an_exemption_new_in_the_branch() {
    const GUARDS: &str =
        "[[guard]]\nname = \"lib\"\nreason = \"guarded\"\npaths = [\"src/lib.rs\"]\n";
    const REASON: &str = "adds eight(), a pure function no stored data reaches";
    let fx = Fx::new("require-exempt", &caught_a());
    fx.write("mutants/guarded.toml", GUARDS);
    fx.write(
        "mutants/exemptions.toml",
        &format!("[[exemption]]\nfile = \"src/lib.rs\"\nreason = \"{REASON}\"\n"),
    );
    fx.commit("base, with an exemption from an earlier change");
    fx.git(&["checkout", "-q", "-b", "change"]);
    let lib = fx.read("src/lib.rs");
    fx.write(
        "src/lib.rs",
        &format!("{lib}\npub fn eight() -> i32 {{ 8 }}\n"),
    );
    fx.commit("change lib");
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(1), "{}", out.all());

    let ex = fx.read("mutants/exemptions.toml");
    fx.write(
        "mutants/exemptions.toml",
        &format!("{ex}[[exemption]]\nfile = \"src/lib.rs\"\nreason = \"tiny\"\n"),
    );
    fx.commit("token exemption");
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(1), "{}", out.all());
    assert!(
        out.stderr().contains("too short to count (4 characters)"),
        "{}",
        out.all()
    );

    fx.write(
        "mutants/exemptions.toml",
        &format!("{ex}[[exemption]]\nfile = \"src/lib.rs\"\nreason = \"{REASON}, again\"\n"),
    );
    fx.commit("real exemption");
    let out = fx.mutate(&["require", "--base", "main"]);
    assert_eq!(out.code(), Some(0), "{}", out.all());
    assert!(
        out.stdout().contains("each with a new exemption"),
        "{}",
        out.all()
    );
}
