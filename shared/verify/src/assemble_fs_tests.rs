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

#[test]
fn a_manifest_below_a_captures_own_folder_is_a_raw_output() {
    let (root, cap) = store("deep");
    let raw = cap.join("raw");
    std::fs::create_dir_all(&raw).unwrap();
    std::fs::write(raw.join("c.txt"), b"c").unwrap();
    // A host's own sums, copied with the rest, and a historical one.
    std::fs::write(
        raw.join("SHA256SUMS"),
        format!("{}  c.txt\n", sha256_hex(b"c")),
    )
    .unwrap();
    std::fs::write(raw.join("x.before-1.sha256"), "").unwrap();
    let s = scan(&root);
    assert_eq!(s.state("r/cap", "raw/c.txt").listed, Listed::No);
    assert_eq!(
        s.problems("r/cap"),
        3,
        "c.txt and both raw sums are unlisted"
    );
    cleanup(&root);
}

#[test]
fn what_may_be_a_capture_but_cannot_be_read_is_counted() {
    let (root, cap) = store("unread");
    let base = root.parent().unwrap().to_path_buf();
    assert_eq!(scan(&root).unread(), 0);
    // A link to a file is a raw output that never verifies, not a hidden capture.
    std::os::unix::fs::symlink(cap.join("a.txt"), cap.join("to-file")).unwrap();
    assert_eq!(scan(&root).unread(), 0);
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("to-folder")).unwrap();
    assert_eq!(scan(&root).unread(), 1, "a link to a folder");
    std::os::unix::fs::symlink(base.join("nothing"), root.join("dangling")).unwrap();
    assert_eq!(scan(&root).unread(), 2, "and a link to nothing");
    let other = root.join("other");
    std::fs::create_dir_all(other.join("manifest.json")).unwrap();
    assert_eq!(
        scan(&root).unread(),
        3,
        "and a manifest.json that is a folder"
    );
    let third = root.join("third");
    std::fs::create_dir_all(&third).unwrap();
    std::os::unix::fs::symlink(cap.join("manifest.json"), third.join("manifest.json")).unwrap();
    let s = scan(&root);
    assert_eq!(s.unread(), 4, "and one that is a link");
    assert_eq!(s.captures().count(), 1);
    cleanup(&root);
}

/// A hidden folder is a capture not yet published: never read, so a sealed
/// copy beside its published twin is not counted twice, and counted when
/// it holds a `manifest.json` at any depth, so it is never lost silently.
#[test]
fn a_hidden_folder_is_unpublished_not_a_capture() {
    let (root, cap) = store("hidden");
    let copy = |to: &Path| {
        std::fs::create_dir_all(to).unwrap();
        for f in ["manifest.json", "a.txt", "SHA256SUMS"] {
            if cap.join(f).exists() {
                std::fs::copy(cap.join(f), to.join(f)).unwrap();
            }
        }
    };
    std::fs::create_dir_all(root.join(".empty.parcial")).unwrap();
    let s = scan(&root);
    assert_eq!(
        (s.captures().count(), s.unpublished()),
        (1, 0),
        "no manifest, nothing held"
    );
    copy(&root.join(".cap.parcial"));
    let s = scan(&root);
    assert_eq!(s.captures().count(), 1, "the sealed copy is not a capture");
    assert_eq!(s.unpublished(), 1);
    copy(&root.join(".deep").join("x").join("cap"));
    assert_eq!(scan(&root).unpublished(), 2, "a manifest at any depth");
    copy(&cap.join(".inner"));
    let s = scan(&root);
    assert_eq!(s.unpublished(), 3, "inside a capture too");
    assert!(
        s.problems("r/cap") > 0,
        "its files are still the capture's, unlisted"
    );
    assert_eq!(s.unread(), 0);
    // A link to a folder may hide a capture, hidden or not; a link to a
    // file is only a raw output.
    let linked = root.join(".linked");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(cap.join("a.txt"), linked.join("to-file")).unwrap();
    assert_eq!(scan(&root).unpublished(), 3, "a link to a file");
    std::os::unix::fs::symlink(&cap, linked.join("to-folder")).unwrap();
    assert_eq!(scan(&root).unpublished(), 4, "a link to a folder");
    cleanup(&root);
}

#[test]
fn a_manifest_json_swapped_for_a_link_after_the_scan_is_not_read() {
    let (root, cap) = store("swap");
    let s = scan(&root);
    assert_eq!(s.manifest("r/cap").unwrap(), b"{}");
    let decoy = root.parent().unwrap().join("decoy.json");
    std::fs::write(&decoy, b"{\"format\": \"other\"}").unwrap();
    std::fs::remove_file(cap.join("manifest.json")).unwrap();
    std::os::unix::fs::symlink(&decoy, cap.join("manifest.json")).unwrap();
    assert!(s.manifest("r/cap").is_err());
    assert!(s.manifest("r/no-such").is_err());
    cleanup(&root);
}

/// The fingerprint is stable while nothing moves, and changes with every
/// kind of move a copy in progress makes: a file growing, a file appearing,
/// one going away, a link put in place of a file.
#[test]
#[cfg(unix)]
fn a_fingerprint_changes_with_every_move_a_copy_makes() {
    use crate::assemble_fs::fingerprint;
    let (root, cap) = store("fingerprint");
    let roots = [root.clone()];
    let before = fingerprint(&roots).unwrap();
    assert_eq!(fingerprint(&roots).unwrap(), before, "nothing moved");
    let mut seen = vec![before];
    type Move<'a> = (&'a str, Box<dyn Fn() + 'a>);
    let moves: Vec<Move> = vec![
        (
            "grows",
            Box::new(|| std::fs::write(cap.join("a.txt"), b"a, and more").unwrap()),
        ),
        (
            "appears",
            Box::new(|| std::fs::write(cap.join("c.txt"), b"c").unwrap()),
        ),
        (
            "goes",
            Box::new(|| std::fs::remove_file(cap.join("b.txt")).unwrap()),
        ),
        (
            "becomes a link",
            Box::new(|| {
                std::fs::remove_file(cap.join("c.txt")).unwrap();
                std::os::unix::fs::symlink(cap.join("a.txt"), cap.join("c.txt")).unwrap();
            }),
        ),
    ];
    for (what, m) in moves {
        m();
        let now = fingerprint(&roots).unwrap();
        assert!(
            !seen.contains(&now),
            "{what}: the fingerprint did not change"
        );
        seen.push(now);
    }
    assert!(fingerprint(&[root.join("absent")]).is_err());
    cleanup(&root);
}
