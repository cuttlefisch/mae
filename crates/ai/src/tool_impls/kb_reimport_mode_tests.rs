//! #1281 through the agent's surface: `kb_reimport`'s `mode` runs the mode it
//! names, and an unknown or non-string one is refused before anything is read.
//! The lossy parser this replaced turned both into `Full`.

use super::kb::execute_kb_reimport;
use mae_core::Editor;
use serde_json::json;
use tempfile::TempDir;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

/// An editor whose config and data live in `tmp`, never the user's own
/// (`~/.config/mae`, `~/.local/share/mae`), with a two-note KB registered.
fn setup(tmp: &TempDir, kb: &TempDir) -> (Editor, String) {
    let mut editor = Editor::new();
    editor.config_dir_override = Some(tmp.path().join("config"));
    editor.data_dir_override = Some(tmp.path().join("data"));
    std::fs::write(kb.path().join("a.org"), note("mode-a", "FIRST")).unwrap();
    std::fs::write(kb.path().join("b.org"), note("mode-b", "STEADY")).unwrap();
    let uuid = editor.kb_register("ModeTest", kb.path()).unwrap().uuid;
    (editor, uuid)
}

fn body(editor: &Editor, uuid: &str) -> String {
    editor.kb.instances[uuid]
        .get("mode-a")
        .unwrap()
        .body
        .clone()
}

#[test]
fn an_unknown_or_malformed_mode_is_refused_and_nothing_is_ingested() {
    let (tmp, kb) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (mut editor, uuid) = setup(&tmp, &kb);
    std::fs::write(kb.path().join("a.org"), note("mode-a", "SECOND")).unwrap();

    for mode in [json!("bogus"), json!("syncs"), json!(1), json!(true)] {
        let err = execute_kb_reimport(&mut editor, &json!({"name": "ModeTest", "mode": mode}))
            .expect_err(&format!("{mode} must be refused"));
        assert!(err.contains("full, sync or incremental"), "{mode}: {err}");
        assert!(
            body(&editor, &uuid).contains("FIRST"),
            "{mode}: a refused mode must not ingest"
        );
    }

    // Positive control: absent and null mean the default (full), which does
    // ingest, so the "nothing ingested" assertions above could have failed.
    let out = execute_kb_reimport(&mut editor, &json!({"name": "ModeTest", "mode": null})).unwrap();
    assert!(out.contains("\"mode\": \"full\""), "{out}");
    assert!(body(&editor, &uuid).contains("SECOND"));
}

#[test]
fn sync_runs_sync() {
    let (tmp, kb) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (mut editor, _uuid) = setup(&tmp, &kb);
    let out =
        execute_kb_reimport(&mut editor, &json!({"name": "ModeTest", "mode": "sync"})).unwrap();
    assert!(out.contains("\"mode\": \"sync\""), "{out}");
    let out = execute_kb_reimport(
        &mut editor,
        &json!({"name": "ModeTest", "mode": "incremental"}),
    )
    .unwrap();
    assert!(out.contains("\"mode\": \"incremental\""), "{out}");
}
