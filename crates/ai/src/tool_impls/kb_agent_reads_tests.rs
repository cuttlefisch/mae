//! The KB reads agents used the shell for, shaped so one call answers
//! (docs/research/126-agent-tool-usage-study.md, R4/R5): links that carry
//! their title, kind, instance and file; `kb_get` naming its file; a file read
//! by line range; and `kb_search`'s exhaustive modes.
//!
//! Every fixture with a restricted KB asserts the restricted node's id AND its
//! title are absent from the whole answer, not merely from one field: an
//! enrichment that ran before the residency filter would leak the title.

use super::*;
use mae_kb::federation::{AiResidency, IngestPolicy};

fn node(id: &str, title: &str, body: &str, source: mae_kb::NodeSource) -> mae_core::KbNode {
    mae_core::KbNode::new(id, title, mae_core::KbNodeKind::Note, body).with_source(source, 1)
}

/// An editor with an open instance `Open` (its nodes carry real source files
/// under `dir`) and a `LocalModelsOnly` instance `Secret`.
fn editor_with_open_and_secret(dir: &std::path::Path) -> Editor {
    let mut editor = Editor::new();
    let mut open = mae_core::KnowledgeBase::new();
    for (id, title, body) in [
        (
            "open:a",
            "Open A",
            "alpha line\nsee [[target:t]]\nomega line",
        ),
        ("open:b", "Open B", "nothing here"),
    ] {
        let file = dir.join(format!("{}.org", id.replace(':', "-")));
        std::fs::write(&file, body).unwrap();
        open.insert(node(id, title, body, mae_kb::NodeSource::Manual).with_source_file(file));
    }
    editor.kb.instances.insert("uuid-Open".into(), open);
    editor
        .kb
        .registry
        .instances
        .push(crate::tool_impls::stale_archive::test_support::instance(
            "Open",
            dir,
            IngestPolicy::FromOrgDir,
        ));

    let mut secret = mae_core::KnowledgeBase::new();
    secret.insert(node(
        "secret:s",
        "Hushhush Title",
        "see [[target:t]] and [[open:b]]",
        mae_kb::NodeSource::Manual,
    ));
    editor.kb.instances.insert("uuid-Secret".into(), secret);
    let mut inst = crate::tool_impls::stale_archive::test_support::instance(
        "Secret",
        dir,
        IngestPolicy::FromOrgDir,
    );
    inst.ai_residency = AiResidency::LocalModelsOnly;
    editor.kb.registry.instances.push(inst);

    editor.kb.primary.insert(node(
        "target:t",
        "Target",
        "linked from Open and Secret; links to [[open:a]] and [[secret:s]] and [[nowhere:x]]",
        mae_kb::NodeSource::Manual,
    ));
    editor
}

fn parse(out: &str) -> serde_json::Value {
    serde_json::from_str(out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
}

#[test]
fn backlinks_carry_title_kind_instance_and_file_and_never_a_restricted_title() {
    let dir = tempfile::tempdir().unwrap();
    let editor = editor_with_open_and_secret(dir.path());
    let out = execute_kb_links_to(
        &editor,
        &serde_json::json!({"id": "target:t"}),
        Some("claude"),
    )
    .unwrap();
    let links = parse(&out);
    let a = links
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["src"] == "open:a")
        .unwrap_or_else(|| panic!("open:a must link here: {out}"));
    assert_eq!(a["title"], "Open A");
    assert_eq!(a["kind"], "note");
    assert_eq!(a["instance"], "Open");
    let file = dir.path().join("open-a.org");
    assert_eq!(a["source_file"], file.to_string_lossy().as_ref());
    assert!(
        !out.contains("secret:s") && !out.contains("Hushhush"),
        "a restricted KB's node must not appear, by id or by title: {out}"
    );
}

#[test]
fn forward_links_carry_the_same_fields_and_a_dangling_target_says_null() {
    let dir = tempfile::tempdir().unwrap();
    let editor = editor_with_open_and_secret(dir.path());
    let out = execute_kb_links_from(
        &editor,
        &serde_json::json!({"id": "target:t"}),
        Some("claude"),
    )
    .unwrap();
    let links = parse(&out);
    let links = links.as_array().unwrap();
    let a = links.iter().find(|l| l["dst"] == "open:a").unwrap();
    assert_eq!(a["title"], "Open A");
    assert_eq!(a["instance"], "Open");
    let dangling = links
        .iter()
        .find(|l| l["dst"] == "nowhere:x")
        .unwrap_or_else(|| panic!("a dangling link is still a link: {out}"));
    assert!(dangling["title"].is_null() && dangling["source_file"].is_null());
    assert!(
        !out.contains("secret:s") && !out.contains("Hushhush"),
        "a restricted KB's node must not appear, by id or by title: {out}"
    );
}

