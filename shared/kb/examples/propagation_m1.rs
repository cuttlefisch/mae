//! ADR-127 M1 over a directory of org notes: ingest it into an in-memory store
//! (the directory is only read) and print, one JSON object per line, what the
//! `kb_claim_hash`, `kb_impact` and `kb_suggestions` tools return. For a peer
//! that compares a reference implementation against the engine on copies of
//! real KBs; standard output carries node ids and hashes, never titles or
//! bodies.
//!
//! Usage:
//!
//! ```text
//! cargo run -p mae-kb --example propagation_m1 -- <org-dir> [--impact ID SPEC]...
//!     [--dump-inputs FILE]
//! ```
//!
//! - one `{"claim": {...}}` line per node, sorted by id: `kb_claim_hash`'s
//!   payload (both hashes, the kind, its claim keys and state key), or
//!   `{"claim_error": {"id", "error"}}` when it is refused;
//! - one `{"impact": {...}}` line per `--impact ID SPEC`, e.g.
//!   `--impact decision-loan-period "over rests-on depth 3"`;
//! - one `{"suggestions": {...}}` line, the queue as stored (empty for a fresh
//!   ingest: M1 writes no marks).
//!
//! `--dump-inputs FILE` also writes, to FILE only, one JSON line per node with
//! what was hashed: `{"id", "kind", "input"}`, `input` in the shape of the
//! claim-hash vectors' `input`, or `{"id", "error"}` for a refused node. A
//! node with a text whose links are all stored as written, because the whole
//! rewrite was refused, also has `"links_kept_as_written": [{"text",
//! "reason"}]`. FILE
//! holds the notes' titles and text: put it where the notes may be.

use mae_kb::federation::{import_org_dir_to_store, IngestMode};
use mae_kb::propagation::{
    claim_input_json, claim_json, create_dump_file, links_kept_as_written, suggestions_json,
    ImpactQuery,
};
use mae_kb::KbStore as _;
use serde_json::json;
use std::io::Write as _;
use std::path::Path;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let dump = args.iter().position(|a| a == "--dump-inputs").map(|i| {
        if i + 1 >= args.len() {
            eprintln!("propagation_m1: --dump-inputs takes FILE");
            std::process::exit(2);
        }
        let file = args.remove(i + 1);
        args.remove(i);
        file
    });
    let Some(dir) = args.first() else {
        eprintln!("usage: propagation_m1 <org-dir> [--impact ID SPEC]... [--dump-inputs FILE]");
        std::process::exit(2);
    };
    let store = mae_kb::CozoKbStore::open_mem().expect("an in-memory store");
    import_org_dir_to_store(Path::new(dir), &store, &IngestMode::Full).unwrap_or_else(|e| {
        eprintln!("propagation_m1: ingest of {dir} failed: {e}");
        std::process::exit(1);
    });
    let mut ids = store.list_ids(None).expect("node ids");
    ids.sort();
    let mut dump = dump.map(|f| {
        let file = create_dump_file(Path::new(dir), Path::new(&f)).unwrap_or_else(|e| {
            eprintln!("propagation_m1: cannot write {f}: {e}");
            std::process::exit(1);
        });
        std::io::BufWriter::new(file)
    });
    for id in &ids {
        let claim = mae_kb::claim::claim_hash_in(&store, id);
        if let Some(out) = dump.as_mut() {
            let line = match &claim {
                Ok(c) => {
                    let node = store.get_node(id).expect("read").expect("a listed node");
                    let mut line =
                        json!({ "id": id, "kind": c.kind, "input": claim_input_json(&node, c) });
                    let kept: Vec<_> = links_kept_as_written(&node)
                        .into_iter()
                        .map(|(text, reason)| json!({"text": text, "reason": reason}))
                        .collect();
                    if !kept.is_empty() {
                        line["links_kept_as_written"] = json!(kept);
                    }
                    line
                }
                Err(e) => json!({ "id": id, "error": e.to_string() }),
            };
            writeln!(out, "{line}").expect("write --dump-inputs");
        }
        let line = match claim {
            Ok(c) => json!({ "claim": claim_json(&c) }),
            Err(e) => json!({ "claim_error": { "id": id, "error": e.to_string() } }),
        };
        println!("{line}");
    }
    if let Some(mut out) = dump {
        out.flush().expect("write --dump-inputs");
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
            .and_then(|q| q.run(&store).and_then(|w| q.to_json(&store, &w)))
            .map(|v| json!({ "impact": v }))
            .unwrap_or_else(|e| json!({ "impact_error": { "id": id, "error": e } }));
        println!("{line}");
    }
    let q = suggestions_json(&store, None, None, None, |_| true).expect("the suggestion queue");
    println!("{}", json!({ "suggestions": q }));
}
