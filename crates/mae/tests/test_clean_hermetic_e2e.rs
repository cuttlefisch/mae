//! `mae --test PATH --clean` is hermetic: it does not read the user's
//! init.scm, does not change the user's data directory, and does not reach
//! the user's daemon. Driven through the real binary against a fake user
//! whose configuration, data and daemon socket are all present and
//! observable, with a negative control (the same run without --clean) that
//! shows the fixture does see each kind of leak.

use std::collections::BTreeMap;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;

struct FakeUser {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl FakeUser {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["home", "config/mae", "data/mae/kb", "cache", "state", "run"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        // The user's init.scm sets an option a hermetic run must not see.
        std::fs::write(
            root.join("config/mae/init.scm"),
            "(set-option! \"tab_width\" \"7\")\n",
        )
        .unwrap();
        std::fs::write(root.join("data/mae/kb/keep.txt"), "the user's data\n").unwrap();
        FakeUser { _tmp: tmp, root }
    }

    fn run(&self, test_file: &Path, clean: bool) -> std::process::Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mae"));
        cmd.arg("--test").arg(test_file);
        if clean {
            cmd.arg("--clean");
        }
        cmd.env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("MAE_SKIP_WIZARD", "1")
            .output()
            .expect("run mae --test")
    }

    /// Every file under the data directory with its bytes.
    fn data(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else {
                    out.insert(
                        p.strip_prefix(base).unwrap().to_path_buf(),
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

/// A test file that passes only if the user's init.scm was not evaluated.
fn marker_test(dir: &Path) -> PathBuf {
    let f = dir.join("hermetic_probe.scm");
    std::fs::write(
        &f,
        r#"(describe-group "hermetic"
  (lambda ()
    (it-test "the user's init.scm was not read"
      (lambda () (should (not (member (get-option "tab_width") '(7 "7"))))))))
"#,
    )
    .unwrap();
    f
}

#[test]
fn a_clean_test_run_reads_no_user_config_touches_no_data_and_reaches_no_daemon() {
    let user = FakeUser::new();
    let probe_dir = tempfile::tempdir().unwrap();
    let probe = marker_test(probe_dir.path());
    let listener = UnixListener::bind(user.root.join("run/mae-daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let before = user.data();

    let out = user.run(&probe, true);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "clean run failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("ok 1"), "{stdout}");
    assert_eq!(
        user.data(),
        before,
        "the clean run changed the user's data directory"
    );
    assert!(
        listener.accept().is_err(),
        "the clean run connected to the user's daemon socket"
    );
}

/// Negative control: without --clean the same run reads the user's init.scm
/// (the probe fails), writes into the user's data directory and dials the
/// user's daemon socket, which shows each of the three checks above can fail.
#[test]
fn without_clean_each_leak_is_seen() {
    let user = FakeUser::new();
    let probe_dir = tempfile::tempdir().unwrap();
    let probe = marker_test(probe_dir.path());
    let listener = UnixListener::bind(user.root.join("run/mae-daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let before = user.data();
    let out = user.run(&probe, false);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("not ok 1"),
        "the probe did not see the user's init.scm:\n{stdout}"
    );
    assert_ne!(
        user.data(),
        before,
        "the data check did not see the run's writes"
    );
    assert!(
        listener.accept().is_ok(),
        "the socket check did not see the daemon dial"
    );
}
