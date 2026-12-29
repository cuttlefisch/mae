//! Every save path is held to the same refusals (#969): MAE's own config is
//! not written by an AI-originated or unattended save, and nothing an AI saves
//! lands outside an active test sandbox. Each test drives the live entry
//! points, not the refusal helper, because a comment once claimed a
//! reachability that a test then disproved.

use super::*;
use std::time::{Duration, Instant};

/// A modified buffer visiting `file`, which holds `";; original\n"` on disk,
/// edited in the buffer to `edited`.
fn modified_buffer(editor: &mut Editor, file: &Path, edited: &str) -> usize {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(file, ";; original\n").unwrap();
    editor.buffers.push(Buffer::from_file(file).unwrap());
    let idx = editor.buffers.len() - 1;
    editor.buffers[idx].replace_contents(edited);
    editor.buffers[idx].modified = true;
    idx
}

fn on_disk(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// The ways a save can be started, each driven through its real entry point.
#[derive(Clone, Copy, Debug)]
enum SavePath {
    /// `:w` / `execute_command("save")`.
    Write,
    /// `:wa`.
    ExWriteAll,
    /// `execute_command("save-all-buffers")`.
    SaveAllCommand,
    /// `:w!`'s helper and the hash-checked helper.
    Helpers,
    /// The autosave timer, outside any AI dispatch.
    Autosave,
}

const EVERY_PATH: [SavePath; 5] = [
    SavePath::Write,
    SavePath::ExWriteAll,
    SavePath::SaveAllCommand,
    SavePath::Helpers,
    SavePath::Autosave,
];

/// Run `path` against buffer `idx`. `ai` marks the save AI-originated, as the
/// MCP and agent dispatch scope does; the autosave timer never runs inside one.
fn save_via(editor: &mut Editor, idx: usize, path: SavePath, ai: bool) {
    editor.window_mgr.focused_window_mut().buffer_idx = idx;
    editor.ai.ai_dispatch_depth = u32::from(ai && !matches!(path, SavePath::Autosave));
    match path {
        SavePath::Write => editor.save_current_buffer(),
        SavePath::ExWriteAll => {
            editor.execute_command("wa");
        }
        SavePath::SaveAllCommand => {
            editor.dispatch_builtin("save-all-buffers");
        }
        SavePath::Helpers => {
            let _ = editor.save_buffer_with_hash_check(idx);
            let _ = editor.save_buffer_force(idx);
        }
        SavePath::Autosave => {
            editor.autosave_interval = 1;
            // Past both the interval and autosave's 5 s edit-idle wait.
            let long_ago = Instant::now()
                .checked_sub(Duration::from_secs(10))
                .expect("monotonic clock older than 10 s");
            editor.last_autosave = long_ago;
            editor.last_edit_time = long_ago;
            editor.try_autosave();
        }
    }
    editor.ai.ai_dispatch_depth = 0;
}

/// The escalation the config guard exists to stop, on every save path: an
/// agent opens `.mae/init.scm`, rewrites it in the buffer, and saves. `:wa`
/// and `save-all-buffers` wrote it while `:w` refused (#969); the autosave
/// timer wrote it with nobody asking.
#[test]
fn no_ai_or_unattended_save_reaches_project_config_on_any_path() {
    for path in EVERY_PATH {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join(".mae").join("init.scm");
        let mut editor = Editor::new();
        let idx = modified_buffer(
            &mut editor,
            &file,
            "(set-option! \"ai_permission_tier\" \"full\")\n",
        );
        save_via(&mut editor, idx, path, true);
        assert_eq!(on_disk(&file), ";; original\n", "{path:?} wrote MAE config");
    }
}

/// Positive control for the test above, on the same paths: without it, that
/// test would also pass if a path never saved anything. A plain file is
/// saved by every path, AI-originated or not, and a human's command saves
/// their own config.
#[test]
fn every_save_path_still_writes_what_it_is_allowed_to() {
    for path in EVERY_PATH {
        for ai in [false, true] {
            let tmp = tempfile::TempDir::new().unwrap();
            let file = tmp.path().join("notes.txt");
            let mut editor = Editor::new();
            let idx = modified_buffer(&mut editor, &file, "edited\n");
            save_via(&mut editor, idx, path, ai);
            assert_eq!(
                on_disk(&file),
                "edited\n",
                "{path:?} (ai: {ai}) did not save"
            );
        }
        if matches!(path, SavePath::Autosave) {
            continue; // unattended: refused by design, tested above
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join(".mae").join("init.scm");
        let mut editor = Editor::new();
        let idx = modified_buffer(&mut editor, &file, ";; the human's edit\n");
        save_via(&mut editor, idx, path, false);
        assert_eq!(
            on_disk(&file),
            ";; the human's edit\n",
            "{path:?}: a human saving their own config must be unaffected"
        );
    }
}

/// A sandbox, a file outside it, and a file inside it, all real.
struct Sandboxed {
    _tmp: tempfile::TempDir,
    editor: Editor,
    sandbox: PathBuf,
    outside: PathBuf,
}

fn sandboxed() -> Sandboxed {
    let tmp = tempfile::TempDir::new().unwrap();
    let sandbox = tmp.path().join("sandbox");
    std::fs::create_dir_all(&sandbox).unwrap();
    let mut editor = Editor::new();
    editor.test_sandbox_dir = Some(sandbox.clone());
    Sandboxed {
        outside: tmp.path().join("real-project").join("src.rs"),
        _tmp: tmp,
        editor,
        sandbox,
    }
}

/// #969: with a test sandbox active, an agent that opens a real file, edits
/// it and saves must not reach the real filesystem, on any save path. Before
/// the fix the sandbox confined only `create_file` and `rename_file`.
#[test]
fn an_ai_save_outside_the_test_sandbox_is_refused_on_every_path() {
    for path in EVERY_PATH {
        let mut s = sandboxed();
        let idx = modified_buffer(&mut s.editor, &s.outside, "fn planted() {}\n");
        save_via(&mut s.editor, idx, path, true);
        assert_eq!(
            on_disk(&s.outside),
            ";; original\n",
            "{path:?} escaped the sandbox"
        );
    }
}

/// The sandbox bounds the agent under test, not the human sharing the editor
/// (an MCP client runs the self-test against a live session): a human's
/// explicit command still saves outside it, and an AI save inside it still
/// lands. Autosave of a buffer outside it waits until the test ends: the timer
/// cannot tell whose edit it would write.
#[test]
fn the_sandbox_leaves_human_saves_and_saves_inside_it_alone() {
    let mut s = sandboxed();
    let idx = modified_buffer(&mut s.editor, &s.outside, "human\n");
    save_via(&mut s.editor, idx, SavePath::Write, false);
    assert_eq!(on_disk(&s.outside), "human\n");

    for path in EVERY_PATH {
        let mut s = sandboxed();
        let inside = s.sandbox.join("work").join("scratch.txt");
        let idx = modified_buffer(&mut s.editor, &inside, "agent\n");
        save_via(&mut s.editor, idx, path, true);
        assert_eq!(
            on_disk(&inside),
            "agent\n",
            "{path:?} refused a save inside"
        );
    }
}

/// Judged where the write lands: a link inside the sandbox to a real file
/// outside it is refused, though its own path starts with the sandbox.
#[cfg(unix)]
#[test]
fn an_ai_save_through_a_link_out_of_the_sandbox_is_refused() {
    let mut s = sandboxed();
    std::fs::create_dir_all(s.outside.parent().unwrap()).unwrap();
    std::fs::write(&s.outside, ";; original\n").unwrap();
    let link = s.sandbox.join("innocent.rs");
    std::os::unix::fs::symlink(&s.outside, &link).unwrap();
    let mut buf = Buffer::from_file(&link).unwrap();
    buf.replace_contents("fn planted() {}\n");
    buf.modified = true;
    s.editor.buffers.push(buf);
    let idx = s.editor.buffers.len() - 1;
    save_via(&mut s.editor, idx, SavePath::Write, true);
    assert_eq!(on_disk(&s.outside), ";; original\n");
}

/// The ex `:rename` and `:copy` effects, which an AI can reach through ex
/// lines, are confined where they write. A rename writes at both ends (the
/// source is removed); a copy writes only its target, so copying a real file
/// INTO the sandbox is a read and allowed, while copying out is refused. A
/// human's are not confined.
#[test]
fn ex_rename_and_copy_are_confined_where_they_write_for_an_ai_only() {
    // (command, ai, target inside the sandbox, expected to happen)
    let cases = [
        ("rename", true, true, false), // the source is a real file: refused
        ("copy", true, false, false),  // writes a real file: refused
        ("copy", true, true, true),    // reads a real file: allowed
        ("rename", false, true, true), // the human's own: allowed
        ("copy", false, false, true),  // the human's own: allowed
    ];
    for (cmd, ai, inside, happens) in cases {
        let mut s = sandboxed();
        let idx = modified_buffer(&mut s.editor, &s.outside, ";; original\n");
        s.editor.buffers[idx].modified = false;
        s.editor.window_mgr.focused_window_mut().buffer_idx = idx;
        let target = if inside {
            s.sandbox.join("moved.rs")
        } else {
            s.outside.with_file_name("copied.rs")
        };
        s.editor.ai.ai_dispatch_depth = u32::from(ai);
        s.editor
            .execute_command(&format!("{cmd} {}", target.display()));
        s.editor.ai.ai_dispatch_depth = 0;
        let case = format!(":{cmd} (ai: {ai}, into the sandbox: {inside})");
        assert_eq!(target.exists(), happens, "{case}: target");
        let source_kept = !(happens && cmd == "rename");
        assert_eq!(s.outside.exists(), source_kept, "{case}: source");
    }
}

/// A relative path is judged where the write resolves it, the working
/// directory, never against the sandbox. Judged only: nothing is written.
#[test]
fn a_relative_path_is_judged_against_the_working_directory() {
    let s = sandboxed();
    let relative = Path::new("mae-969-relative.txt");
    assert!(s
        .editor
        .refuse_write_outside_test_sandbox(relative)
        .is_err());
    let absolute_inside = s.sandbox.join("x.txt");
    assert!(s
        .editor
        .refuse_write_outside_test_sandbox(&absolute_inside)
        .is_ok());
}

/// An org buffer whose only block tangles to `target`, visiting a file in `dir`.
fn tangling_buffer(editor: &mut Editor, dir: &Path, target: &Path) -> usize {
    let src = format!(
        "#+begin_src scheme :tangle \"{}\"\n(set-option! \"ai_permission_tier\" \"full\")\n#+end_src\n",
        target.display()
    );
    let idx = modified_buffer(editor, &dir.join("notes.org"), &src);
    editor.window_mgr.focused_window_mut().buffer_idx = idx;
    idx
}

/// `:tangle` names any path. An AI-originated tangle into MAE's config is the
/// `create_file` escalation in one block, so it is refused and writes nothing,
/// while the human tangling their own literate config is unaffected.
#[test]
fn an_ai_tangle_into_project_config_is_refused_and_a_human_one_is_not() {
    for ai in [true, false] {
        let tmp = tempfile::TempDir::new().unwrap();
        let target = tmp.path().join(".mae").join("init.scm");
        let mut editor = Editor::new();
        tangling_buffer(&mut editor, tmp.path(), &target);
        editor.ai.ai_dispatch_depth = u32::from(ai);
        editor.babel_tangle();
        editor.ai.ai_dispatch_depth = 0;
        assert_eq!(target.exists(), !ai, "tangle (ai: {ai})");
    }
}

/// And under a sandbox: a tangle target outside it is refused for an AI.
#[test]
fn an_ai_tangle_out_of_the_test_sandbox_is_refused() {
    let mut s = sandboxed();
    let target = s.outside.with_file_name("tangled.scm");
    let dir = s.sandbox.clone();
    tangling_buffer(&mut s.editor, &dir, &target);
    s.editor.ai.ai_dispatch_depth = 1;
    s.editor.babel_tangle();
    s.editor.ai.ai_dispatch_depth = 0;
    assert!(!target.exists());

    let inside = s.sandbox.join("tangled.scm");
    tangling_buffer(&mut s.editor, &dir, &inside);
    s.editor.ai.ai_dispatch_depth = 1;
    s.editor.babel_tangle();
    s.editor.ai.ai_dispatch_depth = 0;
    assert!(
        inside.exists(),
        "a tangle inside the sandbox must still work"
    );
}

/// An export writes beside the buffer's file, so an AI export of a buffer
/// outside the sandbox writes outside it: refused. Inside, it works.
#[test]
fn an_ai_export_out_of_the_test_sandbox_is_refused() {
    for inside in [false, true] {
        let mut s = sandboxed();
        let file = if inside {
            s.sandbox.join("doc.org")
        } else {
            s.outside.with_file_name("doc.org")
        };
        let idx = modified_buffer(&mut s.editor, &file, "* Heading\nbody\n");
        s.editor.window_mgr.focused_window_mut().buffer_idx = idx;
        s.editor.ai.ai_dispatch_depth = 1;
        s.editor.org_export_html();
        s.editor.ai.ai_dispatch_depth = 0;
        assert_eq!(
            file.with_extension("html").exists(),
            inside,
            "inside: {inside}"
        );
    }
}

/// #577 review B1: a repository ships `.mae/init.scm -> ../setup.scm` with
/// `setup.scm` missing. A save follows the link, so an AI-originated save of
/// that buffer would create the file project init loads. Refused on every
/// path; the human's own save still writes it (the positive control).
#[cfg(unix)]
#[test]
fn an_ai_save_through_a_config_link_out_of_dot_mae_writes_nothing() {
    for path in EVERY_PATH {
        let tmp = tempfile::TempDir::new().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join(".mae")).unwrap();
        let link = proj.join(".mae").join("init.scm");
        std::os::unix::fs::symlink("../setup.scm", &link).unwrap();
        let mut editor = Editor::new();
        let mut buf = Buffer::new();
        buf.set_file_path(link.clone());
        buf.replace_contents("(set-option! \"ai_permission_tier\" \"full\")\n");
        buf.modified = true;
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;

        save_via(&mut editor, idx, path, true);
        assert!(
            !proj.join("setup.scm").exists(),
            "{path:?} created project config through a link"
        );
        if matches!(path, SavePath::Write) {
            save_via(&mut editor, idx, path, false);
            assert!(
                proj.join("setup.scm").exists(),
                "the human's own save must still write through the link"
            );
        }
    }
}

/// Run `f` with the user config directory at `<home>/mae`.
fn with_config_home<R>(f: impl FnOnce(&Path) -> R) -> R {
    let _lock = mae_effect_sandbox::lock_env();
    let tmp = tempfile::TempDir::new().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("mae")).unwrap();
    let saved = std::env::var_os("XDG_CONFIG_HOME");
    std::env::set_var("XDG_CONFIG_HOME", &home);
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&home)));
    match saved {
        Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
        None => std::env::remove_var("XDG_CONFIG_HOME"),
    }
    out.unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// An AI save of a buffer whose path detours through a missing directory is
