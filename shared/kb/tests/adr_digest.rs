//! The committed ADR digest is what a fresh build of `docs/adr` gives, and
//! two builds give the same one (ADR-059 Amendment 1). An ADR edited without
//! `make adr-kb` fails here, naming the ADR.

use mae_kb::adr_digest::{build_store, content_manifest, manifest_diff, stale_report, DIGEST_FILE};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn manifest(adr_dir: &Path, output: &Path) -> String {
    let store = build_store(adr_dir, output).unwrap();
    let manifest = content_manifest(&store).unwrap();
    drop(store);
    manifest
}

#[test]
fn the_committed_adr_digest_matches_a_fresh_build() {
    let adr = root().join("docs/adr");
    let d = tempfile::tempdir().unwrap();
    let first = manifest(&adr, &d.path().join("one/mae-adr.cozo"));
    // Another build, elsewhere: each stamps its own UUIDs and times.
    let second = manifest(&adr, &d.path().join("two/nested/mae-adr.cozo"));
    assert_eq!(first, second, "two builds from the same ADRs differ");
    assert!(first.lines().count() > 100, "{first}");

    let committed = std::fs::read_to_string(root().join(DIGEST_FILE)).unwrap();
    let diff = manifest_diff(&committed, &first);
    assert!(diff.is_empty(), "{}", stale_report(&diff));
}
