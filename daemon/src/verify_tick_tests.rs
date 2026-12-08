//! Which KB a periodic check may read, and when checks start (ADR-123 D11).

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use mae_daemon::doc_editors::Attribution;
use mae_daemon::doc_store::DocStore;
use mae_daemon::storage::SqliteBackend;
use mae_kb::federation::KbInstance;
use mae_kb::KbStore;
use mae_mcp::identity::Identity;
use mae_sync::kb::{Encryption, KbCollectionDoc};

fn instance(uuid: &str, collab_id: Option<&str>, policy: IngestPolicy) -> KbInstance {
    KbInstance {
        uuid: uuid.to_string(),
        name: format!("kb-{uuid}"),
        org_dir: PathBuf::new(),
        db_path: PathBuf::new(),
        primary: false,
        enabled: true,
        last_import: None,
        collab_id: collab_id.map(String::from),
        shared: collab_id.is_some(),
        remote_peers: Vec::new(),
        last_sync: None,
        ai_residency: Default::default(),
        project_root: None,
        project_key: None,
        kind: Default::default(),
        ingest_policy: policy,
        import_record: None,
        priority: 0,
        remote_hub: None,
    }
}

/// A collection `id` in `docs`, end-to-end encrypted or not.
async fn share(docs: &DocStore, id: &str, e2e: bool) {
    let owner = Identity::generate("owner").fingerprint();
    let mut coll = KbCollectionDoc::new_owned(id, &owner, "owner");
    if e2e {
        let _ = coll.set_encryption(Encryption::E2e);
    }
    docs.share_doc(
        &format!("kbc:{id}"),
        &coll.encode_state(),
        Attribution::Principal("seed"),
    )
    .await
    .unwrap();
}

/// Registered KBs: `open` (store, no collection), `attached` (org files are
/// its truth), `nostore`, `plain` (shared, not E2E), `sealed` (shared, E2E)
/// and `orphan` (shared, its collection absent).
async fn state(with_docs: bool) -> Arc<Mutex<DaemonState>> {
    let mut st = DaemonState::new();
    let truth = IngestPolicy::StoreIsTruth;
    for (uuid, collab, policy) in [
        ("open", None, truth),
        ("attached", None, IngestPolicy::FromOrgDir),
        ("nostore", None, truth),
        ("plain", Some("c-plain"), truth),
        ("sealed", Some("c-sealed"), truth),
        ("orphan", Some("c-orphan"), truth),
        ("nocollab", None, truth),
    ] {
        let mut inst = instance(uuid, collab, policy);
        // Marked shared, yet no collab id names its collection.
        inst.shared |= uuid == "nocollab";
        st.registry.instances.push(inst);
        if uuid != "nostore" {
            let s = CozoKbStore::open_mem().unwrap();
            st.instance_stores.insert(uuid.to_string(), Arc::new(s));
        }
    }
    if with_docs {
        let docs = Arc::new(DocStore::new(
            Arc::new(SqliteBackend::open_memory().unwrap()),
            500,
        ));
        share(&docs, "c-plain", false).await;
        share(&docs, "c-sealed", true).await;
        st.doc_store = Some(docs);
    }
    Arc::new(Mutex::new(st))
}

#[tokio::test]
async fn a_kb_is_read_only_when_its_content_is_readable() {
    let st = state(true).await;
    let read = |kb: &'static str| {
        let st = Arc::clone(&st);
        async move { kb_for(&st, kb).await.map(|(_, attached)| attached) }
    };
    assert_eq!(read("open").await, Ok(false));
    assert_eq!(read("kb-open").await, Ok(false), "by name");
    assert_eq!(read("attached").await, Ok(true));
    assert_eq!(read("plain").await, Ok(false));
    assert_eq!(read("c-plain").await, Ok(false), "by collab id");
    for (kb, why) in [
        ("absent", "no KB of that name"),
        ("nostore", "no open store"),
        ("sealed", "end-to-end encrypted"),
        ("c-sealed", "end-to-end encrypted"),
        ("orphan", "encryption could not be established"),
        ("nocollab", "its encryption is unknown"),
    ] {
        let e = read(kb).await.expect_err(kb);
        assert!(e.contains(why), "{kb}: {e}");
    }
    // Without the document store, a shared KB's encryption is unknown.
    let st = state(false).await;
    assert_eq!(kb_for(&st, "open").await.map(|r| r.1), Ok(false));
    let e = kb_for(&st, "plain").await.expect_err("unknown");
    assert!(e.contains("its encryption is unknown"), "{e}");
}