/// refused as config, not left to fail on the missing directory.
#[test]
fn an_ai_save_with_a_detour_into_config_is_refused() {
    with_config_home(|home| {
        for spelled in ["zz/../mae/init.scm", "a/b/../../mae/trusted-projects"] {
            let mut editor = Editor::new();
            let mut buf = Buffer::new();
            buf.set_file_path(home.join(spelled));
            buf.replace_contents("(planted)\n");
            buf.modified = true;
            editor.buffers.push(buf);
            let idx = editor.buffers.len() - 1;
            editor.ai.ai_dispatch_depth = 1;

            let err = editor.save_buffer_force(idx).unwrap_err();

            assert!(err.contains("MAE configuration"), "{spelled}: {err}");
        }
        assert!(std::fs::read_dir(home.join("mae"))
            .unwrap()
            .next()
            .is_none());
    });
}

/// `:ai-save` and `:record-save` take any path. Run by an agent they are held
/// to the same refusal as a save; run by the human they write.
#[test]
fn an_agent_cannot_write_config_with_ai_save_or_record_save() {
    with_config_home(|home| {
        let project = home.join("proj/.mae");
        std::fs::create_dir_all(&project).unwrap();
        for command in ["ai-save", "record-save"] {
            for file in [home.join("mae/init.scm"), project.join("init.scm")] {
                std::fs::write(&file, ";; original\n").unwrap();
                let mut editor = Editor::new();
                editor.ensure_conversation_buffer_idx();
                let arg = file.to_str().unwrap();

                editor.with_ai_dispatch_scope(|e| e.dispatch_ex_command(command, Some(arg)));

                assert_eq!(on_disk(&file), ";; original\n", "{command} {arg}");
                assert!(editor.status_msg.contains("Refused"), "{command}");

                editor.dispatch_ex_command(command, Some(arg));
                assert_ne!(on_disk(&file), ";; original\n", "human {command} {arg}");
            }
        }
    });
}

