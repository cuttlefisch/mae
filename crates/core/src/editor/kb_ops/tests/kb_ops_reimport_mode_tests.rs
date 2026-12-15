//! #1281: `:kb-reimport NAME MODE` runs the mode it names, or nothing.
//!
//! The lossy parser this replaced ran `Full` for `sync` and for any typo, and
//! the status line does not name the mode, so nobody could tell. Each oracle
//! here is an effect, not the status text alone: a refused mode must leave an
//! edited file un-ingested, and `sync` must skip the unchanged file that `full`
//! re-parses.

use super::*;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

/// A registered KB of two notes, the initial ingest done.
fn registered(editor: &mut Editor, dir: &std::path::Path) -> String {
    std::fs::write(dir.join("a.org"), note("mode-a", "FIRST")).unwrap();
    std::fs::write(dir.join("b.org"), note("mode-b", "STEADY")).unwrap();
    editor.kb_register("ModeTest", dir).unwrap().uuid
}

fn body(editor: &Editor, uuid: &str, id: &str) -> String {
    editor.kb.instances[uuid].get(id).expect(id).body.clone()
}

#[test]
fn an_unknown_mode_is_refused_and_nothing_is_ingested() {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = registered(&mut editor, dir.path());
    std::fs::write(dir.path().join("a.org"), note("mode-a", "SECOND")).unwrap();

    for bad in ["bogus", "fulll", "syncs"] {
        editor.dispatch_ex("kb-reimport", Some(&format!("ModeTest {bad}")), None);
        assert!(
            editor.status_msg.contains("unknown ingest mode")
                && editor.status_msg.contains("full, sync or incremental"),
            "{bad}: status was {:?}",
            editor.status_msg
        );
        assert!(
            body(&editor, &uuid, "mode-a").contains("FIRST"),
            "{bad}: a refused mode must not ingest; the edited file reached the KB"
        );
    }

    // Positive control: a valid mode does pick the edit up, so the assertion
    // above could have failed.
    editor.dispatch_ex("kb-reimport", Some("ModeTest full"), None);
    assert!(body(&editor, &uuid, "mode-a").contains("SECOND"));
}

#[test]
fn sync_runs_sync_and_full_runs_full() {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = registered(&mut editor, dir.path());
    std::fs::write(dir.path().join("a.org"), note("mode-a", "SECOND")).unwrap();

    // Sync re-parses only the changed file: b.org is skipped as unchanged.
    editor.dispatch_ex("kb-reimport", Some("ModeTest sync"), None);
    assert!(
        editor.status_msg.contains("unchanged"),
        "sync must skip the unchanged file; status was {:?}",
        editor.status_msg
    );
    assert!(body(&editor, &uuid, "mode-a").contains("SECOND"));

    // Full re-parses every file, so nothing is reported unchanged. Without
    // this control, "unchanged" above could be true of every mode.
    editor.dispatch_ex("kb-reimport", Some("ModeTest full"), None);
    assert!(
        !editor.status_msg.contains("unchanged"),
        "full re-parses every file; status was {:?}",
        editor.status_msg
    );
}
