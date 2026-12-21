//! `kb export --new-pages <folder>`: a page created after the seed has no
//! source path; with the option it is written as `<folder>/<id>.org` when its
//! id is a lowercase UUID, and that file seeds back to the same page.

use std::collections::HashMap;

use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, OrgHeader};

use super::apply_tests::{fixture_files, fixture_repo, seeded, KB};
use super::update_tests::{fresh, node, release, rows, update_to};
use crate::doc_editors::Attribution;
use crate::doc_store::DocStore;
use crate::seed::*;

const NEW: &str = "7d1e5c3a-2b4f-4a6e-9c8d-0f1e2d3c4b5a";

/// A page as a client that creates pages builds it: born complete, with its
/// `ID` property and its header shape. `with_id` false leaves the ID out.
fn page(id: &str, with_id: bool) -> KbNodeDoc {
    page_with(id, with_id, true)
}

/// [`page`], with or without a recorded header shape.
fn page_with(id: &str, with_id: bool, header: bool) -> KbNodeDoc {
    let mut doc = KbNodeDoc::new_with_client_id_created_at(
        id,
        "Written later",
        "Made after the seed.\n",
        &["later".to_string()],
        77,
        1_795_878_000,
    );
    // The setters return updates for peers; the whole state is encoded below.
    if with_id {
        let _ = doc.set_properties(&HashMap::from([("ID".to_string(), id.to_string())]));
    }
    if with_id && header {
        let _ = doc.set_org_header(&OrgHeader {
            property_order: vec!["ID".into()],
            has_title_line: true,
            has_filetags_line: true,
        });
    }
    doc
}

/// Put `doc` into the store as a new page of the KB: its document and its
/// collection entry, as a member's first write lands.
async fn add_page(store: &DocStore, id: &str, doc: &KbNodeDoc) {
    let who = Attribution::Principal("editor-1");
    let name = mae_sync::kb_node_doc_name(KB, id);
    store
        .apply_update(&name, &doc.encode_state(), None, who)
        .await
        .unwrap();
    let coll_name = format!("kbc:{KB}");
    let mut coll =
        KbCollectionDoc::from_bytes(&store.encode_state(&coll_name).await.unwrap()).unwrap();
    let update = coll.add_node(id, "Written later");
    store
        .apply_update(&coll_name, &update, None, who)
        .await
        .unwrap();
}

fn opts(new_pages: Option<&str>) -> ExportOptions<'_> {
    ExportOptions {
        force: false,
        new_pages,
    }
}

fn kinds(report: &ExportReport) -> Vec<(String, &'static str)> {
    report
        .refused
        .iter()
        .map(|r| (r.node_id.clone(), r.kind.as_str()))
        .collect()
}

/// Without the option, refused as before; with it, written to the folder, and
/// a release of the exported tree seeds the page back to itself, on a fresh
/// seed and on `kb seed --update` (which then records the page's path).
#[tokio::test]
async fn a_new_page_exports_to_the_folder_and_seeds_back_to_itself() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    let made = page(NEW, true);
    add_page(&store, NEW, &made).await;

    let plain = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, plain.path(), opts(None))
        .await
        .unwrap();
    assert_eq!(kinds(&report), [(NEW.to_string(), "no_source_path")]);
    assert!(!plain.path().join("new").exists());

    let dir = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, dir.path(), opts(Some("new")))
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    let file = format!("new/{NEW}.org");
    assert!(report.written.contains(&file), "{:?}", report.written);

    // Release the exported tree as v2 of the same repository.
    let tag = release(&r, 1, |r| {
        for w in &report.written {
            r.write(w, &std::fs::read_to_string(dir.path().join(w)).unwrap());
        }
    });
    let oracle = fresh(&r, &tag).await;
    let back = node(&oracle, NEW).await;
    let want = made.materialize();
    assert_eq!(
        (&back.title, &back.body, &back.tags, &back.properties),
        (&want.title, &want.body, &want.tags, &want.properties)
    );

    // The seed never wrote the page, so the update counts it as an edit made
    // outside the seed: refused until the operator has read the dry run and
    // gives its token, as for any such edit. Then the page's path is recorded.
    let err = update_to(&store, &owner, &r, &tag, false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, ApplyRefusalKind::EditedOutsideSeed, "{err}");
    assert!(err.detail.contains(NEW), "{err}");
    update_to(&store, &owner, &r, &tag, true).await.unwrap();
    let recorded = rows(&store).await;
    assert_eq!(
        recorded.get(NEW).map(|row| row.0.as_str()),
        Some(file.as_str()),
        "the update records the page's path"
    );
    let after = node(&store, NEW).await;
    assert_eq!((&after.title, &after.body), (&want.title, &want.body));
}

