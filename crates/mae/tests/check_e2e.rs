//! `mae check` through the real binary: the JSONL contract, the exit codes,
//! determinism, and hermeticity (the user's data directory is unchanged and
//! the user's daemon socket is never dialled).

use std::collections::BTreeMap;
use std::os::unix::net::UnixListener;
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
    let listener = UnixListener::bind(user.root.join("run/mae-daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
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
        listener.accept().is_err(),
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
