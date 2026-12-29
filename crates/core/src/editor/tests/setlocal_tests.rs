use super::*;

/// Every option `:setlocal` can set can also be toggled (booleans) and queried.
/// Driven from the registry, so a new buffer-local option is covered without
/// editing a list here.
#[test]
fn every_buffer_local_option_can_be_toggled_and_queried() {
    // One editor, its overrides cleared per option: `:setlocal` changes no
    // global value, and building an editor per option is slow.
    let mut editor = Editor::new();
    let names: Vec<String> = editor
        .option_registry
        .list()
        .iter()
        .map(|d| d.name.to_string())
        .collect();
    let mut local = 0;
    for name in names {
        // Registry entries without a global value cannot be buffer-local.
        let Some((global, def)) = editor.get_option(&name) else {
            continue;
        };
        let is_bool = def.kind == crate::options::OptionKind::Bool;
        let value = if is_bool { global.as_str() } else { "> " };
        if editor.set_local_option(&name, value).is_err() {
            continue;
        }
        local += 1;
        let idx = editor.active_buffer_idx();
        editor.buffers[idx].local_options = Default::default();

        editor.execute_command(&format!("setlocal {name}?"));
        assert!(
            editor.status_msg.contains("no buffer-local override"),
            "{name}: {}",
            editor.status_msg
        );

        if is_bool {
            editor.execute_command(&format!("setlocal {name}!"));
            let flipped = global != "true";
            assert_eq!(
                editor.status_msg,
                format!("{name} = {flipped} (buffer-local)")
            );
            editor.execute_command(&format!("setlocal {name}!"));
            assert_eq!(
                editor.status_msg,
                format!("{name} = {} (buffer-local)", !flipped)
            );
        } else {
            editor.execute_command(&format!("setlocal {name} {value}"));
        }

        editor.execute_command(&format!("setlocal {name}?"));
        assert!(
            editor.status_msg.starts_with(&format!("{name} = "))
                && editor.status_msg.ends_with("(buffer-local)"),
            "{name}: {}",
            editor.status_msg
        );
    }
    assert!(local >= 9, "only {local} buffer-local options found");
}
