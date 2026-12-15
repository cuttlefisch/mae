//! CI staleness gate (ADR-059 Phase E, as amended by its Amendment 1): fails if the
//! committed ADR digest (`assets/mae-adr.digest`) is not what a fresh build of `docs/adr`
//! gives, naming each ADR whose content differs and the command that fixes it.
//!
//! It builds the ADR KB twice, in two temporary directories, and also fails if the two
//! digests differ: the digest must be reproducible to be worth pinning.
//!
//! Until Amendment 1 this compared only five header fields and accepted any change to a
//! byte checksum nobody could reproduce; prose edits were deliberately not checked.
//!
//! Usage: `verify-adr-kb-sync`, from the workspace root.

use mae_kb::adr_digest::{build_store, content_manifest, manifest_diff, stale_report, DIGEST_FILE};
use std::path::{Path, PathBuf};

fn main() {
    let adr_dir = PathBuf::from("docs/adr");
    if !adr_dir.is_dir() {
        eprintln!("docs/adr/ not found: run from the workspace root.");
        std::process::exit(2);
    }
    let tmp = std::env::temp_dir().join(format!("mae-adr-verify-{}", std::process::id()));
    let result = check(&adr_dir, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    match result {
        Ok(n) => println!("{DIGEST_FILE} matches a fresh build of docs/adr ({n} ADR nodes)."),
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    }
}

fn check(adr_dir: &Path, tmp: &Path) -> Result<usize, String> {
    let first = manifest(adr_dir, &tmp.join("one/mae-adr.cozo"))?;
    let second = manifest(adr_dir, &tmp.join("two/mae-adr.cozo"))?;
    if first != second {
        let diff = manifest_diff(&first, &second);
        return Err(format!(
            "two builds of the ADR KB from the same ADRs differ, so the digest pins nothing:\n  {}",
            diff.join("\n  ")
        ));
    }
    let committed = std::fs::read_to_string(DIGEST_FILE)
        .map_err(|e| format!("{DIGEST_FILE}: {e}\nRun `make adr-kb` and commit {DIGEST_FILE}."))?;
    let diff = manifest_diff(&committed, &first);
    if !diff.is_empty() {
        return Err(stale_report(&diff));
    }
    Ok(first.lines().filter(|l| !l.starts_with('#')).count())
}

fn manifest(adr_dir: &Path, output: &Path) -> Result<String, String> {
    let store = build_store(adr_dir, output)?;
    let manifest = content_manifest(&store)?;
    drop(store);
    Ok(manifest)
}
