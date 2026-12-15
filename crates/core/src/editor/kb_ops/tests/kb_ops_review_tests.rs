//! Checks on change (ADR-121 Amendment 4, E3): a write reports the broken
//! links it introduced, other changes fill the review queue with one notice,
//! and the agent cannot turn the check off.

use super::*;

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn create(editor: &mut Editor, id: &str, body: &str) -> Vec<mae_kb::check::near::NearFinding> {
    let (_, found) = editor
        .kb_write_checked(None, &ids(&[id]), |e| {
            e.kb_create_node(id, id, body, mae_kb::NodeKind::Note)
        })
        .unwrap();
    found
}

/// The write's result names the broken link it introduced, and only that: a
/// second write that leaves an old broken link alone introduces nothing,
/// though the queue still holds it until it is fixed.
#[test]
fn a_write_returns_only_what_it_introduced() {
    let mut editor = Editor::new();
    let first = create(&mut editor, "note:a", "see [[id:note:nowhere][n]]");
    assert_eq!(first.len(), 1);
    assert_eq!(
        (first[0].node_id.as_str(), first[0].target.as_str()),
        ("note:a", "note:nowhere")
    );

    let (_, again) = editor
        .kb_write_checked(None, &ids(&["note:a"]), |e| {
            e.kb_update_node_target(None, "note:a", Some("A"), None, None)
        })
        .unwrap();
    assert!(
        again.is_empty(),
        "an old broken link was blamed on a new write: {again:?}"
    );
    assert_eq!(editor.kb_review_queue().len(), 1);

    // Fixing it empties the queue.
    editor
        .kb_write_checked(None, &ids(&["note:a"]), |e| {
            e.kb_update_node_target(None, "note:a", None, Some("no links now"), None)
        })
        .unwrap();
    assert!(editor.kb_review_queue().is_empty());
}

/// Deleting a node breaks the links written in the nodes that pointed at
/// it: the delete is blamed for those, the case a check of the written node
/// alone misses.
#[test]
fn a_delete_reports_the_links_it_broke_elsewhere() {
    let mut editor = Editor::new();
    create(&mut editor, "note:target", "x");
    create(&mut editor, "note:one", "[[id:note:target][t]]");
    create(&mut editor, "note:two", "also [[id:note:target][t]]");
    let (_, broke) = editor
        .kb_write_checked(None, &ids(&["note:target"]), |e| {
            e.kb_delete_node_target(None, "note:target")
        })
        .unwrap();
    let mut who: Vec<_> = broke.iter().map(|f| f.node_id.as_str()).collect();
    who.sort();
    assert_eq!(who, vec!["note:one", "note:two"]);
}

/// Off means off: no findings, no queue.
#[test]
fn with_the_check_off_nothing_is_reported() {
    let mut editor = Editor::new();
    editor.set_option("kb_check_on_change", "false").unwrap();
    assert!(create(&mut editor, "note:a", "[[id:note:gone][g]]").is_empty());
    assert!(editor.kb_review_queue().is_empty());
}

/// A change the agent did not make: the queue fills, one notification is
/// raised (not one per finding, not again for the same finding), and the
/// `kb-check-findings` hook fires.
#[test]
fn a_change_from_elsewhere_queues_and_notifies_once() {
    let mut editor = Editor::new();
    editor.hooks.add("kb-check-findings", "my-review-fn");
    editor
        .kb_create_node(
            "note:a",
            "A",
            "[[id:note:x][x]] [[id:note:y][y]]",
            mae_kb::NodeKind::Note,
        )
        .unwrap();
    let notices = |e: &Editor| {
        e.notifications
            .active_sorted()
            .iter()
            .filter(|n| n.resolved.is_none() && n.key.as_deref() == Some("kb-review:"))
            .count()
    };
    editor.kb_review_changed(None, &ids(&["note:a"]));
    assert_eq!(editor.kb_review_queue().len(), 2);
    assert_eq!(notices(&editor), 1);
    // The notice names the KB and a count, never a node: notifications are
    // readable by an agent, past the residency filter on the queue.
    assert!(editor.notifications.active_sorted().iter().all(|n| {
        let text = format!("{} {}", n.title, n.body.as_deref().unwrap_or(""));
        !text.contains("note:a") && !text.contains("note:x")
    }));
    assert!(editor
        .pending_hook_evals
        .iter()
        .any(|(h, f)| h == "kb-check-findings" && f == "my-review-fn"));

    let hooks_before = editor.pending_hook_evals.len();
    editor.kb_review_changed(None, &ids(&["note:a"]));
    assert_eq!(
        notices(&editor),
        1,
        "the same findings were announced twice"
    );
    assert_eq!(editor.pending_hook_evals.len(), hooks_before);
}

