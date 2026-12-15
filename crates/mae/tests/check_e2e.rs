//! `mae check` through the real binary: the JSONL contract, the exit codes,
//! determinism, and hermeticity (the user's data directory is unchanged and
//! the user's daemon socket is never dialled).

mod daemon_socket_support;
use daemon_socket_support::DaemonSocket;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn shop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shared/kb/tests/fixtures/kb-types/shop")
}

/// A fake user: seeded data, and a listening socket where their daemon would be.
struct User {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl User {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["home", "config/mae", "data/mae/kb", "run"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("data/mae/kb/keep.txt"), "the user's data\n").unwrap();
        User { _tmp: tmp, root }
    }

    fn check(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_mae"))
            .arg("check")
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .output()
            .expect("run mae check")
    }

    fn data(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(d: &Path, base: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else {
                    out.insert(
                        p.strip_prefix(base).unwrap().into(),
                        std::fs::read(&p).unwrap(),
                    );
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.root.join("data"), &self.root, &mut out);
        out
    }
}

#[test]
fn the_shop_fixture_gives_its_findings_as_sorted_jsonl_and_exit_1() {
    let user = User::new();
    let daemon = DaemonSocket::listen(&user.root);
    let before = user.data();
    let shop = shop();
    let out = user.check(&["--kb-dir", shop.to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let rows: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 9, "{stdout}");
    assert!(rows.iter().any(|r| r["file"] == "vm-04.org"
        && r["line"] == 6
        && r["key"] == "7743e700c23f7ef269dc3127ca2944fa9a4006410797dce120713432e14c9ba4"));
    let keys: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r["file"].as_str().unwrap().to_string(),
                r["line"].as_u64(),
                r["key"].to_string(),
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "sorted by (file, line, check, key)");
    // Deterministic, and hermetic.
    let again = user.check(&["--kb-dir", shop.to_str().unwrap()]);
    assert_eq!(String::from_utf8(again.stdout).unwrap(), stdout);
    assert_eq!(
        user.data(),
        before,
        "mae check changed the user's data directory"
    );
    assert!(
        daemon.dialled() != Some(true),
        "mae check dialled the user's daemon socket"
    );
}

#[test]
fn a_clean_kb_exits_0_with_no_output() {
    let user = User::new();
    let kb = tempfile::tempdir().unwrap();
    std::fs::write(
        kb.path().join("a.org"),
        ":PROPERTIES:\n:ID: a\n:END:\n[[id:a][self]]\n",
    )
    .unwrap();
    let out = user.check(&["--kb-dir", kb.path().to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn a_run_that_cannot_happen_exits_2_and_prints_no_findings() {
    let user = User::new();
    let shop = shop();
    let s = shop.to_str().unwrap();
    for args in [
        vec!["--kb-dir", "/no/such/kb-dir"],
        vec!["--kb-dir", s, "--type", "nonsense"],
        vec!["--kb-dir", s, "--type", "in-vocabulary"],
        vec!["--kb-dir", s, "--instant", "soon"],
        vec![],
    ] {
        let out = user.check(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} printed findings");
        assert!(!out.stderr.is_empty(), "{args:?} gave no reason");
    }
}

/// `--from ID --path SPEC` through the binary: only the links within reach
/// are reported, the exit code follows them, the stderr summary's report
/// digest is the SHA-256 of stdout exactly, and a start the KB does not
/// hold (or a path without a start, or a path that does not parse) is a run
/// that could not happen (2), never a clean one.
#[test]
fn a_scoped_run_reports_within_reach_and_names_its_digests() {
    use sha2::Digest as _;
    let user = User::new();
    let kb = tempfile::tempdir().unwrap();
    let note = |id: &str, body: &str| format!(":PROPERTIES:\n:ID: {id}\n:END:\n{body}\n");
    std::fs::write(kb.path().join("a.org"), note("a", "[[id:b][b]]")).unwrap();
    std::fs::write(kb.path().join("b.org"), note("b", "[[id:c][c]]")).unwrap();
    std::fs::write(kb.path().join("c.org"), note("c", "[[id:gone][g]]")).unwrap();
    let d = kb.path().to_str().unwrap();

    let near = user.check(&["--kb-dir", d, "--from", "a", "--path", "over * depth 1"]);
    assert_eq!(
        near.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&near.stderr)
    );
    assert!(near.stdout.is_empty());

    let far = user.check(&["--kb-dir", d, "--from", "a", "--path", "over * depth 2"]);
    assert_eq!(far.status.code(), Some(1));
    let out = String::from_utf8(far.stdout.clone()).unwrap();
    assert_eq!(out.lines().count(), 1);
    assert!(out.contains("\"node_id\":\"c\"") && out.contains("gone"));
    let digest: String = sha2::Sha256::digest(&far.stdout)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let err = String::from_utf8_lossy(&far.stderr);
    assert!(err.contains("checked 3 node(s) from a"), "{err}");
    assert!(err.contains(&format!("report sha256:{digest}")), "{err}");
    assert!(err.contains("corpus sha256:"), "{err}");

    for args in [
        vec!["--kb-dir", d, "--from", "nope"],
        vec!["--kb-dir", d, "--path", "over *"],
        vec!["--kb-dir", d, "--from", "a", "--path", "over * depth 99"],
    ] {
        let out = user.check(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} printed findings");
    }
}
