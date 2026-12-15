//! The canary for private notes (design gap 2): a private note carries a token
//! no other text has, and every tool an MCP client can reach a note's text
//! through is driven over a real registered KB. What a remote client would be
//! sent (the tool's output after the editor's `PrivacyGuard`) must never carry
//! the token. A local client must get the output unchanged, and the public
//! controls must arrive, so the canary cannot pass by withholding everything.

use super::buffer::execute_file_read;
use super::kb::*;
use mae_core::privacy_guard::client_is_local;
use mae_core::Editor;
use serde_json::json;
use tempfile::TempDir;

/// In the private note's title, alias, body and continuation. Nothing else
/// holds it, so any output that does carries the note.
const SECRET: &str = "zqxcanaryprivatetoken";
/// In a public note no private note links to: must reach a remote client.
const PUBLIC: &str = "zqxcanarypublictoken";

const PRIVATE_ID: &str = "4f0d2c1e-canary-private";
const TAGGED_ID: &str = "4f0d2c1e-canary-tagged";
const PUBLIC_ID: &str = "4f0d2c1e-canary-public";
const LINKER_ID: &str = "4f0d2c1e-canary-linker";

fn private_body() -> String {
    format!(
        "Minutes of the {SECRET} meeting: the figures discussed here are not \
         for anyone outside this team, and the decision stands until March."
    )
}

fn setup(tmp: &TempDir, kb: &TempDir) -> Editor {
    let mut editor = Editor::new();
    editor.config_dir_override = Some(tmp.path().join("config"));
    editor.data_dir_override = Some(tmp.path().join("data"));
    std::fs::write(
        kb.path().join("minutes.private.org"),
        format!(
            ":PROPERTIES:\n:ID: {PRIVATE_ID}\n:ALIASES: {SECRET} alias\n:END:\n\
             #+title: The {SECRET} minutes\n\n{}\n",
            private_body()
        ),
    )
    .unwrap();
    std::fs::write(
        kb.path().join("tagged.org"),
        format!(
            ":PROPERTIES:\n:ID: {TAGGED_ID}\n:END:\n#+filetags: :private:\n#+title: Tagged\n\n\
             A second private note, by its file tag: {SECRET} figures for the quarter, \
             which also must stay on this machine.\n"
        ),
    )
    .unwrap();
    std::fs::write(
        kb.path().join("public.org"),
        format!(
            ":PROPERTIES:\n:ID: {PUBLIC_ID}\n:END:\n#+title: Public {PUBLIC}\n\n\
             How the build works: {PUBLIC} is the word that marks this note.\n"
        ),
    )
    .unwrap();
    std::fs::write(
        kb.path().join("linker.org"),
        format!(
            ":PROPERTIES:\n:ID: {LINKER_ID}\n:END:\n#+title: Index\n\n\
             See [[id:{PRIVATE_ID}][the minutes]].\n"
        ),
    )
    .unwrap();
    editor.kb_register("Canary", kb.path()).unwrap();
    editor.privacy_guard_sync();
    editor
}

/// Claude Code through `mae-mcp-shim`: no PSK, no declared provider.
fn remote() -> bool {
    client_is_local(false, None)
}

/// `mae-agent` on the PSK socket, declaring ollama.
fn local() -> bool {
    client_is_local(true, Some("ollama"))
}

/// What a client would be sent for this tool output.
fn sent(editor: &Editor, client_local: bool, out: Result<String, String>) -> String {
    let out = out.unwrap_or_else(|e| e);
    editor
        .kb
        .privacy_guard
        .withhold(client_local, &out)
        .unwrap_or(out)
}

/// Every tool a note's text comes back through, with arguments that reach
/// the private notes, as `(name, output)`.
fn outputs(editor: &Editor, kb: &TempDir) -> Vec<(&'static str, Result<String, String>)> {
    let p = Some("claude");
    vec![
        (
            "kb_get private",
            execute_kb_get(editor, &json!({"id": PRIVATE_ID})),
        ),
        (
            "kb_get tagged",
            execute_kb_get(editor, &json!({"id": TAGGED_ID, "kb": "Canary"})),
        ),
        (
            "kb_search",
            execute_kb_search(editor, &json!({"query": SECRET}), p),
        ),
        (
            "kb_search_context",
            execute_kb_search_context(editor, &json!({"query": SECRET}), p),
        ),
        (
            "kb_raw_query",
            execute_kb_raw_query(
                editor,
                &json!({"query": "?[id, title, body] := *nodes{id, title, body}", "kb": "Canary"}),
            ),
        ),
        ("kb_list", execute_kb_list(editor, &json!({}))),
        (
            "kb_links_from",
            execute_kb_links_from(editor, &json!({"id": LINKER_ID}), p),
        ),
        (
            "kb_links_to",
            execute_kb_links_to(editor, &json!({"id": PRIVATE_ID}), p),
        ),
        (
            "kb_graph",
            execute_kb_graph(editor, &json!({"id": LINKER_ID, "depth": 2}), p),
        ),
        (
            "kb_neighborhood",
            execute_kb_neighborhood(editor, &json!({"id": LINKER_ID}), p),
        ),
        (
            "kb_history",
            execute_kb_history(editor, &json!({"id": PRIVATE_ID})),
        ),
        (
            "file_read",
            execute_file_read(
                editor,
                &json!({"path": kb.path().join("minutes.private.org").to_string_lossy()}),
            ),
        ),
    ]
}

#[test]
fn no_tool_sends_a_private_note_to_a_remote_client() {
    let (tmp, kb) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let editor = setup(&tmp, &kb);
    let mut reached_locally = 0;
    for (tool, out) in outputs(&editor, &kb) {
        let raw = out.clone().unwrap_or_else(|e| e);
        let to_remote = sent(&editor, remote(), out.clone());
        assert!(
            !to_remote.to_lowercase().contains(SECRET),
            "{tool} sent a private note to a remote client: {to_remote}"
        );
        // The private ids too: a remote client learns nothing of them.
        assert!(!to_remote.contains(PRIVATE_ID), "{tool}: {to_remote}");
        // A local client gets exactly what the tool produced.
        assert_eq!(sent(&editor, local(), out), raw, "{tool}");
        reached_locally += usize::from(raw.to_lowercase().contains(SECRET));
    }
    // Not vacuous: most of these really did carry the private text.
    assert!(
        reached_locally >= 6,
        "only {reached_locally} tools reached the private notes"
    );
}

#[test]
fn a_public_note_still_reaches_a_remote_client() {
    let (tmp, kb) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let editor = setup(&tmp, &kb);
    for (tool, out) in [
        ("kb_get", execute_kb_get(&editor, &json!({"id": PUBLIC_ID}))),
        (
            "kb_search",
            execute_kb_search(&editor, &json!({"query": PUBLIC}), Some("claude")),
        ),
    ] {
        let to_remote = sent(&editor, remote(), out);
        assert!(to_remote.contains(PUBLIC), "{tool}: {to_remote}");
    }
}

#[test]
fn only_a_proven_local_provider_counts_as_local() {
    assert!(local());
    for (psk, provider) in [
        (false, None),
        (false, Some("ollama")),
        (true, Some("claude")),
        (true, None),
    ] {
        assert!(!client_is_local(psk, provider), "{psk} {provider:?}");
    }
}
