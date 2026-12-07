//! A store on disk: which files are manifests, what keeps a capture from
//! being clean, and the roots a store may have.

use std::path::{Path, PathBuf};

use crate::assemble::{sha256_hex, Actual, Files, Listed};
use crate::assemble_fs::Store;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mae-verify-fs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A root `r` holding capture `cap` with files `a.txt` and `b.txt`, all
/// three (with its manifest.json) listed by a `SHA256SUMS` at the root.
fn store(name: &str) -> (PathBuf, PathBuf) {
    let root = dir(name).join("r");
    let cap = root.join("cap");
    std::fs::create_dir_all(&cap).unwrap();
    let mut sums = String::new();
    for (f, b) in [
        ("manifest.json", &b"{}"[..]),
        ("a.txt", b"a"),
        ("b.txt", b"b"),
    ] {
        std::fs::write(cap.join(f), b).unwrap();
        sums.push_str(&format!("{}  cap/{f}\n", sha256_hex(b)));
    }
    std::fs::write(root.join("SHA256SUMS"), sums).unwrap();
    (root, cap)
}

fn scan(root: &Path) -> Store {
    Store::scan(&[root.to_path_buf()]).unwrap()
}

fn cleanup(root: &Path) {
    std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn inside_a_capture_only_sha256sums_is_a_manifest() {
    let (root, cap) = store("names");
    std::fs::write(cap.join("c.txt"), b"c").unwrap();
    let line = format!("{}  c.txt\n", sha256_hex(b"c"));
    // A raw output named like a manifest vouches for nothing.
    std::fs::write(cap.join("output.sha256"), &line).unwrap();
    let s = scan(&root);
    assert_eq!(s.state("r/cap", "c.txt").listed, Listed::No);
    assert_eq!(
        s.problems("r/cap"),
        2,
        "c.txt and output.sha256 are unlisted"
    );
    // Named exactly SHA256SUMS, it is one.
    std::fs::remove_file(cap.join("output.sha256")).unwrap();
    std::fs::write(cap.join("SHA256SUMS"), &line).unwrap();
    let s = scan(&root);
    assert_eq!(
        s.state("r/cap", "c.txt").listed,
        Listed::Once(sha256_hex(b"c"))
    );
    assert_eq!(s.problems("r/cap"), 0);
    // Outside every capture, *.sha256 is one too.
    std::fs::remove_file(cap.join("SHA256SUMS")).unwrap();
    std::fs::write(
        root.join("more.sha256"),
        format!("{}  cap/c.txt\n", sha256_hex(b"c")),
    )
    .unwrap();
    let s = scan(&root);
    assert_eq!(
        s.state("r/cap", "c.txt").listed,
        Listed::Once(sha256_hex(b"c"))
    );
    // A historical manifest is never read.
    std::fs::remove_file(root.join("more.sha256")).unwrap();
    std::fs::write(
        root.join("SHA256SUMS.before-redaction"),
        format!("{}  cap/c.txt\n", sha256_hex(b"c")),
    )
    .unwrap();
    assert_eq!(scan(&root).state("r/cap", "c.txt").listed, Listed::No);
    cleanup(&root);
}

#[test]
fn every_listed_file_that_does_not_verify_keeps_a_capture_unclean() {
    let (root, cap) = store("listed");
    assert_eq!(scan(&root).problems("r/cap"), 0);
    std::fs::write(cap.join("a.txt"), b"changed").unwrap();
    assert_eq!(scan(&root).problems("r/cap"), 1, "changed");
    std::fs::remove_file(cap.join("b.txt")).unwrap();
    assert_eq!(scan(&root).problems("r/cap"), 2, "and missing");
    std::fs::write(cap.join("b.txt"), b"b").unwrap();
    std::fs::write(
        cap.join("SHA256SUMS"),
        format!("{}  b.txt\n", sha256_hex(b"other")),
    )
    .unwrap();
    assert_eq!(
        scan(&root).problems("r/cap"),
        2,
        "changed, and b.txt in conflict"
    );
    cleanup(&root);
}

#[test]
fn roots_inside_one_another_are_refused() {
    let (root, cap) = store("roots");
    let other = root.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(Store::scan(&[root.clone(), other.clone()]).is_ok());
    for roots in [
        vec![root.clone(), cap.clone()],
        vec![cap.clone(), root.clone()],
        vec![root.clone(), root.join(".")],
    ] {
        assert!(Store::scan(&roots).is_err(), "{roots:?}");
    }
    // The same folder under another path is the same root.
    let via = root.parent().unwrap().join("via");
    std::fs::create_dir_all(&via).unwrap();
    let err = Store::scan(&[root.clone(), via.join("..").join("r").join("cap")]).unwrap_err();
    assert!(err.contains("another root"), "{err}");
    // A root that is a link is no folder of the store's.
    let link = root.parent().unwrap().join("link");
    std::os::unix::fs::symlink(&other, &link).unwrap();
    assert!(Store::scan(&[root.clone(), link]).is_err());
    cleanup(&root);
}

#[test]
fn a_file_in_a_nested_capture_is_not_the_outer_captures() {
    let (root, cap) = store("nested");
    let inner = cap.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("manifest.json"), b"{}").unwrap();
    std::fs::write(inner.join("x.txt"), b"x").unwrap();
    std::fs::write(
        inner.join("SHA256SUMS"),
        format!(
            "{}  manifest.json\n{}  x.txt\n",
            sha256_hex(b"{}"),
            sha256_hex(b"x")
        ),
    )
    .unwrap();
    let s = scan(&root);
    let st = s.state("r/cap", "inner/x.txt");
    assert_eq!(st.listed, Listed::Once(sha256_hex(b"x")));
    assert_eq!(st.actual, Actual::InOtherCapture);
    assert_eq!(
        s.state("r/cap/inner", "x.txt").actual,
        Actual::Sha256(sha256_hex(b"x"))
    );
    // Neither capture counts the other's files.
    assert_eq!((s.problems("r/cap"), s.problems("r/cap/inner")), (0, 0));
    cleanup(&root);
}