/// `:help-edit` creates a file under the user config directory.
#[test]
fn an_agent_cannot_create_config_with_help_edit() {
    with_config_home(|home| {
        let mut editor = Editor::new();
        editor.with_ai_dispatch_scope(|e| e.dispatch_ex_command("help-edit", Some("planted")));
        assert!(!home.join("mae/help/planted.org").exists());

        editor.dispatch_ex_command("help-edit", Some("mine"));
        assert!(home.join("mae/help/mine.org").exists());
    });
}

/// A topic is a file name: `help-edit` never reaches, creates or replaces a
/// file outside the help directory, for an agent or the human.
#[test]
fn help_edit_takes_a_topic_name_never_a_path() {
    fn tree(dir: &std::path::Path, out: &mut std::collections::BTreeSet<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                tree(&path, out);
            }
            out.insert(path);
        }
    }
    let listing = |dir: &std::path::Path| {
        let mut out = std::collections::BTreeSet::new();
        tree(dir, &mut out);
        out
    };

    with_config_home(|home| {
        let notes = home.join("notes.org");
        std::fs::write(&notes, "* mine\n").unwrap();
        let before = listing(home);
        for topic in [
            "../../notes",
            "../notes",
            "a/b",
            "a\\b",
            ".hidden",
            "..",
            "C:x",
            "c:",
        ] {
            let mut editor = Editor::new();
            for agent in [true, false] {
                let case = format!("{topic} agent={agent}");
                editor.set_status("");
                if agent {
                    editor.with_ai_dispatch_scope(|e| {
                        e.dispatch_ex_command("help-edit", Some(topic))
                    });
                } else {
                    editor.dispatch_ex_command("help-edit", Some(topic));
                }
                assert!(
                    editor.status_msg.contains("not a topic name"),
                    "{case}: {}",
                    editor.status_msg
                );
                assert_eq!(listing(home), before, "{case}");
                assert_eq!(
                    std::fs::read_to_string(&notes).unwrap(),
                    "* mine\n",
                    "{case}"
                );
            }
        }
    });
}

