//! C1: a private note never leaves this editor for the daemon
//! (`mae_core` `kb_ops::private_outbound`). Oracle: the `CollabCommand`s that
//! reach the channel, i.e. what the daemon would receive. Each case runs on
//! the durable queue and on the in-memory fallback, and pairs the private
//! steps with public ones that must still send, so a drain that sent nothing
//! fails too.

use super::*;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};

const KB_ID: &str = "privkb-collab-7d1e";
const NODE: &str = "priv:n";
const SECRET: &str = "zqxcanaryprivatetoken";

fn editor(durable: bool) -> (Editor, tempfile::TempDir) {
    let tmp = tempfile::TempDir::new().unwrap();
    let mut editor = Editor::new();
    editor.config_dir_override = Some(tmp.path().join("config"));
    editor.data_dir_override = Some(tmp.path().join("data"));
    editor.collab.kb_sync_mode = "on_save".into();
    if durable {
        editor.kb.store = Some(std::sync::Arc::new(
            mae_kb::CozoKbStore::open_mem().unwrap(),
        ));
    }
    let mut coll = KbCollectionDoc::new("privkb", "operator");
    coll.add_node(NODE, "A note");
    let daemon = KbNodeDoc::new_with_client_id(NODE, "A note", "public text\n", &[], 0x5eed);
    handle_collab_event(
        &mut editor,
        CollabEvent::KbJoined {
            kb_id: KB_ID.to_string(),
            collection_state: coll.encode_state(),
            nodes: vec![JoinedNode {
                id: NODE.to_string(),
                bytes: daemon.encode_state(),
                daemon_sv: Some(daemon.state_vector()),
            }],
        },
    );
    editor.collab.status = CollabStatus::Connected { peer_count: 1 };
    (editor, tmp)
}

fn drain(editor: &mut Editor) -> Vec<CollabCommand> {
    let (tx, mut rx) = mpsc::channel(64);
    drain_collab_intents(editor, &tx);
    let mut out = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        out.push(cmd);
    }
    out
}

/// What reached the channel for this KB: `U` an update, `+` a listing, `-` a
/// removal from the manifest, in order.
fn wire(cmds: &[CollabCommand]) -> String {
    cmds.iter()
        .filter_map(|c| match c {
            CollabCommand::KbNodeUpdate { kb_id, .. } if kb_id == KB_ID => Some('U'),
            CollabCommand::KbCollectionNode { kb_id, add, .. } if kb_id == KB_ID => {
                Some(if *add { '+' } else { '-' })
            }
            _ => None,
        })
        .collect()
}

fn carries_secret(cmds: &[CollabCommand]) -> bool {
    cmds.iter().any(|c| match c {
        CollabCommand::KbNodeUpdate { update, .. } => {
            update.windows(SECRET.len()).any(|w| w == SECRET.as_bytes())
        }
        CollabCommand::KbCollectionNode { title, .. } => title.contains(SECRET),
        _ => false,
    })
}

fn set_tags(editor: &mut Editor, body: &str, tags: Vec<String>) {
    editor
        .kb_update_node(NODE, None, Some(body), Some(tags))
        .unwrap();
}

#[test]
fn a_shared_note_made_private_is_held_and_unlisted_then_relisted_when_public() {
    for durable in [true, false] {
        let case = format!("durable={durable}");
        let (mut editor, _d) = editor(durable);

        set_tags(&mut editor, "a public edit\n", vec![]);
        assert_eq!(
            wire(&drain(&mut editor)),
            "U",
            "{case}: a public edit is sent"
        );

        set_tags(
            &mut editor,
            &format!("{SECRET} body\n"),
            vec!["private".into()],
        );
        let sent = drain(&mut editor);
        assert_eq!(
            wire(&sent),
            "-",
            "{case}: taken out of the manifest, not sent"
        );
        assert!(!carries_secret(&sent), "{case}");
        set_tags(
            &mut editor,
            &format!("{SECRET} more\n"),
            vec!["private".into()],
        );
        let sent = drain(&mut editor);
        assert_eq!(
            wire(&sent),
            "",
            "{case}: held, and unlisted once: {sent:#?}"
        );

        set_tags(&mut editor, "public again\n", vec![]);
        let sent = drain(&mut editor);
        let w = wire(&sent);
        assert!(
            w.starts_with("+U"),
            "{case}: listed first, then the held updates: {w}"
        );
        assert!(!w.contains('-'), "{case}: {w}");
        assert_eq!(wire(&drain(&mut editor)), "", "{case}: nothing left queued");
    }
}

/// A note created in the shared KB and made private before the drain runs is
/// never listed nor sent; the same steps without the tag list and send it.
#[test]
fn a_note_created_private_is_never_listed() {
    for durable in [true, false] {
        for private in [true, false] {
            let case = format!("durable={durable} private={private}");
            let (mut editor, _d) = editor(durable);
            let name = editor
                .kb
                .registry
                .find_by_collab_id(KB_ID)
                .unwrap()
                .name
                .clone();
            editor
                .kb_create_node_target(
                    Some(&name),
                    "priv:new",
                    "New",
                    "b\n",
                    mae_kb::NodeKind::Note,
                )
                .unwrap();
            let tags = if private {
                vec!["private".to_string()]
            } else {
                vec![]
            };
            editor
                .kb_update_node("priv:new", None, Some(&format!("{SECRET}\n")), Some(tags))
                .unwrap();
            let sent = drain(&mut editor);
            let w = wire(&sent);
            if private {
                assert_eq!(w, "", "{case}: {sent:#?}");
            } else {
                assert!(w.starts_with('+') && w.contains('U'), "{case}: {w}");
            }
        }
    }
}

/// Sharing an open buffer that holds a private note sends nothing: no
/// `ShareBuffer` and no `ForceSync` reach the channel, and the buffer is not
/// tracked as shared. The same buffer without the tag is shared.
#[test]
fn a_buffer_holding_a_private_note_is_not_shared() {
    for private in [true, false] {
        let case = format!("private={private}");
        let (mut editor, _d) = editor(false);
        let mut buf = mae_core::Buffer::new();
        buf.name = "notes.org".into();
        let tag = if private { " :private:" } else { "" };
        buf.insert_text_at(
            0,
            &format!("* N{tag}\n:PROPERTIES:\n:ID: b\n:END:\n{SECRET}\n"),
        );
        editor.buffers.push(buf);
        for intent in [
            CollabIntent::ShareBuffer {
                buffer_name: "notes.org".into(),
            },
            CollabIntent::ForceSync {
                buffer_name: "notes.org".into(),
            },
        ] {
            editor.collab.pending_intent = Some(intent);
            let sent = drain(&mut editor);
            let out = sent.iter().any(|c| {
                matches!(
                    c,
                    CollabCommand::ShareBuffer { .. } | CollabCommand::ForceSync { .. }
                )
            });
            assert_eq!(out, !private, "{case}: {sent:#?}");
        }
        let idx = editor.find_buffer_by_name("notes.org").unwrap();
        assert_eq!(
            editor.buffers[idx].collab_doc_id.is_some(),
            !private,
            "{case}: tracked as shared"
        );
    }
}
