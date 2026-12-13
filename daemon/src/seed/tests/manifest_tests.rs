//! G1.5: `--attachments-manifest`, the publication's registry of downloads.
//! Each linked file it registers is checked in the plan, before anything is
//! stored: the sha256 of its bytes is the registered one, it is no image, and
//! it is stored byte for byte. The manifest is refused whole when malformed,
//! and its own sha256 is in `plan_hash`.

use std::path::{Path, PathBuf};

use mae_mcp::identity::Identity;
use serde_json::json;

use super::apply_tests::{target, KB};
use super::attach_tests::{attach_from, fixture, plain_png, repo_of, store_with_blobs};
use super::git_tests::Repo;
use super::plan_opts;
use crate::blob_store::tests::{hostile_jpeg, minimal_pdf};
use crate::blob_store::MediaType;
use crate::seed::attach::Outcome;
use crate::seed::plan::{manifest_problem, sha256_hex};
use crate::seed::*;

/// A registry in the publication's own shape, with an extra key per entry
/// (the generator may add one, and it is ignored).
fn registry(files: &[(&str, &str)]) -> Vec<u8> {
    let files: Vec<_> = files
        .iter()
        .map(|(f, sha)| json!({"file": f, "sha256": sha, "title": "ignored"}))
        .collect();
    serde_json::to_vec_pretty(&json!({"schema": 1, "files": files})).unwrap()
}

fn write_manifest(dir: &Path, bytes: &[u8]) -> PathBuf {
    let p = dir.join("registry.json");
    std::fs::write(&p, bytes).unwrap();
    p
}

fn plan_with(r: &Repo, manifest: &Path) -> Result<SeedPlan, SeedError> {
    plan(&PlanOptions {
        attachments_manifest: Some(manifest.to_path_buf()),
        ..plan_opts(r.path(), "v1")
    })
}

fn kinds(plan: &SeedPlan) -> Vec<(String, &'static str)> {
    plan.refusals
        .iter()
        .map(|r| (r.path.clone(), r.kind.as_str()))
        .collect()
}

/// A PDF the manifest registers with its own sha256 plans, applies and is
/// stored exactly as it is in the commit. An entry no page links is listed,
/// not refused. The manifest's sha256 is in `plan_hash`, and a plan without
/// one keeps the hash it always had. Kills: the manifest left out of
/// `plan_hash` (`manifest-not-in-plan-hash`), an unused entry refused.
#[tokio::test]
async fn a_registered_download_is_stored_byte_for_byte() {
    let (pages, files) = fixture(&plain_png(3));
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let pdf = sha256_hex(&minimal_pdf());
    let unused = sha256_hex(b"registered before its page");
    let m = write_manifest(
        dir.path(),
        &registry(&[("spec.pdf", &pdf), ("later.pdf", &unused)]),
    );
    let checked = plan_with(&r, &m).unwrap();
    assert!(checked.ok(), "{:?}", checked.refusals);
    assert_eq!(checked.manifest_unused, ["later.pdf"]);
    let spec = checked
        .unique_attachments()
        .into_iter()
        .find(|a| a.name == "spec.pdf")
        .unwrap();
    assert_eq!(spec.sha256, pdf);

    let report = render_json(&checked, &[]);
    let listed = &report["attachments_manifest"];
    assert_eq!(listed["sha256"], sha256_hex(&std::fs::read(&m).unwrap()));
    assert_eq!(listed["unused"], json!(["later.pdf"]));
    assert_eq!(
        render_json(&r.plan("v1"), &[])["attachments_manifest"],
        json!(null)
    );

    let bare = r.plan("v1");
    assert_ne!(
        checked.plan_hash(),
        bare.plan_hash(),
        "the manifest is unbound"
    );
    let mut same_plan = checked.clone();
    same_plan.attachments_manifest = None;
    assert_eq!(
        same_plan.plan_hash(),
        bare.plan_hash(),
        "absent, the hash moved"
    );

    let (store, _blobs) = store_with_blobs();
    let owner = Identity::generate("daemon");
    let hash = checked.plan_hash().unwrap();
    let mut t = target(&owner, &hash);
    t.attach = Some(attach_from(&r, &checked));
    let out = apply(&store, &checked, &t).await.unwrap();
    assert!(matches!(out, ApplyOutcome::Applied { .. }), "{out:?}");
    let blobs = store.blob_store().unwrap();
    assert_eq!(
        std::fs::read(blobs.blob_path(KB, &pdf)).unwrap(),
        minimal_pdf()
    );
}

