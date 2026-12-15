//! `mae org` through the real binary: the JSONL contract, exit codes, the
//! scope rule (scratch copies and hidden worktrees are never read), and
//! `--rev`, which must read an old revision without changing the
//! repository's working tree, index or HEAD.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

/// A fake user (so the binary's hermetic sandbox has something to hide)
/// and a scratch area for trees.
struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["home", "config", "data", "run", "tree"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Env { _tmp: tmp, root }
    }

    fn tree(&self) -> PathBuf {
        self.root.join("tree")
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.tree().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn org(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_mae"))
            .arg("org")
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .output()
            .expect("run mae org")
    }

    /// `mae org SUB --dir TREE ARGS...`.
    fn run(&self, sub: &str, args: &[&str]) -> Output {
        let dir = self.tree();
        let mut a = vec![sub, "--dir", dir.to_str().unwrap()];
        a.extend_from_slice(args);
        self.org(&a)
    }

    /// git in the tree, isolated from the user's and the system's git
    /// configuration (hooks, signing) and from a GIT_DIR exported around us.
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(self.tree())
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

fn rows(out: &Output) -> Vec<Value> {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l:?}: {e}")))
        .collect()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn node(id: &str, title: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\n\n{body}\n")
}

/// A KB root with a gitignored scratch copy and an agent's worktree under a
/// hidden directory, both holding copies of the canonical note.
fn polluted(env: &Env) {
    env.write(".gitignore", "scratch/\n");
    let a = node("note-a", "Note A", "the needle is here\nsee [[id:note-b]]");
    env.write("notes/a.org", &a);
    env.write("notes/b.org", &node("note-b", "Note B", "no match"));
    env.write("scratch/copy/notes/a.org", &a);
    env.write(".claude/worktrees/w1/notes/a.org", &a);
}

#[test]
fn search_never_reports_scratch_copies_or_hidden_worktrees() {
    let env = Env::new();
    polluted(&env);
    let out = env.run("search", &["needle"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let got = rows(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["file"], "notes/a.org");
    assert_eq!(got[0]["line"], 6);
    assert_eq!(got[0]["text"], "the needle is here");
    assert_eq!(got[0]["node_id"], "note-a");
    assert_eq!(got[0]["node_title"], "Note A");
}

#[test]
fn get_does_not_see_out_of_scope_copies_as_duplicates() {
    let env = Env::new();
    polluted(&env);
    let out = env.run("get", &["note-a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let got = rows(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["file"], "notes/a.org");
    assert_eq!(got[0]["title"], "Note A");
    assert_eq!(got[0]["line_start"], 1);
    assert!(got[0]["body"]
        .as_str()
        .unwrap()
        .contains("the needle is here"));
}

#[test]
fn get_of_a_real_duplicate_prints_both_and_exits_2() {
    let env = Env::new();
    env.write("one.org", &node("dup", "First", "x"));
    env.write("sub/two.org", &node("dup", "Second", "y"));
    let out = env.run("get", &["dup"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let files: Vec<_> = rows(&out)
        .iter()
        .map(|r| r["file"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(files, vec!["one.org", "sub/two.org"]);
    let e = stderr(&out);
    assert!(e.contains("one.org") && e.contains("sub/two.org"), "{e}");
}

#[test]
fn an_invalid_regex_exits_2_with_a_clean_message_and_no_output() {
    let env = Env::new();
    polluted(&env);
    let out = env.run("search", &["--regex", "needle("]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let e = stderr(&out);
    assert!(e.contains("invalid regex"), "{e}");
    assert!(!e.contains("panicked"), "{e}");
}

#[test]
fn a_valid_regex_matches_what_a_substring_would_not() {
    let env = Env::new();
    polluted(&env);
    let out = env.run("search", &["--regex", "ne+dle is"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(rows(&out).len(), 1);
    let plain = env.run("search", &["ne+dle is"]);
    assert_eq!(rows(&plain).len(), 0);
}

#[test]
fn limit_1_of_several_ends_with_the_truncated_line() {
    let env = Env::new();
    env.write("a.org", &node("a", "A", "hit one\nhit two\nhit three"));
    let out = env.run("search", &["hit", "--limit", "1", "--context", "1"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let got = rows(&out);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0]["line"], 6);
    assert_eq!(got[0]["before"], serde_json::json!([""]));
    assert_eq!(got[0]["after"], serde_json::json!(["hit two"]));
    assert_eq!(got[1], serde_json::json!({"truncated": true, "matches": 3}));
    let text = env.run("search", &["hit", "--limit", "1", "--format", "text"]);
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        "a.org:6:hit one\n-- truncated: 1 of 3 matches shown\n"
    );
}

#[test]
fn links_to_covers_both_link_forms() {
    let env = Env::new();
    env.write("t.org", &node("target", "Target", "x"));
    env.write(
        "s.org",
        &node(
            "src",
            "Source",
            "a [[id:target]]\nb [[id:target][the target]]",
        ),
    );
    let out = env.run("links-to", &["target"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let got: Vec<_> = rows(&out)
        .iter()
        .map(|r| (r["file"].clone(), r["line"].clone(), r["src_id"].clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("s.org".into(), 6.into(), "src".into()),
            ("s.org".into(), 7.into(), "src".into()),
        ]
    );
}

#[test]
fn links_check_finds_one_dangling_link_and_one_duplicate_and_exits_1() {
    let env = Env::new();
    polluted(&env);
    env.write("notes/c.org", &node("note-c", "C", "to [[id:gone]]"));
    env.write("notes/c2.org", &node("note-c", "C again", "x"));
    let out = env.run("links-check", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(
        rows(&out),
        vec![
            serde_json::json!({"file": "notes/c.org", "line": 6, "target": "gone"}),
            serde_json::json!({"duplicate_id": "note-c", "files": ["notes/c.org", "notes/c2.org"]}),
        ]
    );
    // The canonical tree alone is clean: the copies are not duplicates.
    let clean = Env::new();
    polluted(&clean);
    let out = clean.run("links-check", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
}

#[test]
fn probe_counts_what_the_scope_rule_leaves_out() {
    let env = Env::new();
    polluted(&env);
    let out = env.run("probe", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        rows(&out),
        vec![serde_json::json!({
            "files": 2, "nodes": 2, "links": 1, "duplicate_ids": 0, "excluded_files": 2
        })]
    );
    // .maeignore brings the scratch copy back, and with it a duplicate.
    env.write(".maeignore", "!scratch/\n");
    let p = &rows(&env.run("probe", &[]))[0];
    assert_eq!(
        (p["files"].clone(), p["duplicate_ids"].clone()),
        (3.into(), 1.into())
    );
}

/// The state `--rev` must leave alone, byte for byte.
fn repo_state(env: &Env) -> (String, String, Vec<u8>, Vec<u8>) {
    (
        env.git(&["status", "--porcelain=v1", "--untracked-files=all"]),
        env.git(&["rev-parse", "HEAD"]),
        std::fs::read(env.tree().join(".git/index")).unwrap(),
        std::fs::read(env.tree().join("kb/note.org")).unwrap(),
    )
}

#[test]
fn rev_reads_the_old_revision_and_leaves_the_repository_untouched() {
    let env = Env::new();
    env.git(&["init", "-q"]);
    env.write("kb/.gitignore", "scratch/\n");
    env.write("kb/note.org", &node("n", "Old title", "old text"));
    env.write(
        "kb/gone.org",
        &node("gone", "Gone", "only in the old revision"),
    );
    env.git(&["add", "-A"]);
    env.git(&["commit", "-q", "-m", "old"]);
    let old = env.git(&["rev-parse", "HEAD"]).trim().to_string();
    env.write("kb/note.org", &node("n", "New title", "new text"));
    env.git(&["rm", "-q", "kb/gone.org"]);
    env.git(&["add", "-A"]);
    env.git(&["commit", "-q", "-m", "new"]);
    // A dirty working tree and a staged change, which must both survive.
    env.write("kb/note.org", &node("n", "Staged title", "staged text"));
    env.git(&["add", "kb/note.org"]);
    env.write("kb/note.org", &node("n", "Dirty title", "dirty text"));
    env.write("kb/untracked.org", &node("u", "U", "untracked"));
    let before = repo_state(&env);

    let kb = env.tree().join("kb");
    let kb = kb.to_str().unwrap();
    let out = env.org(&["get", "n", "--dir", kb, "--rev", &old]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let got = rows(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["title"], "Old title");
    assert_eq!(got[0]["file"], "note.org");
    let out = env.org(&["search", "old", "--dir", kb, "--rev", &old]);
    let texts: Vec<_> = rows(&out).iter().map(|r| r["text"].clone()).collect();
    assert_eq!(texts, vec!["only in the old revision", "old text"]);
    let out = env.org(&["probe", "--dir", kb, "--rev", "HEAD~1"]);
    assert_eq!(rows(&out)[0]["files"], 2, "{}", stderr(&out));
    // At the repository root (an empty prefix), the same two files.
    let top = env.tree();
    let out = env.org(&["probe", "--dir", top.to_str().unwrap(), "--rev", &old]);
    assert_eq!(rows(&out)[0]["files"], 2, "{}", stderr(&out));
    // Without --rev, the working tree is read: the dirty copy.
    let out = env.org(&["get", "n", "--dir", kb]);
    assert_eq!(rows(&out)[0]["title"], "Dirty title");

    assert_eq!(repo_state(&env), before, "--rev changed the repository");
}

#[test]
fn a_rev_that_looks_like_an_option_or_does_not_exist_exits_2() {
    let env = Env::new();
    env.git(&["init", "-q"]);
    env.write("a.org", &node("a", "A", "x"));
    env.git(&["add", "-A"]);
    env.git(&["commit", "-q", "-m", "one"]);
    for (rev, says) in [
        ("-x", "starts with '-'"),
        ("--output=/tmp/x", "starts with '-'"),
        ("HEAD:a.org", "contains ':'"),
        ("no-such-branch", "no revision"),
    ] {
        let out = env.run("probe", &["--rev", rev]);
        assert_eq!(out.status.code(), Some(2), "{rev}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{rev}");
        assert!(stderr(&out).contains(says), "{rev}: {}", stderr(&out));
    }
}

#[test]
fn help_names_every_subcommand_and_usage_errors_exit_2() {
    let env = Env::new();
    let out = env.org(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let help = String::from_utf8(out.stdout).unwrap();
    for sub in ["search", "get", "links-to", "links-check", "probe", "--rev"] {
        assert!(help.contains(sub), "help lacks {sub}");
    }
    for bad in [
        &["frobnicate", "--dir", "."][..],
        &["search", "x"],
        &["get", "--dir", "."],
        &["probe", "--dir", ".", "--regex"],
        &["probe", "--dir", "/no/such/dir"],
    ] {
        let out = env.org(bad);
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
        assert!(out.stdout.is_empty(), "{bad:?}");
    }
}