/// The watcher path end to end: a file edit applied by the drain is checked,
/// and its broken link reaches the queue with the file and line.
#[test]
fn a_file_edit_applied_by_the_watcher_is_checked() {
    let dir = create_test_org_dir();
    let mut editor = Editor::new();
    let _tmp = with_test_dirs(&mut editor);
    editor.set_option("kb_watcher_debounce_ms", "0").unwrap();
    let uuid = editor.kb_register("Checked", dir.path()).unwrap().uuid;
    // A watcher that delivers nothing of its own: the backlog is the input.
    let quiet = tempfile::tempdir().unwrap();
    editor.kb.watchers.insert(
        uuid.clone(),
        mae_kb::watch::OrgDirWatcher::new(quiet.path()).unwrap(),
    );
    let path = dir.path().join("broken.org");
    std::fs::write(
        &path,
        ":PROPERTIES:\n:ID: broken-1\n:END:\n#+title: B\n\nline\n[[id:no-such-node][x]]\n",
    )
    .unwrap();
    editor
        .kb
        .watch_backlog
        .entry(uuid.clone())
        .or_default()
        .push_back(mae_kb::watch::OrgChange::Upserted(path));
    editor.drain_kb_watchers();
    let q = editor.kb_review_queue();
    assert_eq!(q.len(), 1, "{q:?}");
    assert_eq!(q[0].0, "Checked");
    assert_eq!(
        (q[0].1.node_id.as_str(), q[0].1.line),
        ("broken-1", Some(7))
    );
}

/// `:kb-review-queue` shows the queue, one finding per line, and opening it
/// again refreshes the same buffer rather than stacking another.
#[test]
fn the_review_buffer_lists_the_queue_and_is_reused() {
    let mut editor = Editor::new();
    create(&mut editor, "note:a", "[[id:note:gone][g]]");
    editor.dispatch_builtin("kb-review-queue");
    editor.dispatch_builtin("kb-review-queue");
    let bufs: Vec<_> = editor
        .buffers
        .iter()
        .filter(|b| b.name == "*KB Review*")
        .collect();
    assert_eq!(bufs.len(), 1);
    let text = bufs[0].text();
    assert!(text.contains("dangling note:a -> note:gone"), "{text}");
    assert!(bufs[0].read_only);
    let json = editor.kb_review_queue_json(Some("primary"));
    assert_eq!(json["count"], 1);
    assert_eq!(editor.kb_review_queue_json(Some("other"))["count"], 0);
}

/// A deleted node's own findings leave the queue with it, whether the
/// delete was an agent's write or a change from elsewhere.
#[test]
fn a_deleted_nodes_findings_leave_the_queue() {
    let mut editor = Editor::new();
    create(&mut editor, "note:a", "see [[id:note:nowhere][n]]");
    create(&mut editor, "note:b", "see [[id:note:elsewhere][e]]");
    assert_eq!(editor.kb_review_queue().len(), 2);
    editor
        .kb_write_checked(None, &ids(&["note:a"]), |e| {
            e.kb_delete_node_target(None, "note:a")
        })
        .unwrap();
    let left: Vec<_> = editor
        .kb_review_queue()
        .into_iter()
        .map(|(_, f)| f.node_id)
        .collect();
    assert_eq!(left, vec!["note:b".to_string()]);

    editor.kb_delete_node_target(None, "note:b").unwrap();
    editor.kb_review_changed(None, &ids(&["note:b"]));
    assert!(
        editor.kb_review_queue().is_empty(),
        "{:?}",
        editor.kb_review_queue()
    );
}

