//! `scripts/prune-build-artifacts.sh` against a real cargo target directory.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTC_WRAPPER")
        // CI sets CARGO_TERM_COLOR=always; the assertions read plain text.
        .env("CARGO_TERM_COLOR", "never")
        // incremental/ is pruned by age alone, and is not what is under test.
        .env("CARGO_INCREMENTAL", "0")
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{program} {args:?}: {text}");
    text
}

fn build(dir: &Path) -> String {
    run(dir, env!("CARGO"), &["build", "--offline", "-v"])
}

fn manifest(dir: &Path, version: &str) {
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pruned\"\nversion = \"{version}\"\nedition = \"2021\"\n[workspace]\n"
        ),
    )
    .unwrap();
}

fn rlibs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("target/debug/deps"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rlib"))
        .collect()
}

/// Sets the mtime of what `find target <filter>` matches: to `stamp`, or to now.
fn touch(dir: &Path, filter: &[&str], stamp: Option<&str>) {
    let mut args = vec!["target"];
    args.extend_from_slice(filter);
    args.extend_from_slice(&["-exec", "touch"]);
    if let Some(stamp) = stamp {
        args.extend_from_slice(&["-t", stamp]);
    }
    args.extend_from_slice(&["{}", "+"]);
    run(dir, "find", &args);
}

#[test]
fn removes_superseded_units_and_never_the_current_one() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
    // With a build script, so build/ holds units too.
    std::fs::write(dir.join("build.rs"), "fn main() {}\n").unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/prune-build-artifacts.sh"),
        dir.join("scripts/prune.sh"),
    )
    .unwrap();

    manifest(dir, "0.1.0");
    build(dir);
    let old = rlibs(dir);
    assert_eq!(old.len(), 1, "{old:?}");

    // However old, the only unit of its kind is the current one.
    touch(dir, &[], Some("200001010000"));
    let out = run(dir, "sh", &["scripts/prune.sh"]);
    assert!(out.contains("No superseded"), "{out}");

    touch(dir, &[], None);
    std::fs::write(dir.join("marker"), "").unwrap();
    manifest(dir, "0.2.0");
    build(dir);
    assert_eq!(rlibs(dir).len(), 2);

    // Superseded but younger than the threshold: kept.
    run(dir, "sh", &["scripts/prune.sh"]);
    assert_eq!(rlibs(dir).len(), 2);

    // Both generations past the threshold, the first still the older one.
    touch(dir, &["!", "-newer", "marker"], Some("200001010000"));
    touch(dir, &["-newer", "marker"], Some("200101010000"));
    run(dir, "sh", &["scripts/prune.sh", "-n"]);
    assert_eq!(rlibs(dir).len(), 2, "a dry run removes nothing");

    // A cargo lock is held: nothing is touched. Cargo 1.98 holds .cargo-lock
    // shared and the other two exclusive; older releases only .cargo-lock.
    for (lock, mode) in [
        (".cargo-lock", "LOCK_SH"),
        (".cargo-build-lock", "LOCK_EX"),
        (".cargo-artifact-lock", "LOCK_EX"),
    ] {
        let hold = format!(
            "open(my $f, '>>', 'target/debug/{lock}') or die; flock($f, {mode}) or die; \
             exit(system('sh', 'scripts/prune.sh') == 0 ? 0 : 1)"
        );
        let locked = run(dir, "perl", &["-MFcntl=:flock", "-e", &hold]);
        assert!(locked.contains("holds its lock"), "{lock}: {locked}");
        assert_eq!(rlibs(dir).len(), 2, "{lock}");
    }

    let out = run(dir, "sh", &["scripts/prune.sh"]);
    assert!(out.contains("Reclaimed"), "{out}");
    let left = rlibs(dir);
    assert_eq!(left.len(), 1, "{out}\n{left:?}");
    assert_ne!(left, old, "the newer unit survives");

    // Cargo compares source mtimes with its own files: make every file under
    // target/ current again, all with ONE mtime copied from a single reference
    // file. Stamping them "now" one by one left a build-script output a few
    // microseconds newer than the library's fingerprint on CI's filesystem.
    // The sources are left alone: their newest mtime is part of the build
    // script's fingerprint.
    run(dir, "touch", &["target/.stamp"]);
    run(
        dir,
        "find",
        &["target", "-exec", "touch", "-r", "target/.stamp", "{}", "+"],
    );
    let rebuilt = build(dir);
    assert!(
        rebuilt.contains("Fresh pruned") && !rebuilt.contains("Compiling"),
        "pruning removed something current:\n{rebuilt}"
    );

    // What was removed is rebuilt when asked for again: its fingerprint went too.
    manifest(dir, "0.1.0");
    build(dir);
    assert_eq!(rlibs(dir).len(), 2);
}