/// A run that panics does not leave its check marked running for good.
#[test]
fn a_check_is_not_left_running_by_a_panic() {
    let due = Arc::new(std::sync::Mutex::new(HashMap::new()));
    lock(&due).insert(
        "c".to_string(),
        Due {
            next: Instant::now(),
            running: true,
        },
    );
    let held = Arc::clone(&due);
    let r = std::panic::catch_unwind(move || {
        let _running = Running {
            due: held,
            name: "c".into(),
        };
        panic!("a run panics");
    });
    assert!(r.is_err());
    assert!(!lock(&due)["c"].running);
}

fn checker(dir: &std::path::Path, body: &str) -> PathBuf {
    let p = dir.join("checker");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// A check starts when the daemon starts, not again until its interval
/// has passed, and never twice at once: here the first run is still in its
/// checker when the check falls due again.
#[tokio::test]
async fn a_check_starts_when_due_and_never_twice_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let p = tmp.path().join(name);
        std::fs::write(&p, text).unwrap();
        p
    };
    let mapping = write(
        "m.json",
        r#"{"format":"maeverify-map/1","kinds":{"host":{"select":{"tag":"host"}}}}"#,
    );
    let catalogue = write(
        "c.json",
        r#"{"format":"maeverify-catalogue/1","max_closure_age":100,
          "requirements":[{"id":"none","formula":"(not (exists (h host) #t))"}]}"#,
    );
    let st = state(false).await;
    {
        let s = st.lock().await;
        let mut n = mae_kb::Node::new("h1", "h1", mae_kb::NodeKind::Note, "");
        n.tags = vec!["host".into()];
        s.instance_stores["open"].insert_node(&n).unwrap();
    }
    let settings = VerifySettings {
        // Answers after two seconds: long enough to fall due again meanwhile.
        lean_checker: Some(checker(
            tmp.path(),
            "sleep 2; while IFS= read -r l; do echo accept; done",
        )),
        lean_checker_sha256: None,
        lean_timeout_secs: Some(60),
        results_dir: Some(tmp.path().join("results")),
        check: vec![CheckSettings {
            name: "hosts".into(),
            kb: "open".into(),
            mapping,
            catalogue,
            level: None,
            interval_secs: 60,
            evidence: None,
        }],
    };
    assert_eq!(settings.issues(), Vec::<String>::new());
    let runner = VerifyRunner::new(settings, st);
    let t0 = Instant::now();
    let first = runner.tick_at(t0).await;
    assert_eq!(first.len(), 1);
    let later = t0 + Duration::from_secs(61);
    assert!(
        runner.tick_at(later).await.is_empty(),
        "started twice at once"
    );
    for h in first {
        h.await.unwrap();
    }
    let latest = tmp.path().join("results/hosts/latest.json");
    let run: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&latest).unwrap()).unwrap();
    assert_eq!(run["outcome"], "decided", "{run}");
    assert_eq!(run["gate"]["kernels"], serde_json::json!(["rust", "lean"]));
    // Not due before its interval has passed since it last started.
    assert!(runner
        .tick_at(t0 + Duration::from_secs(59))
        .await
        .is_empty());
    let again = runner.tick_at(later).await;
    assert_eq!(again.len(), 1);
    for h in again {
        h.await.unwrap();
    }
}
