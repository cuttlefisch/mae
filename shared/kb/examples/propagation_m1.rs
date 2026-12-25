//! ADR-127 M1 over a directory of org notes: ingest it into an in-memory store
//! (the directory is only read) and print, one JSON object per line, what the
//! `kb_claim_hash`, `kb_impact` and `kb_suggestions` tools return. For a peer
//! that compares a reference implementation against the engine on copies of
//! real KBs; the output carries node ids and hashes, never titles or bodies.
//!
//! Usage:
//!
//! ```text
//! cargo run -p mae-kb --example propagation_m1 -- <org-dir> [--impact ID SPEC]...
//! ```
//!
//! - one `{"claim": {...}}` line per node, sorted by id: `kb_claim_hash`'s
//!   payload (both hashes, the kind, its claim keys and state key), or
//!   `{"claim_error": {"id", "error"}}` when it is refused;
//! - one `{"impact": {...}}` line per `--impact ID SPEC`, e.g.
//!   `--impact decision-loan-period "over rests-on depth 3"`;
//! - one `{"suggestions": {...}}` line, the queue as stored (empty for a fresh
//!   ingest: M1 writes no marks).

use mae_kb::federation::{import_org_dir_to_store, IngestMode};
use mae_kb::propagation::{claim_json, suggestions_json, ImpactQuery};
use mae_kb::KbStore as _;
use serde_json::json;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        eprintln!("usage: propagation_m1 <org-dir> [--impact ID SPEC]...");
        std::process::exit(2);
    };
    let store = mae_kb::CozoKbStore::open_mem().expect("an in-memory store");
    import_org_dir_to_store(std::path::Path::new(dir), &store, &IngestMode::Full).unwrap_or_else(
        |e| {
            eprintln!("propagation_m1: ingest of {dir} failed: {e}");
            std::process::exit(1);
        },
    );
    let mut ids = store.list_ids(None).expect("node ids");
    ids.sort();
    for id in &ids {
        let line = match mae_kb::claim::claim_hash_in(&store, id) {
            Ok(c) => json!({ "claim": claim_json(&c) }),
            Err(e) => json!({ "claim_error": { "id": id, "error": e.to_string() } }),
        };
        println!("{line}");
    }
    let mut rest = args[1..].iter();
    while let Some(a) = rest.next() {
        if a != "--impact" {
            eprintln!("propagation_m1: unknown argument {a:?}");
            std::process::exit(2);
        }
        let (Some(id), Some(spec)) = (rest.next(), rest.next()) else {
            eprintln!("propagation_m1: --impact takes ID and SPEC");
            std::process::exit(2);
        };
        let line = ImpactQuery::new(id, spec, None)
            .and_then(|q| q.run(&store).map(|w| q.to_json(&w)))
            .map(|v| json!({ "impact": v }))
            .unwrap_or_else(|e| json!({ "impact_error": { "id": id, "error": e } }));
        println!("{line}");
    }
    let q = suggestions_json(&store, None, None, None, |_| true).expect("the suggestion queue");
    println!("{}", json!({ "suggestions": q }));
}
