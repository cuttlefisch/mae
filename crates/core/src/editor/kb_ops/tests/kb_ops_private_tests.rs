//! An agent may not make a private note public through MAE's KB write path
//! (`Editor::kb_refuse_agent_unmarking_private`, principle #16). The person
//! may. Each refusal is checked by its effect: the note is still private and
//! its text unchanged, not only by the error.

use super::*;
use mae_kb::privacy::{is_private, VISIBILITY_KEY};

fn editor_with_notes() -> (Editor, TempDir) {
    let mut editor = Editor::new();
    let dirs = with_test_dirs(&mut editor);
    let store = std::sync::Arc::new(mae_kb::CozoKbStore::open_mem().unwrap());
    store.seed_type_system().unwrap();
    editor.kb.store = Some(store.clone());
    editor.kb.primary_cozo = Some(store);
    editor.kb.rebuild_query_layer();
    for id in ["n:secret", "n:open"] {
        editor
            .kb_create_node(id, id, &format!("text of {id}"), mae_kb::NodeKind::Note)
            .unwrap();
    }
    // The person marks one, as a drawer line or `kb-set-node-property!` would.
    editor
        .kb_set_property_target(None, "n:secret", "MAE_VISIBILITY", Some("private"))
        .unwrap();
    (editor, dirs)
}

fn private(editor: &Editor, id: &str) -> bool {
    editor.kb.primary.get(id).is_some_and(is_private)
}

#[test]
fn an_agent_cannot_remove_or_change_the_mark() {
    let (mut editor, _dirs) = editor_with_notes();
    assert!(
        private(&editor, "n:secret"),
        "fixture: the person's mark took"
    );
    editor.ai.ai_dispatch_depth = 1;
    for value in [None, Some("public")] {
        let r = editor.kb_set_property_target(None, "n:secret", VISIBILITY_KEY, value);
        assert!(r.is_err(), "{value:?}: {r:?}");
        assert!(private(&editor, "n:secret"), "{value:?}");
    }
}

#[test]
fn an_agent_cannot_replace_a_private_note_by_creating_over_it() {
    let (mut editor, _dirs) = editor_with_notes();
    editor.ai.ai_dispatch_depth = 1;
    let r = editor.kb_create_node("n:secret", "Mine", "agent text", mae_kb::NodeKind::Note);
    assert!(r.is_err(), "{r:?}");
    let n = editor.kb.primary.get("n:secret").unwrap();
    assert!(is_private(n));
    assert_eq!(n.body, "text of n:secret");
}

#[test]
fn an_agent_may_still_edit_a_private_note_and_mark_a_public_one() {
    let (mut editor, _dirs) = editor_with_notes();
    editor.ai.ai_dispatch_depth = 1;
    editor
        .kb_set_property_target(None, "n:secret", "status", Some("draft"))
        .unwrap();
    assert!(private(&editor, "n:secret"));
    // Making a note private only narrows where it may go.
    editor
        .kb_set_property_target(None, "n:open", VISIBILITY_KEY, Some("private"))
        .unwrap();
    assert!(private(&editor, "n:open"));
    // And a create over a public note is not this guard's business.
    editor
        .kb_create_node("n:new", "New", "agent text", mae_kb::NodeKind::Note)
        .unwrap();
}

#[test]
fn the_person_may_make_their_note_public() {
    let (mut editor, _dirs) = editor_with_notes();
    assert_eq!(
        editor.ai.ai_dispatch_depth, 0,
        "fixture: not an AI dispatch"
    );
    editor
        .kb_set_property_target(None, "n:secret", VISIBILITY_KEY, None)
        .unwrap();
    assert!(!private(&editor, "n:secret"));
}

/// A `private` tag makes a note private by itself, so an agent may not drop
/// the tag either; the note keeps it and its text.
#[test]
fn an_agent_cannot_remove_the_private_tag() {
    let (mut editor, _dirs) = editor_with_notes();
    editor
        .kb_update_node(
            "n:open",
            None,
            None,
            Some(vec!["Private".into(), "x".into()]),
        )
        .unwrap();
    assert!(
        private(&editor, "n:open"),
        "fixture: the tag alone makes it private"
    );
    editor.ai.ai_dispatch_depth = 1;
    let r = editor.kb_update_node("n:open", None, Some("agent text"), Some(vec!["x".into()]));
    assert!(r.is_err(), "{r:?}");
    let n = editor.kb.primary.get("n:open").unwrap();
    assert!(is_private(n));
    assert_eq!(n.body, "text of n:open");
}

/// `kb-insert-link` writes its target's title into the linking note, so a
/// private note is offered only from a note that is itself private.
#[test]
fn a_private_note_is_offered_as_a_link_target_only_from_a_private_note() {
    let (mut editor, dirs) = editor_with_notes();
    // Through the command the person runs, so its wiring is what is tested.
    let ids = |e: &mut Editor| -> Vec<String> {
        e.command_palette = None;
        assert!(e.dispatch_builtin("kb-insert-link"));
        let palette = e.command_palette.as_ref().expect("the picker opened");
        palette.entries.iter().map(|x| x.name.clone()).collect()
    };
    let from_scratch = ids(&mut editor);
    assert!(
        from_scratch.contains(&"n:open".to_string()),
        "{from_scratch:?}"
    );
    assert!(
        !from_scratch.contains(&"n:secret".to_string()),
        "{from_scratch:?}"
    );

    let public = dirs.path().join("public.org");
    std::fs::write(
        &public,
        ":PROPERTIES:\n:ID: n:public\n:END:\n#+title: Public\n\nText.\n",
    )
    .unwrap();
    editor.open_file(&public);
    assert!(
        !ids(&mut editor).contains(&"n:secret".to_string()),
        "from a public file"
    );

    let tagged = dirs.path().join("tagged.org");
    std::fs::write(
        &tagged,
        ":PROPERTIES:\n:ID: n:tagged\n:END:\n#+title: Tagged\n#+filetags: :private:\n\nText.\n",
    )
    .unwrap();
    editor.open_file(&tagged);
    assert!(
        ids(&mut editor).contains(&"n:secret".to_string()),
        "from a private-tagged file"
    );

    let named = dirs.path().join("minutes.private.org");
    std::fs::write(&named, "#+title: Minutes\n\nText.\n").unwrap();
    editor.open_file(&named);
    assert!(
        ids(&mut editor).contains(&"n:secret".to_string()),
        "from a *.private.org file"
    );
}
