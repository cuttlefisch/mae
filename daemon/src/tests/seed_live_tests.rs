//! G1.1a: `kb seed --update` against a running daemon, through the operator
//! socket, on a synthetic repository in a temp dir. The daemon's store is
//! the one the command would otherwise open, held as the daemon holds it.

use std::path::Path;
use std::sync::Arc;

use super::isolated;
use super::seed_store_access_tests::{git, PAGE, PAGE_V2};
use mae_daemon::collab_handler::Caller;
use mae_daemon::doc_store::DocStore;

const NODE: &str = "0b000000-0000-4000-8000-000000000001";

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn hash_of(repo: &Path, rev: &str) -> String {
    let opts = crate::seed_cli::plan_options_for_test(repo, rev);
    mae_daemon::seed::plan(&opts).unwrap().plan_hash().unwrap()
}

/// The node's title as the store holds it now.
async fn title(store: &DocStore) -> String {
    let name = mae_sync::kb_node_doc_name("k", NODE);
    let state = store.encode_state(&name).await.unwrap();
    mae_sync::kb::KbNodeDoc::from_bytes(&state).unwrap().title()
}

async fn capabilities(store: &DocStore, owner: &str) -> serde_json::Value {
    mae_daemon::kb_query::dispatch(
        "kb/query.capabilities",
        &serde_json::json!({"kb_id": "k"}),
        store,
        Caller::keyed(Some(owner)),
        Default::default(),
    )
    .await
    .unwrap()
}

/// A daemon serving the store under `config`, with its operator socket. The
/// store is held as an operator command holds it (its own lock, kept until
/// dropped), not through `init_doc_store`, whose lock is process-wide: a
/// second test calling it would take that lock from the first.
async fn running_daemon(
    config: &crate::config::DaemonConfig,
    identity: Arc<mae_mcp::identity::Identity>,
) -> (
    crate::seed_apply_cli::OfflineStore,
    tokio::task::JoinHandle<()>,
) {
    let held = crate::seed_apply_cli::open_exclusive(config).unwrap();
    held.doc_store.set_signer(identity);
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let listener = mae_daemon::operator_socket::bind(&path).await.unwrap();
    let runner = crate::seed_live::live_runner(config.clone());
    let server = tokio::spawn(mae_daemon::operator_socket::serve(
        listener,
        Arc::clone(&held.doc_store),
        Default::default(),
        Some(runner),
    ));
    (held, server)
}

/// The refresh of a mirror while the daemon runs: refused while the KB is
/// writable, a dry run that writes nothing, then, read-only, the update
/// itself, which the next read and `capabilities.seed` show; a first seed
/// still refuses while the daemon runs. Kills: the read-only precondition
/// skipped, the update run offline (the store is held), `seed` never set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_daemon_refreshes_a_read_only_mirror() {
    let tmp = tempfile::tempdir().unwrap();
    let config = isolated(tmp.path());
    let id_dir = config.collab.auth.identity_dir().unwrap();
    let identity = mae_mcp::identity::Identity::load_or_generate(&id_dir, "daemon").unwrap();
    let owner = identity.fingerprint();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join("p")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("p/page.org"), PAGE).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "c"]);
    git(&repo, &["tag", "v1"]);
    let r = repo.to_str().unwrap().to_string();
    let v1 = hash_of(&repo, "v1");
    let seed_v1 = args(&[
        "seed",
        "--git",
        &r,
        "--rev",
        "v1",
        "--kb-id",
        "k",
        "--plan-hash",
        &v1,
    ]);
    assert_eq!(crate::seed_cli::run_kb(&config, &seed_v1).await, 0);

    let (held, server) = running_daemon(&config, Arc::new(identity)).await;
    let store = &held.doc_store;
    let before = capabilities(store, &owner).await;
    assert_eq!(before["seed"]["plan_hash"], v1.as_str(), "{before}");
    assert_eq!(before["seed"]["rev"], "v1");
    std::fs::write(repo.join("p/page.org"), PAGE_V2).unwrap();
    git(&repo, &["commit", "-q", "-am", "v2"]);
    git(&repo, &["tag", "v2"]);
    let v2 = hash_of(&repo, "v2");
    let update = |extra: &[&str]| {
        let mut a = args(&[
            "seed", "--update", "--git", &r, "--rev", "v2", "--kb-id", "k",
        ]);
        a.extend(args(extra));
        a
    };
    let reviewed = update(&["--plan-hash", &v2]);

    assert_eq!(
        crate::seed_cli::run_kb(&config, &reviewed).await,
        1,
        "writable"
    );
    assert_eq!(
        crate::seed_cli::run_kb(&config, &update(&["--dry-run"])).await,
        0
    );
    assert_eq!(title(store).await, "Page", "neither wrote");

    let none = args(&["set-writers", "--kb-id", "k", "--none"]);
    assert_eq!(crate::seed_cli::run_kb(&config, &none).await, 0);
    assert_eq!(crate::seed_cli::run_kb(&config, &reviewed).await, 0);
    assert_eq!(title(store).await, "Page, revised");
    let after = capabilities(store, &owner).await;
    let commit = git(&repo, &["rev-parse", "v2^{commit}"]);
    assert_eq!(after["seed"]["plan_hash"], v2.as_str(), "{after}");
    assert_eq!(after["seed"]["rev"], "v2");
    assert_eq!(after["seed"]["commit"], commit.as_str());
    assert!(after["seed"]["applied_at"].is_string(), "{after}");
    assert_eq!(after["read_only"], true);
    seeded_fixture(&after);
    assert_eq!(
        crate::seed_cli::run_kb(&config, &reviewed).await,
        0,
        "again: nothing to do"
    );

    let first = args(&[
        "seed",
        "--git",
        &r,
        "--rev",
        "v1",
        "--kb-id",
        "k2",
        "--plan-hash",
        &v1,
    ]);
    assert_eq!(
        crate::seed_cli::run_kb(&config, &first).await,
        1,
        "a first seed, live"
    );
    server.abort();
}

/// `kb/query.capabilities` of a seeded, read-only KB, as mae-web builds
/// against it. Everything in it is deterministic (git's dates are fixed)
/// but `applied_at`, which must be RFC 3339 and is then taken from the
/// fixture.
fn seeded_fixture(caps: &serde_json::Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../docs/verification/fixtures/kb-seed/capabilities_seeded.json");
    let mut answer = caps.clone();
    let at = answer["seed"]["applied_at"].as_str().unwrap().to_string();
    let shape: String = at
        .chars()
        .map(|c| if c.is_ascii_digit() { '9' } else { c })
        .collect();
    assert_eq!(shape, "9999-99-99T99:99:99Z", "RFC 3339 UTC: {at}");
    let doc = |answer: &serde_json::Value| {
        serde_json::json!({
            "description": "kb/query.capabilities for a KB a seed made and the operator made \
                read-only. `seed` changes when an apply or `kb seed --update` finishes: \
                `plan_hash` is the plan the operator reviewed, `rev` the revision as they \
                named it, `commit` what it resolved to, `applied_at` when the seed finished \
                (RFC 3339 UTC). It is null for a KB no seed made.",
            "capabilities": answer,
        })
    };
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(&doc(&answer)).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    answer["seed"]["applied_at"] = want["capabilities"]["seed"]["applied_at"].clone();
    assert_eq!(
        doc(&answer),
        want,
        "regenerate {} with MAE_BLESS_FIXTURES=1",
        path.display()
    );
}
