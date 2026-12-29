use super::*;

/// `:e`, `:w`, `:saveas`, `:rename` and `:copy` resolve `~` to the home
/// directory, as a shell would.
#[test]
fn ex_file_commands_expand_the_home_directory() {
    let _lock = mae_effect_sandbox::lock_env();
    let home = std::env::temp_dir().join(format!("mae-tilde-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("open.txt"), "from home\n").unwrap();
    let previous = std::env::var_os("HOME");
    std::env::set_var("HOME", &home);

    let mut editor = Editor::new();
    editor.execute_command("e ~/open.txt");
    let opened = editor.buffers[editor.active_buffer_idx()].text();
    editor.execute_command("w ~/written.txt");
    let written = home.join("written.txt").exists();
    editor.execute_command("saveas ~/saved.txt");
    let saved = home.join("saved.txt").exists();
    editor.execute_command("copy ~/copied.txt");
    let copied = home.join("copied.txt").exists();
    editor.execute_command("rename ~/renamed.txt");
    let renamed = home.join("renamed.txt").exists() && !home.join("copied.txt").exists();

    match previous {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    std::fs::remove_dir_all(&home).unwrap();

    assert_eq!(opened, "from home\n", "e");
    assert!(written, "w");
    assert!(saved, "saveas");
    assert!(copied, "copy");
    assert!(renamed, "rename: {}", editor.status_msg);
}
