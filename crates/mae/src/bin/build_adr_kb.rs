//! Build-time tool: generate a pre-built CozoDB ADR-as-KB-node KB file (ADR-059 Phase C).
//!
//! Companion to `build-manual-kb`/`build-practices-kb` — same pipeline shape (fresh store,
//! seed type system, insert nodes, checksum), sourced from `docs/adr/*.md` instead of
//! hand-curated `.org` content, via `mae_kb::adr_parse`/`mae_kb::adr_kb`.
//!
//! **Not** a `kb_build::ingest_org_dir` user (ADR-076 D3): the ADR corpus is `.md`, not
//! `.org`, requires cross-reference/cycle validation (`validate_corpus`) that has no
//! equivalent in the org-ingestion loop, and derives node bodies from a raw per-file scan
//! rather than `org::parse_org_multi_result`. Forcing this into `ingest_org_dir`'s shape
//! would mean bad-fit special-casing inside a supposedly-generic function — this binary
//! shares only the generic fresh-store-open + checksum/sidecar plumbing with its siblings
//! and keeps its own bespoke corpus discovery/validation/node-generation.
//!
//! **Always writes to a fresh, standalone output file** (removed and recreated on every
//! run, same as the sibling build tools) — this build-time tool never attaches to, or
//! writes into, an already-registered/live KB instance, so it structurally cannot race a
//! live collaborative session over the same store (the failure class named in ADR-059's
//! Context section, from real Obsidian generator/sync-race reports). Every node write goes
//! through `KbStore::insert_node` — the same write path any other programmatic KB write
//! uses, never a raw file/DB write — so `update_links_for_node` (ADR-030) runs exactly as
//! it would for any other node, and the reciprocal-link property `mae_kb::adr_kb`'s own
//! tests already verify holds structurally, not by any special-casing here.
//!
//! Usage:
//!   cargo run --bin build-adr-kb -- [output_path]
//!
//! Defaults to `assets/mae-adr.cozo` if no output path is given. Also writes the store's
//! content digest beside it (`mae-adr.digest`), which is what the repository pins: the
//! store's bytes are not reproducible, its content is (`mae_kb::adr_digest`, ADR-059
//! Amendment 1).

use mae_kb::adr_digest::{build_store, content_manifest};
use std::path::PathBuf;

fn main() {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "assets/mae-adr.cozo".into());
    let output_path = PathBuf::from(&output);
    let adr_dir = PathBuf::from("docs/adr");
    if !adr_dir.is_dir() {
        eprintln!("docs/adr/ not found: run from the workspace root.");
        std::process::exit(2);
    }
    eprintln!("Building ADR KB...");
    let store = build_store(&adr_dir, &output_path).unwrap_or_else(|e| {
        eprintln!("build-adr-kb: {e}");
        std::process::exit(1);
    });
    let manifest = content_manifest(&store).unwrap_or_else(|e| {
        eprintln!("build-adr-kb: {e}");
        std::process::exit(1);
    });
    drop(store);
    let digest_path = output_path.with_extension("digest");
    std::fs::write(&digest_path, &manifest).unwrap_or_else(|e| {
        eprintln!("build-adr-kb: {}: {e}", digest_path.display());
        std::process::exit(1);
    });
    eprintln!("Done.");
    eprintln!("  Output: {}", output_path.display());
    eprintln!(
        "  Digest: {} ({} ADR nodes)",
        digest_path.display(),
        manifest.lines().filter(|l| !l.starts_with('#')).count()
    );
}
