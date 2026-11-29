//! #1075: a node-buffer save must never store a body that holds the node's own
//! property drawer.
//!
//! The save segments the buffer with `mae_kb::org::parse_org`. Its header scan
//! found a file `:ID:` anywhere before the first headline, but its body cut
//! skipped a drawer only on line 1. A buffer with a blank line, a comment or a
//! keyword before the drawer was saved with the drawer, `:ID:` included, as the
//! node's body. Org (and mae-org, the one parser) decide which drawer is the
//! file's: after blank lines and comments, yes; after a keyword or text, no.

use super::*;

fn editor_with_node() -> (Editor, TempDir) {
    let mut editor = Editor::new();
    let dirs = with_test_dirs(&mut editor);
    let node = mae_kb::Node::new(
        "note:drawer",
        "Drawer node",
        mae_kb::NodeKind::Note,
        "Original body.\n",
    );
    editor.kb.primary.insert(node);
    (editor, dirs)
}

fn replace_text(editor: &mut Editor, idx: usize, text: &str) {
    let len = editor.buffers[idx].rope().len_chars();
    editor.buffers[idx].delete_range(0, len);
    editor.buffers[idx].insert_text_at(0, text);
}

/// Open the node, replace its buffer with `text`, save; the stored node.
fn save_as(text: &str) -> (mae_kb::Node, String) {
    let (mut editor, _d) = editor_with_node();
    editor.kb_edit_node("note:drawer").unwrap();
    let idx = editor.active_buffer_idx();
    replace_text(&mut editor, idx, text);
    assert!(editor.kb_save_node_buffer(idx), "this IS a node buffer");
    let node = editor.kb.primary.get("note:drawer").unwrap().clone();
    (node, editor.status_msg.clone())
}

const DRAWER: &str = ":PROPERTIES:\n:ID: note:drawer\n:ROLE: kept\n:END:\n";

/// A drawer Org reads as the file's, with lines before it that Org allows
/// there: saved as the node's properties, never as its body.
#[test]
fn a_file_drawer_after_blank_or_comment_lines_is_not_stored_in_the_body() {
    for prefix in ["\n", "\n\n", "# a comment\n", "\n# a comment\n"] {
        let text = format!("{prefix}{DRAWER}#+title: Edited\n\nNew body.\n");
        let (node, status) = save_as(&text);
        let upper = node.body.to_ascii_uppercase();
        assert!(
            !upper.contains(":PROPERTIES:") && !upper.contains(":ID:"),
            "prefix {prefix:?}: the body holds the node's own drawer: {:?} ({status})",
            node.body
        );
        assert!(
            node.body.contains("New body."),
            "prefix {prefix:?}: {:?}",
            node.body
        );
        assert_eq!(node.title, "Edited", "prefix {prefix:?}: {status}");
        assert_eq!(
            node.properties.get("role").map(String::as_str),
            Some("kept"),
            "prefix {prefix:?}: the drawer's properties are the node's"
        );
    }
}

/// A drawer after a keyword or after text is not the file's drawer, for Org
/// or mae-org: the buffer identifies no node, so nothing is written (the old
/// scan accepted it and stored the drawer as body text).
#[test]
fn a_drawer_org_does_not_read_as_the_files_is_refused_not_written() {
    // The last: a blank line after the comment, before the drawer. mae-org's
    // port of `org-element--current-element` reads no file drawer there.
    for prefix in [
        "#+title: Edited\n",
        "Some prose first.\n",
        "\n# a comment\n\n",
    ] {
        let text = format!("{prefix}{DRAWER}\nNew body.\n");
        let (node, status) = save_as(&text);
        assert_eq!(
            node.title, "Drawer node",
            "prefix {prefix:?}: nothing written"
        );
        assert_eq!(
            node.body, "Original body.\n",
            "prefix {prefix:?}: nothing written"
        );
        assert!(
            status.contains(":ID:"),
            "prefix {prefix:?}: say why: {status:?}"
        );
    }
}

/// The fix moves only where the front matter ends. Everything after it stays
/// the body, nested headlines with their own `:ID:` included, as before: a
/// save must not truncate a body at its first nested node.
#[test]
fn a_nested_node_in_the_buffer_stays_in_the_body() {
    let text = format!(
        "\n{DRAWER}#+title: Edited\n\nIntro.\n\n* Nested\n:PROPERTIES:\n:ID: note:nested\n:END:\nNested text.\n"
    );
    let (node, status) = save_as(&text);
    assert!(
        node.body.starts_with("Intro."),
        "{:?} ({status})",
        node.body
    );
    assert!(node.body.contains("Nested text."), "{:?}", node.body);
    assert!(node.body.contains(":ID: note:nested"), "{:?}", node.body);
}