#[test]
fn a_local_provider_sees_the_restricted_backlink_enriched() {
    let dir = tempfile::tempdir().unwrap();
    let editor = editor_with_open_and_secret(dir.path());
    let out = execute_kb_links_to(
        &editor,
        &serde_json::json!({"id": "target:t"}),
        Some("ollama"),
    )
    .unwrap();
    let links = parse(&out);
    let s = links
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["src"] == "secret:s")
        .unwrap_or_else(|| panic!("a local provider is not filtered: {out}"));
    assert_eq!(s["title"], "Hushhush Title");
    assert_eq!(s["instance"], "Secret");
}

#[test]
fn kb_get_names_the_source_file_or_null() {
    let dir = tempfile::tempdir().unwrap();
    let editor = editor_with_open_and_secret(dir.path());
    let with_file = parse(&execute_kb_get(&editor, &serde_json::json!({"id": "open:a"})).unwrap());
    assert_eq!(
        with_file["source_file"],
        dir.path().join("open-a.org").to_string_lossy().as_ref()
    );
    let scoped = parse(
        &execute_kb_get(&editor, &serde_json::json!({"id": "open:b", "kb": "Open"})).unwrap(),
    );
    assert_eq!(
        scoped["source_file"],
        dir.path().join("open-b.org").to_string_lossy().as_ref()
    );
    let without = parse(&execute_kb_get(&editor, &serde_json::json!({"id": "target:t"})).unwrap());
    assert!(
        without.get("source_file").is_some_and(|v| v.is_null()),
        "a node with no file says null, not nothing: {without}"
    );
}

#[test]
fn kb_get_does_not_name_a_detached_kbs_stale_archive() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("old.org");
    std::fs::write(&file, "* old").unwrap();
    // The store records the file as imported: without that the guard claims
    // nothing, and this test would pass on a KB that imported nothing.
    let mut editor =
        crate::tool_impls::stale_archive::test_support::editor_with_detached_kb_recording(
            dir.path(),
            &[&file],
        );
    let mut kb = mae_core::KnowledgeBase::new();
    kb.insert(node("old:n", "Old", "body", mae_kb::NodeSource::Manual).with_source_file(&file));
    editor.kb.instances.insert("uuid-Detached".into(), kb);
    assert!(
        crate::tool_impls::stale_archive::refuse_read(&editor, &file.to_string_lossy(), "t")
            .is_some(),
        "fixture: file_read must refuse this file"
    );
    let v = parse(&execute_kb_get(&editor, &serde_json::json!({"id": "old:n"})).unwrap());
    assert!(
        v.get("source_file").is_some_and(|f| f.is_null()),
        "an archive file_read refuses is not the node's source: {v}"
    );
}

mod file_read_range {
    use super::*;
    use crate::tool_impls::execute_file_read;

    fn five_lines() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.txt");
        std::fs::write(&p, "one\ntwo\nthree\nfour\nfive\n").unwrap();
        let s = p.to_string_lossy().into_owned();
        (dir, s)
    }

    #[test]
    fn offset_and_limit_select_a_numbered_range() {
        let (_d, p) = five_lines();
        let out = execute_file_read(
            &Editor::new(),
            &serde_json::json!({"path": p, "offset": 2, "limit": 2}),
        )
        .unwrap();
        assert_eq!(out, "   2 | two\n   3 | three\n");
    }

    #[test]
    fn offset_alone_reads_to_the_end_and_no_range_reads_everything() {
        let (_d, p) = five_lines();
        let tail = execute_file_read(&Editor::new(), &serde_json::json!({"path": p, "offset": 5}))
            .unwrap();
        assert_eq!(tail, "   5 | five\n");
        let all = execute_file_read(&Editor::new(), &serde_json::json!({"path": p})).unwrap();
        assert_eq!(all.lines().count(), 5);
    }

    #[test]
    fn an_offset_past_the_end_is_an_empty_answer_that_says_why() {
        let (_d, p) = five_lines();
        let out = execute_file_read(&Editor::new(), &serde_json::json!({"path": p, "offset": 6}))
            .unwrap();
        assert!(!out.contains(" | "), "no line may be returned: {out}");
        assert!(
            out.contains("5 line(s)"),
            "the note says how long the file is: {out}"
        );
    }

    #[test]
    fn offset_zero_is_refused_as_not_one_based() {
        let (_d, p) = five_lines();
        let err = execute_file_read(&Editor::new(), &serde_json::json!({"path": p, "offset": 0}))
            .unwrap_err();
        assert!(err.contains("1-based"), "{err}");
    }
}