/// Only a lowercase UUID names its own file; everything else is refused by
/// id, nothing of it written, and the other pages still export.
#[tokio::test]
async fn only_a_lowercase_uuid_names_its_file() {
    let r = fixture_repo(&fixture_files());
    let (store, _, _) = seeded(&r).await;
    let bad = [
        "7D1E5C3A-2B4F-4A6E-9C8D-0F1E2D3C4B5A",
        "7d1e5c3a2b4f4a6e9c8d0f1e2d3c4b5a",
        "{7d1e5c3a-2b4f-4a6e-9c8d-0f1e2d3c4b5a}",
        "7d1e5c3a-2b4f-4a6e-9c8d-0f1e2d3c4b5g",
        "7d1e5c3a-2b4f-4a6e-9c8d-0f1e2d3c4b5",
        "release-checklist",
    ];
    for id in bad.iter().copied().chain([NEW]) {
        add_page(&store, id, &page(id, true)).await;
    }
    let dir = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, dir.path(), opts(Some("new")))
        .await
        .unwrap();
    let mut want: Vec<(String, &str)> = bad
        .iter()
        .map(|id| (id.to_string(), "id_not_uuid"))
        .collect();
    want.sort();
    assert_eq!(kinds(&report), want);
    let in_folder: Vec<String> = std::fs::read_dir(dir.path().join("new"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(in_folder, [format!("{NEW}.org")]);
}

/// The export fills nothing in: a page without its `ID` property would not
/// split back to the same fields, so it is refused, and not written.
#[tokio::test]
async fn a_new_page_missing_its_id_is_refused() {
    let r = fixture_repo(&fixture_files());
    let (store, _, _) = seeded(&r).await;
    add_page(&store, NEW, &page(NEW, false)).await;
    let dir = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, dir.path(), opts(Some("new")))
        .await
        .unwrap();
    assert_eq!(kinds(&report), [(NEW.to_string(), "not_reproducible")]);
    assert!(!dir.path().join(format!("new/{NEW}.org")).exists());
}

/// A folder that is not a normal relative path in canonical form is refused
/// before anything is written: `new/`, `a//b` and `a/./b` would name the same
/// files as `new` and `a/b` while the collision check saw different strings.
#[tokio::test]
async fn a_bad_folder_is_refused_before_anything_is_written() {
    let r = fixture_repo(&fixture_files());
    let (store, _, _) = seeded(&r).await;
    add_page(&store, NEW, &page(NEW, true)).await;
    for folder in [
        "", "../out", "/abs", "a/../b", "./new", "new/", "a//b", "a/./b",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let err = export_with(&store, KB, dir.path(), opts(Some(folder)))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("--new-pages"), "{folder:?}: {err}");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "{folder:?}"
        );
    }
}

/// A new page's file collides like any other: when a seeded page's source
/// path is the file the new page would get, both are refused.
#[tokio::test]
async fn a_new_pages_file_that_is_a_seeded_path_is_refused_with_it() {
    let mut files = fixture_files();
    let seeded_id = "0a000000-0000-4000-8000-0000000000c1";
    files.push((
        "new/7d1e5c3a-2b4f-4a6e-9c8d-0f1e2d3c4b5a.org",
        format!(":PROPERTIES:\n:ID: {seeded_id}\n:END:\n#+title: Squatter\nBody.\n"),
    ));
    let r = fixture_repo(&files);
    let (store, _, _) = seeded(&r).await;
    add_page(&store, NEW, &page(NEW, true)).await;
    let dir = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, dir.path(), opts(Some("new")))
        .await
        .unwrap();
    let mut want = vec![
        (NEW.to_string(), "path_collision"),
        (seeded_id.to_string(), "path_collision"),
    ];
    want.sort();
    assert_eq!(kinds(&report), want);
    assert!(!dir.path().join("new").exists());
}

/// The header shape is not required: without one the export writes the title
/// and filetags lines the page has values for and its properties sorted, and
/// the file still seeds back to the page. Only the `ID` is.
#[tokio::test]
async fn a_new_page_without_a_header_shape_still_exports_and_seeds_back() {
    let r = fixture_repo(&fixture_files());
    let (store, _, _) = seeded(&r).await;
    let made = page_with(NEW, true, false);
    assert!(made.org_header().is_none());
    add_page(&store, NEW, &made).await;
    let dir = tempfile::tempdir().unwrap();
    let report = export_with(&store, KB, dir.path(), opts(Some("new")))
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    let tag = release(&r, 1, |r| {
        for w in &report.written {
            r.write(w, &std::fs::read_to_string(dir.path().join(w)).unwrap());
        }
    });
    let oracle = fresh(&r, &tag).await;
    let back = node(&oracle, NEW).await;
    let want = made.materialize();
    assert_eq!(
        (&back.title, &back.body, &back.tags, &back.properties),
        (&want.title, &want.body, &want.tags, &want.properties)
    );
}
