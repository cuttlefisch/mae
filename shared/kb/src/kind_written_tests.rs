//! ADR-114 D1: a node's kind is kept as written. Before this, every CRDT
//! write set the kind from `NodeKind`'s lossy 14-value enum, so a domain
//! kind (`procedimiento`) or another case (`Task`) became `note` in the
//! node's document on the next editor write, and the overwrite replicated
//! to the daemon and every peer.

use super::*;
use mae_sync::kb::KbNodeDoc;

const ID: &str = "proc:backup";

/// A node document as the daemon's seed path writes it: the kind as written.
fn daemon_doc(kind: &str) -> KbNodeDoc {
    let mut d = KbNodeDoc::new_with_client_id(ID, "Backup", "Steps.\n", &[], 10);
    let _ = d.set_kind(Some(kind));
    // With a source, so a node read from it carries the document's source
    // rather than a caller's fallback, and a no-op save is really a no-op.
    let _ = d.set_source(Some(NodeSource::Federation.as_str()));
    d
}

/// The editor's copy of the node as it reads it from a store row: the row
/// holds only the enum's spelling, so the node carries no written kind.
fn row_loaded(doc: &KbNodeDoc) -> Node {
    let mut n = Node::new(
        ID,
        doc.title(),
        NodeKind::from_str_lossy(&doc.kind().unwrap()),
        doc.body(),
    );
    n.crdt_doc = Some(doc.encode_state());
    n
}

/// Three peers on one lineage: the daemon, the editor, and another peer.
/// The editor edits the title through the one write path's CRDT step
/// (`upsert_with_crdt`); its update reaches the other two.
fn editor_edits_title(daemon: &mut KbNodeDoc, peer: &mut KbNodeDoc, node: Node) -> KbNodeDoc {
    let mut kb = KnowledgeBase::new();
    let mut n = node;
    n.title = "Backup, revised".into();
    let update = kb.upsert_with_crdt(n, 20).expect("the node is stored");
    daemon.apply_update(&update).unwrap();
    peer.apply_update(&update).unwrap();
    KbNodeDoc::from_bytes(&kb.get(ID).unwrap().crdt_doc.clone().unwrap()).unwrap()
}

#[test]
fn a_domain_kind_survives_an_editor_write_on_three_peers() {
    for kind in ["procedimiento", "Task", "Concept", "paso_de_control"] {
        for from_row in [true, false] {
            let mut daemon = daemon_doc(kind);
            let mut peer =
                KbNodeDoc::from_bytes_with_client_id(&daemon.encode_state(), 30).unwrap();
            let node = if from_row {
                row_loaded(&daemon)
            } else {
                let mut n = Node::from_crdt_doc(&daemon, NodeKind::Note, NodeSource::Federation);
                n.crdt_doc = Some(daemon.encode_state());
                n
            };
            let editor = editor_edits_title(&mut daemon, &mut peer, node);
            for (who, d) in [("daemon", &daemon), ("peer", &peer), ("editor", &editor)] {
                assert_eq!(
                    d.title(),
                    "Backup, revised",
                    "{who}: the edit itself arrived"
                );
                assert_eq!(
                    d.kind().as_deref(),
                    Some(kind),
                    "{who}, kind {kind:?}, node from a {} : the kind as written",
                    if from_row { "store row" } else { "document" }
                );
            }
        }
    }
}