/// A plan reviewed with one manifest is applied with that manifest only: the
/// same commit planned without it, or with another manifest that registers
/// the same files, has another hash, and applying it under the reviewed hash
/// is refused. Kills: `manifest-not-in-plan-hash`.
#[tokio::test]
async fn a_plan_reviewed_with_a_manifest_applies_with_that_manifest_only() {
    let (pages, files) = fixture(&plain_png(4));
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let pdf = sha256_hex(&minimal_pdf());
    let reviewed = plan_with(
        &r,
        &write_manifest(dir.path(), &registry(&[("spec.pdf", &pdf)])),
    )
    .unwrap()
    .plan_hash()
    .unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let mut reformatted = registry(&[("spec.pdf", &pdf)]);
    reformatted.push(b'\n');
    let other = plan_with(&r, &write_manifest(other_dir.path(), &reformatted)).unwrap();
    assert_ne!(other.plan_hash().unwrap(), reviewed);

    let (store, _blobs) = store_with_blobs();
    let owner = Identity::generate("daemon");
    for unreviewed in [r.plan("v1"), other] {
        let mut t = target(&owner, &reviewed);
        t.attach = Some(attach_from(&r, &unreviewed));
        let refused = apply(&store, &unreviewed, &t).await.unwrap_err();
        assert_eq!(
            refused.kind,
            ApplyRefusalKind::PlanHashMismatch,
            "{refused:?}"
        );
    }
    assert!(store.blob_store().unwrap().list_all().unwrap().is_empty());
}

/// A registered file whose bytes are not the registered ones is refused at
/// the page that links it, naming both hashes, and the plan has no hash, so
/// nothing can be stored. Kills: the hash never compared
/// (`mismatch-accepted`).
#[test]
fn a_registered_file_with_other_bytes_is_refused() {
    let (pages, files) = fixture(&plain_png(5));
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let wrong = sha256_hex(b"another revision of the spec");
    let plan = plan_with(
        &r,
        &write_manifest(dir.path(), &registry(&[("spec.pdf", &wrong)])),
    )
    .unwrap();
    assert_eq!(
        kinds(&plan),
        [("notes/one.org".to_string(), "attachment_manifest_mismatch")]
    );
    let detail = &plan.refusals[0].detail;
    assert!(
        detail.contains(&wrong) && detail.contains(&sha256_hex(&minimal_pdf())),
        "{detail}"
    );
    assert_eq!(plan.plan_hash(), None);
}

/// An image the manifest registers is refused, even with its exact sha256:
/// it is never stored as it arrived, and storing it unsanitised is what the
/// refusal prevents. Both pages linking `diagram.png` are refused, as is the
/// JPEG whose metadata processing would strip. Kills: images let through
/// (`image-accepted`).
#[test]
fn a_registered_image_is_refused_not_stored_unsanitised() {
    let png = plain_png(6);
    let (pages, files) = fixture(&png);
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let m = registry(&[
        ("diagram.png", &sha256_hex(&png)),
        ("photo.jpg", &sha256_hex(&hostile_jpeg(6))),
    ]);
    let plan = plan_with(&r, &write_manifest(dir.path(), &m)).unwrap();
    let mut got = kinds(&plan);
    got.dedup();
    assert_eq!(
        got,
        [
            ("notes/one.org".to_string(), "attachment_manifest_image"),
            ("notes/two.org".to_string(), "attachment_manifest_image"),
        ]
    );
    assert_eq!(plan.refusals.len(), 3, "{:?}", plan.refusals);
    assert!(plan.refusals.iter().any(|r| r.detail.contains("photo.jpg")));
}

/// The last check: a registered file processing would change is refused even
/// when its own bytes match, so "stored byte for byte" does not rest on
/// processing never changing. Kills: `stored-bytes-unchecked`.
#[test]
fn a_registered_file_processing_would_change_is_refused() {
    let registered = sha256_hex(b"the registered bytes");
    let original = (registered.clone(), MediaType::Pdf);
    let changed: Outcome = Ok((sha256_hex(b"other"), 5, "application/pdf".into()));
    let p = manifest_problem(&registered, &original, &changed).unwrap();
    assert_eq!(p.kind, ProblemKind::AttachmentManifestMismatch);
    let same: Outcome = Ok((registered.clone(), 20, "application/pdf".into()));
    assert!(manifest_problem(&registered, &original, &same).is_none());
}

