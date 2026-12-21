//! `kb seed --update` takes, without the discard token, a node whose
//! document the new revision already holds: an edit made outside the seed
//! (in the browser, say) and then exported and committed is no edit the
//! update would discard. One the revision does not hold still needs the
//! token, as before.

use super::apply_tests::{fixture_files, fixture_repo, seeded};
use super::update_tests::{dry_run, edit_body, node, release, remove, update_to, ALPHA, B};
use crate::doc_store::DocStore;
use crate::seed::*;

/// The file the export writes for `id` as the store holds it now.
async fn exported(store: &DocStore, id: &str) -> String {
    let name = mae_sync::kb_node_doc_name(super::apply_tests::KB, id);
    let doc =
        mae_sync::kb::KbNodeDoc::from_bytes(&store.encode_state(&name).await.unwrap()).unwrap();
    render(id, &doc)
        .unwrap_or_else(|(k, d)| panic!("{k:?}: {d}"))
        .text
}

/// The edit, committed as the next revision's file, needs no token.
#[tokio::test]
async fn an_edit_the_new_revision_already_holds_needs_no_token() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    let text = exported(&store, ALPHA).await;
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &text));

    let out = update_to(&store, &owner, &r, &tag, false).await;
    assert!(out.is_ok(), "{out:?}");
    assert_eq!(node(&store, ALPHA).await.body, "Someone's own words.\n");
}

/// An edit the next revision does NOT hold is still refused until the
/// operator gives the dry run's token: the adoption covers held text only.
#[tokio::test]
async fn an_edit_the_new_revision_does_not_hold_still_needs_the_token() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    // The revision changes the same file differently.
    let mut text = exported(&store, ALPHA).await;
    text = text.replace("Someone's own words.", "The repository's words.");
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &text));

    let err = update_to(&store, &owner, &r, &tag, false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, ApplyRefusalKind::EditedOutsideSeed, "{err}");
    assert!(err.detail.contains(ALPHA), "{err}");
    assert_eq!(
        node(&store, ALPHA).await.body,
        "Someone's own words.\n",
        "nothing written"
    );
}

/// Only the fields the seed sets by definition are exempt: an edit whose
/// text the revision holds but whose property it does not is still an edit.
#[tokio::test]
async fn a_property_the_revision_does_not_hold_still_needs_the_token() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    let text = exported(&store, ALPHA).await;
    // The revision holds the body but drops a property the store keeps.
    let dropped = text.replace(":Alpha: first\n", "");
    assert_ne!(dropped, text, "the fixture file carries the property");
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &dropped));

    let err = update_to(&store, &owner, &r, &tag, false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, ApplyRefusalKind::EditedOutsideSeed, "{err}");
}

/// The dry run agrees with the update: a held node is no edit there either,
/// so it lists nothing and asks for no token.
#[tokio::test]
async fn the_dry_run_lists_no_edit_for_a_held_node() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    let text = exported(&store, ALPHA).await;
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &text));
    let d = dry_run(&store, &owner, &r, &tag).await.unwrap();
    assert!(d.edited.is_empty(), "{:?}", d.edited);
    assert_eq!(d.edits_hash, None);
}

/// One held edit and one not: the dry run's token covers the one not held
/// only, the update takes both with it, and each node ends as the revision
/// says. The held edit is no part of what the token discards.
#[tokio::test]
async fn a_token_covers_only_the_edits_the_revision_does_not_hold() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    edit_body(&store, B, "Another person's words.\n", "SHA256:editor").await;
    let held = exported(&store, ALPHA).await;
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &held));
    let d = dry_run(&store, &owner, &r, &tag).await.unwrap();
    let ids: Vec<&str> = d.edited.iter().map(|e| e.node_id.as_str()).collect();
    assert_eq!(ids, [B], "only the edit the revision does not hold");
    update_to(&store, &owner, &r, &tag, true).await.unwrap();
    assert_eq!(node(&store, ALPHA).await.body, "Someone's own words.\n");
    assert_ne!(
        node(&store, B).await.body,
        "Another person's words.\n",
        "discarded with the token"
    );
}

/// An adopted node loses nothing either way: it keeps the edit as its text
/// (the update has nothing to rewrite), and its history still holds what the
/// seed first wrote.
#[tokio::test]
async fn an_adopted_edit_loses_nothing() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    let seeded_body = node(&store, ALPHA).await.body;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    let text = exported(&store, ALPHA).await;
    let tag = release(&r, 1, |r| r.write("notes/alpha.org", &text));
    update_to(&store, &owner, &r, &tag, false).await.unwrap();
    assert_eq!(node(&store, ALPHA).await.body, "Someone's own words.\n");
    let bodies: Vec<String> = store
        .history_list(super::apply_tests::KB, ALPHA)
        .await
        .unwrap()
        .iter()
        .filter_map(|v| v.content.as_ref())
        .map(|c| mae_sync::kb::history::decode_content(c).unwrap().body)
        .collect();
    assert!(bodies.contains(&seeded_body), "{bodies:?}");
}

/// A node the new revision removes is not held by it: an edit to it still
/// needs the token.
#[tokio::test]
async fn an_edit_to_a_node_the_revision_removes_still_needs_the_token() {
    let r = fixture_repo(&fixture_files());
    let (store, owner, _) = seeded(&r).await;
    edit_body(&store, ALPHA, "Someone's own words.\n", "SHA256:editor").await;
    let tag = release(&r, 1, |r| remove(r, "notes/alpha.org"));
    let err = update_to(&store, &owner, &r, &tag, false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, ApplyRefusalKind::EditedOutsideSeed, "{err}");
    assert!(err.detail.contains(ALPHA), "{err}");
}
