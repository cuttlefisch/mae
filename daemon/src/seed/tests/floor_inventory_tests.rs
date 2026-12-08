//! The inventory estate (`shared/kb/tests/fixtures/floor-inventory`) is the
//! form a map KB's seed is generated from, so it must seed as committed: every
//! file through the real planner and `apply`, then `kb/query.floor_model` on
//! the seeded KB is mae-kb's golden. The daemon's other floor-model tests put
//! the nodes in through mae-kb's ingest, which split a multi-heading file into
//! nodes that `org-literal-v1` (one file, one node) refuses.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mae_mcp::identity::Identity;
use serde_json::{json, Value};

use super::apply_tests::{memory_store, target, T};
use super::git_tests::Repo;
use crate::kb_query::{self, KbQueryLimits};
use crate::seed::*;

/// The estate's declared `:KB_ID:`.
const INVENTORY: &str = "1a7e0000-0000-4000-8000-000000000001";

fn estate() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../shared/kb/tests/fixtures/floor-inventory")
}

/// Every file under `dir`, at any depth, as `(path relative to root, text)`.
fn files(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files(root, &p, out);
        } else {
            let rel = p.strip_prefix(root).unwrap().to_str().unwrap().to_string();
            out.push((rel, std::fs::read_to_string(&p).unwrap()));
        }
    }
}

/// The map seeds with no refusal and nothing non-canonical, one node per
/// file, and the seeded KB's floor model is the golden in every field the
/// golden carries. Kills: a fixture file the seed would refuse or rewrite,
/// and any field a seeded node carries differently from the ingest's.
#[tokio::test]
async fn the_inventory_estate_seeds_as_committed_and_serves_its_golden() {
    let map = estate().join("map");
    let mut all = Vec::new();
    files(&map, &map, &mut all);
    let r = Repo::new();
    for (path, text) in &all {
        r.write(path, text);
    }
    r.commit(T);
    r.git(&["tag", "v1"]);

    let plan = r.plan("v1");
    assert!(plan.refusals.is_empty(), "{:#?}", plan.refusals);
    assert_eq!(plan.nodes.len(), all.len(), "one node per file");
    let hash = plan.plan_hash().expect("a plan with no refusal has a hash");
    let owner = Arc::new(Identity::generate("daemon"));
    let store = memory_store();
    let at = ApplyTarget {
        kb_id: INVENTORY,
        ..target(&owner, &hash)
    };
    let out = apply(&store, &plan, &at).await.unwrap();
    assert!(matches!(out, ApplyOutcome::Applied { .. }), "{out:?}");
    store.set_signer(Arc::clone(&owner));

    let got = kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": INVENTORY}),
        &store,
        crate::collab_handler::Caller::keyed(Some(&owner.fingerprint())),
        KbQueryLimits::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("floor_model: {e:?}"));
    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(estate().join("expected/floor_model.json")).unwrap(),
    )
    .unwrap();
    for k in [
        "nodes",
        "ports",
        "port_links",
        "port_conflicts",
        "members",
        "modules",
        "sources",
        "panels",
        "address_conflicts",
        "inventory_errors",
    ] {
        assert!(!golden[k].is_null(), "{k}: the golden has it");
        assert_eq!(got[k], golden[k], "{k}");
    }
}