#[test]
fn an_explicit_kind_change_is_written() {
    // To an enum kind: the editor's code assigns `kind`.
    let mut daemon = daemon_doc("procedimiento");
    let mut peer = KbNodeDoc::from_bytes_with_client_id(&daemon.encode_state(), 30).unwrap();
    let mut n = row_loaded(&daemon);
    n.kind = NodeKind::Task;
    let editor = editor_edits_title(&mut daemon, &mut peer, n);
    for d in [&daemon, &peer, &editor] {
        assert_eq!(d.kind().as_deref(), Some("task"));
    }

    // To another written kind.
    let mut daemon = daemon_doc("procedimiento");
    let mut peer = KbNodeDoc::from_bytes_with_client_id(&daemon.encode_state(), 30).unwrap();
    let mut n = Node::from_crdt_doc(&daemon, NodeKind::Note, NodeSource::Federation);
    n.crdt_doc = Some(daemon.encode_state());
    n.set_kind_written("paso");
    let editor = editor_edits_title(&mut daemon, &mut peer, n);
    for d in [&daemon, &peer, &editor] {
        assert_eq!(d.kind().as_deref(), Some("paso"));
    }
}

#[test]
fn an_unchanged_kind_writes_no_kind_op() {
    // Saving a node whose kind did not change must not touch the kind at
    // all: a no-op set still costs an op every peer applies. Both kinds of
    // editor node: one read from a store row (no written kind) and one read
    // from the document (its written kind, equal to the document's).
    for from_row in [true, false] {
        let daemon = daemon_doc("procedimiento");
        let n = if from_row {
            row_loaded(&daemon)
        } else {
            let mut n = Node::from_crdt_doc(&daemon, NodeKind::Note, NodeSource::Federation);
            n.crdt_doc = Some(daemon.encode_state());
            assert_eq!(n.kind_written.as_deref(), Some("procedimiento"));
            n
        };
        let mut kb = KnowledgeBase::new();
        let before = daemon.state_vector();
        let update = kb.upsert_with_crdt(n, 20).unwrap();
        let mut probe = KbNodeDoc::from_bytes(&daemon.encode_state()).unwrap();
        probe.apply_update(&update).unwrap();
        assert_eq!(
            probe.state_vector(),
            before,
            "from a {}: nothing changed, nothing written",
            if from_row { "row" } else { "document" }
        );
    }
}

#[test]
fn a_new_document_minted_from_text_carries_the_written_kind() {
    let text =
        ":PROPERTIES:\n:ID: proc:wipe\n:KIND: Procedimiento\n:END:\n#+title: Wipe\n\nSteps.\n";
    let parsed = crate::org_ingest::parse_file(text);
    let node = parsed
        .nodes
        .into_iter()
        .find(|n| n.id == "proc:wipe")
        .unwrap();
    assert_eq!(node.kind, NodeKind::Note, "the enum is still derived");
    assert_eq!(node.kind_str(), "Procedimiento");
    let doc = node.to_crdt_doc().unwrap();
    assert_eq!(doc.kind().as_deref(), Some("Procedimiento"));
}

#[test]
fn the_org_round_trip_keeps_the_written_kind() {
    let node =
        Node::new("proc:x", "X", NodeKind::Note, "Body.\n").with_kind_written("procedimiento");
    let org = crate::export::node_to_org(&node);
    assert!(org.contains(":KIND: procedimiento\n"), "{org}");
    // The node buffer reads its text back through the legacy parser.
    let back = crate::org::parse_org(&org).unwrap();
    assert_eq!(back.kind_str(), "procedimiento");
    // A node read from a document carries the document's written kind to
    // every text surface, the node buffer's included.
    let from_doc = Node::from_crdt_doc(
        &daemon_doc("procedimiento"),
        NodeKind::Note,
        NodeSource::Federation,
    );
    assert!(crate::export::node_to_org(&from_doc).contains(":KIND: procedimiento\n"));
    let mut applied = Node::new(ID, "", NodeKind::Note, "");
    applied.apply_crdt_doc(&daemon_doc("Task"));
    assert_eq!(
        applied.kind,
        NodeKind::Note,
        "`Task` is not the enum's `task`"
    );
    assert_eq!(applied.kind_str(), "Task");
    // And an enum kind is still written as itself.
    let plain = Node::new("c:y", "Y", NodeKind::Concept, "B.\n");
    assert!(crate::export::node_to_org(&plain).contains(":KIND: concept\n"));
}