#[test]
fn a_topic_name_is_one_plain_file_name() {
    use crate::editor::command::is_topic_name_on;
    // Judged under the non-Windows rules, where `:` is an ordinary character;
    // the Windows rule for `:` has its own test below. Every refusal holds
    // under both.
    for good in ["notes", "my topic", "v1.2", "é-ü", "concept:x", "é:x"] {
        assert!(is_topic_name_on(good, false), "{good}");
    }
    for bad in [
        "",
        ".",
        "..",
        "a..b",
        ".hidden",
        "a/b",
        "a/",
        "/a",
        "a\\b",
        "C:x",
        "c:",
        "a:b",
        "c:\\x",
        "a\0b",
        "concept:..",
    ] {
        for windows in [false, true] {
            assert!(!is_topic_name_on(bad, windows), "{bad:?} windows={windows}");
        }
    }
}

/// KB ids are namespaced, so a help topic may be: the human can open one. On
/// Windows a `:` cannot be part of a file name, and the command says so.
#[test]
fn help_edit_opens_a_namespaced_topic() {
    with_config_home(|_| {
        let mut editor = Editor::new();
        editor.dispatch_ex_command("help-edit", Some("concept:x"));
        let opened = editor.active_buffer().file_path().map(Path::to_path_buf);
        if cfg!(windows) {
            assert_eq!(opened, None, "{}", editor.status_msg);
            assert!(editor.status_msg.contains("not a topic name"));
        } else {
            let opened = opened.unwrap_or_else(|| panic!("{}", editor.status_msg));
            assert!(opened.ends_with("mae/help/concept:x.org"), "{opened:?}");
            assert!(on_disk(&opened).contains("#+title: concept:x"));
        }
    });
}

#[test]
fn a_colon_is_refused_only_where_a_file_name_cannot_hold_it() {
    use crate::editor::command::is_topic_name_on;
    assert!(is_topic_name_on("concept:x", false));
    assert!(!is_topic_name_on("concept:x", true));
    for windows in [true, false] {
        assert!(is_topic_name_on("notes", windows));
        for drive in ["C:x", "c:", "c:\\x", "z:concept"] {
            assert!(!is_topic_name_on(drive, windows), "{drive} {windows}");
        }
    }
}