/// A manifest is refused whole for any defect, and a plan given one fails
/// rather than check nothing. Extra keys are ignored and a subfolder is a
/// plain path.
#[test]
fn a_malformed_manifest_is_refused_whole() {
    let sha = sha256_hex(b"x");
    let ok = |v: serde_json::Value| AttachmentsManifest::parse(&serde_json::to_vec(&v).unwrap());
    let entry = |f: &str, s: &str| json!({"schema": 1, "files": [{"file": f, "sha256": s}]});
    assert!(ok(entry("sub/a.pdf", &sha)).is_ok());
    assert!(AttachmentsManifest::parse(&registry(&[("a.pdf", &sha)])).is_ok());
    let refused = [
        json!({"schema": 2, "files": [{"file": "a.pdf", "sha256": sha}]}),
        json!({"files": [{"file": "a.pdf", "sha256": sha}]}),
        json!({"schema": 1, "files": []}),
        json!({"schema": 1, "files": [{"file": "a.pdf"}]}),
        json!({"schema": 1, "files": [{"file": 7, "sha256": sha}]}),
        json!({"schema": 1, "files": [{"file": "a.pdf", "sha256": sha}, {"file": "a.pdf", "sha256": sha}]}),
        json!({"a.pdf": sha}),
        entry("a.pdf", &sha.to_uppercase()),
        entry("a.pdf", &sha[1..]),
        entry("../a.pdf", &sha),
        entry("/a.pdf", &sha),
        entry("sub//a.pdf", &sha),
        entry("", &sha),
    ];
    for v in refused {
        assert!(ok(v.clone()).is_err(), "accepted {v}");
    }
    assert!(AttachmentsManifest::parse(b"{not json").is_err());

    let (pages, files) = fixture(&plain_png(8));
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let bad = write_manifest(dir.path(), br#"{"schema": 9, "files": []}"#);
    let e = plan_with(&r, &bad).unwrap_err();
    assert!(e.0.contains("--attachments-manifest"), "{e}");
    assert!(plan_with(&r, &dir.path().join("absent.json")).is_err());
}

/// Write the fixture when blessing, then compare it whole.
fn check_fixture(fixture: &serde_json::Value) {
    let path = format!(
        "{}/../docs/verification/fixtures/seed-attachments-manifest/plan.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(fixture).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
    let pinned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        &pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

/// The shapes a client reads: a registry, the dry run's
/// `attachments_manifest` block for it, and each refusal as the JSON report
/// lists it.
#[test]
fn the_manifest_fixture_is_what_the_dry_run_reports() {
    let png = plain_png(9);
    let (pages, files) = fixture(&png);
    let r = repo_of(&pages, &files);
    let dir = tempfile::tempdir().unwrap();
    let pdf = sha256_hex(&minimal_pdf());
    let later = sha256_hex(b"registered before its page");
    let accepted = registry(&[("spec.pdf", &pdf), ("later.pdf", &later)]);
    let report = |m: &[u8]| {
        let plan = plan_with(&r, &write_manifest(dir.path(), m)).unwrap();
        render_json(&plan, &[])
    };
    let ok = report(&accepted);
    let wrong = sha256_hex(b"another revision of the spec");
    let mismatch = report(&registry(&[("spec.pdf", &wrong)]));
    let image = report(&registry(&[("diagram.png", &sha256_hex(&png))]));
    check_fixture(&json!({
        "description": "kb seed --dry-run --json with --attachments-manifest (G1.5). `registry` is the manifest given; `accepted` is the report's attachments_manifest block for it (its sha256 is of the registry file's bytes, and later.pdf, linked by no page, is listed, not refused); `mismatch` and `image` are the report's ok and refusals when spec.pdf is registered with other bytes, and when an image is registered with its own sha256.",
        "registry": serde_json::from_slice::<serde_json::Value>(&accepted).unwrap(),
        "accepted": {"ok": ok["ok"], "attachments_manifest": ok["attachments_manifest"]},
        "mismatch": {"ok": mismatch["ok"], "plan_hash": mismatch["plan_hash"], "refusals": mismatch["refusals"]},
        "image": {"ok": image["ok"], "plan_hash": image["plan_hash"], "refusals": image["refusals"]},
    }));
}