#[test]
fn a_node_without_a_kind_is_written_as_note_never_as_empty() {
    // Found by running the damage audit on real stores: a node with no
    // `:KIND:` reached `with_kind_written("")`, so its written kind was ""
    // and a minted document or an export would have carried an empty kind.
    let text = ":PROPERTIES:\n:ID: n:plain\n:END:\n#+title: Plain\n\nBody.\n";
    let node = crate::org_ingest::parse_file(text)
        .nodes
        .into_iter()
        .find(|n| n.id == "n:plain")
        .unwrap();
    assert_eq!(node.kind, NodeKind::Note);
    assert_eq!(
        node.kind_written.as_deref(),
        Some("note"),
        "known: no kind is note"
    );
    assert_eq!(node.kind_str(), "note");
    assert_eq!(node.to_crdt_doc().unwrap().kind().as_deref(), Some("note"));
    assert!(crate::export::node_to_org(&node).contains(":KIND: note\n"));
    for blank in ["", " ", "\t"] {
        assert_eq!(
            Node::new("b", "B", NodeKind::Task, "")
                .with_kind_written(blank)
                .kind_str(),
            "note"
        );
    }
}

#[test]
fn kind_str_follows_a_direct_assignment_of_kind() {
    let mut n = Node::new("a", "A", NodeKind::Note, "").with_kind_written("procedimiento");
    assert_eq!(n.kind_str(), "procedimiento");
    n.kind = NodeKind::Lesson;
    assert_eq!(
        n.kind_str(),
        "lesson",
        "a stale written kind never overrides an assignment"
    );
    let w = Node::new("b", "B", NodeKind::Note, "").with_kind_written("task");
    assert_eq!(w.kind, NodeKind::Task);
    assert_eq!(
        w.kind_written.as_deref(),
        Some("task"),
        "a written kind is known even when it is the enum's spelling"
    );
}

/// Review finding: a node read from a store row does not know its kind, so a
/// change from a domain kind back to the enum it resolves to (`procedimiento`
/// to `note`, `Task` to `task`) looked like no change and was dropped. Once
/// the write path learns the kind from the document, and a written kind is
/// known even when it is the enum's spelling, the change is written.
#[test]
fn a_change_back_to_the_enum_kind_a_domain_kind_resolves_to_is_written() {
    for (from, to) in [
        ("procedimiento", "note"),
        ("Task", "task"),
        ("Concept", "note"),
    ] {
        for hydrate in [true, false] {
            let mut daemon = daemon_doc(from);
            let mut peer =
                KbNodeDoc::from_bytes_with_client_id(&daemon.encode_state(), 30).unwrap();
            let mut n = row_loaded(&daemon);
            if hydrate {
                n.hydrate_kind_from_doc();
                assert_eq!(n.kind_str(), from, "the document's kind, learned");
            }
            n.set_kind_written(to);
            let editor = editor_edits_title(&mut daemon, &mut peer, n);
            for d in [&daemon, &peer, &editor] {
                assert_eq!(
                    d.kind().as_deref(),
                    Some(to),
                    "{from} -> {to}, hydrated: {hydrate}"
                );
            }
        }
    }
}

#[test]
fn hydration_learns_an_unknown_kind_from_the_document_and_never_overrides_a_known_one() {
    let doc = daemon_doc("procedimiento");
    let mut unknown = row_loaded(&doc);
    assert_eq!(unknown.kind_str(), "note", "the row's enum");
    unknown.hydrate_kind_from_doc();
    assert_eq!(unknown.kind_str(), "procedimiento");

    let mut known = row_loaded(&doc);
    known.set_kind_written("paso");
    known.hydrate_kind_from_doc();
    assert_eq!(known.kind_str(), "paso", "an edit already in hand wins");

    let mut no_doc = Node::new("x", "X", NodeKind::Note, "");
    no_doc.hydrate_kind_from_doc();
    assert_eq!(no_doc.kind_written, None);
}