/// The AI read of the queue leaves out exactly the restricted KB's findings:
/// a registered KB's and the primary's are told apart, either way round.
#[test]
fn the_ai_read_of_the_queue_withholds_exactly_the_restricted_kb() {
    use mae_kb::federation::AiResidency;
    let dir = create_test_org_dir();
    let mut editor = Editor::new();
    let _tmp = with_test_dirs(&mut editor);
    let uuid = editor.kb_register("Open", dir.path()).unwrap().uuid;
    let quiet = tempfile::tempdir().unwrap();
    editor.kb.watchers.insert(
        uuid.clone(),
        mae_kb::watch::OrgDirWatcher::new(quiet.path()).unwrap(),
    );
    let path = dir.path().join("reg.org");
    std::fs::write(
        &path,
        ":PROPERTIES:\n:ID: reg-1\n:END:\n#+title: R\n\n[[id:reg-gone][x]]\n",
    )
    .unwrap();
    editor
        .kb
        .watch_backlog
        .entry(uuid.clone())
        .or_default()
        .push_back(mae_kb::watch::OrgChange::Upserted(path));
    editor.drain_kb_watchers();
    create(&mut editor, "note:prim", "[[id:note:prim-gone][y]]");

    let seen = |e: &Editor, provider: Option<&str>| -> Vec<String> {
        let v = e.kb_review_queue_json_for_ai(None, provider);
        let mut kbs: Vec<String> = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kb"].as_str().unwrap().to_string())
            .collect();
        kbs.sort();
        kbs
    };
    assert_eq!(seen(&editor, Some("claude")), vec!["Open", "primary"]);

    editor.kb.registry.primary_ai_residency = AiResidency::LocalModelsOnly;
    assert_eq!(seen(&editor, Some("claude")), vec!["Open"]);
    assert_eq!(seen(&editor, Some("ollama")), vec!["Open", "primary"]);

    editor.kb.registry.primary_ai_residency = AiResidency::Open;
    editor.kb.registry.find_mut("Open").unwrap().ai_residency = AiResidency::LocalModelsOnly;
    assert_eq!(seen(&editor, None), vec!["primary"]);

    // A registered KB named "primary" is not the primary: renamed so, and
    // restricted, its findings stay withheld while the real primary's show.
    editor.kb.registry.find_mut("Open").unwrap().name = "primary".to_string();
    let v = editor.kb_review_queue_json_for_ai(None, Some("claude"));
    let nodes: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["node_id"].as_str().unwrap())
        .collect();
    assert_eq!(nodes, vec!["note:prim"], "{v}");
}

/// A write that removes an anchor breaks the links to it, and its linker,
/// now out of scope, is checked again rather than having its other findings
/// cleared unchecked.
#[test]
fn removing_an_anchor_reports_its_linkers_and_keeps_their_other_findings() {
    let mut editor = Editor::new();
    let holder = "* Part\n:PROPERTIES:\n:ID: anc:part\n:END:\ntext\n";
    create(&mut editor, "note:holder", holder);
    create(
        &mut editor,
        "note:linker",
        "[[id:anc:part][p]] and [[id:note:old-gone][o]]",
    );
    let queued = |e: &Editor| -> Vec<(String, String)> {
        let mut v: Vec<_> = e
            .kb_review_queue()
            .into_iter()
            .map(|(_, f)| (f.node_id, f.target))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        queued(&editor),
        vec![("note:linker".into(), "note:old-gone".into())]
    );
    let (_, broke) = editor
        .kb_write_checked(None, &ids(&["note:holder"]), |e| {
            e.kb_update_node_target(None, "note:holder", None, Some("no anchor now"), None)
        })
        .unwrap();
    let broke: Vec<_> = broke
        .iter()
        .map(|f| (f.node_id.as_str(), f.target.as_str()))
        .collect();
    assert_eq!(broke, vec![("note:linker", "anc:part")]);
    assert_eq!(
        queued(&editor),
        vec![
            ("note:linker".into(), "anc:part".into()),
            ("note:linker".into(), "note:old-gone".into()),
        ]
    );
}
