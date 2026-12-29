use std::path::{Path, PathBuf};

use mae_core::editor::WriteOrigin;
use mae_core::Editor;

pub fn execute_open_file(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let raw_path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'path' argument")?;
    let path = mae_core::file_picker::expand_tilde(raw_path);

    // A detached KB's `.org` file opened as an EDITABLE buffer is both halves of
    // the problem at once: the content shown is stale, and anything typed into
    // it is saved somewhere no ingest reads.
    if let Some(msg) = super::stale_archive::refuse_read(editor, &path, "open_file") {
        return Err(msg);
    }

    // Check if file is already open in a buffer
    let file_path = PathBuf::from(&path);
    if let Some(idx) = editor.buffer_visiting(&file_path) {
        let name = editor.buffers[idx].name.clone();
        editor.display_buffer_for_agent(idx);
        let missing = if file_path.exists() {
            ""
        } else {
            "; the file is not on disk, the buffer holds the text last loaded"
        };
        return Ok(format!(
            "Switched to existing buffer '{}' (already open){}",
            name, missing
        ));
    }

    // Open new buffer. `open_file_non_conversation` returns the real success/failure
    // of the open (ADR-086) — no more deciding outcome by sniffing `status_msg` for
    // the word "Error", which fails open the moment that UI string is reworded.
    let new_idx = editor.open_file_non_conversation(&path)?;
    let target_name = editor.buffers[new_idx].name.clone();
    let line_count = editor.buffers[new_idx].line_count();
    Ok(format!("Opened '{}' ({} lines)", target_name, line_count))
}

pub fn execute_switch_buffer(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'name' argument")?;

    let idx = editor
        .find_buffer_by_name(name)
        .ok_or_else(|| format!("No buffer named '{}'", name))?;

    editor.display_buffer_for_agent(idx);
    Ok(format!("Switched to buffer '{}'", name))
}

pub fn execute_close_buffer(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let idx = if let Some(name) = args.get("name").and_then(|v| v.as_str()) {
        editor
            .find_buffer_by_name(name)
            .ok_or_else(|| format!("No buffer named '{}'", name))?
    } else {
        editor.active_buffer_idx()
    };

    let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

    if editor.buffers[idx].modified && !force {
        return Err(format!(
            "Buffer '{}' has unsaved changes (use force=true to close anyway)",
            editor.buffers[idx].name
        ));
    }

    let name = editor.buffers[idx].name.clone();
    // Switch to this buffer first so kill-buffer acts on it
    editor.switch_to_buffer(idx);
    if force {
        editor.dispatch_builtin("force-kill-buffer");
    } else {
        editor.dispatch_builtin("kill-buffer");
    }
    Ok(format!("Closed buffer '{}'", name))
}

pub fn execute_ai_save(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'path' argument")?;

    let expanded = mae_core::file_picker::expand_tilde(path);
    let p = Path::new(&expanded);

    // If the path has no directory component or points directly into $HOME,
    // redirect to the XDG transcripts directory so test runs and casual saves
    // don't litter the home directory.
    let resolved = if should_redirect_to_transcripts(p) {
        let transcripts_dir = transcripts_dir();
        let _ = std::fs::create_dir_all(&transcripts_dir);
        let filename = p
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("conversation.json"));
        transcripts_dir.join(filename)
    } else {
        PathBuf::from(p)
    };

    // Confined like every agent write (#969): the path is the agent's choice.
    editor.refuse_untrusted_write(&resolved, WriteOrigin::Agent)?;
    match editor.ai_save(&resolved) {
        Ok(n) => Ok(format!("Saved {} entries to {}", n, resolved.display())),
        Err(e) => Err(e),
    }
}

/// Returns true if the save path should be redirected to the transcripts dir.
/// Catches: bare filenames, `~/foo.json`, `$HOME/foo.json` (no subdirectory).
fn should_redirect_to_transcripts(p: &Path) -> bool {
    // Bare filename with no directory component → redirect.
    if p.parent().is_none_or(|parent| parent == Path::new("")) {
        return true;
    }
    // Direct child of $HOME (e.g. ~/foo.json) → redirect.
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(&home);
        if let Some(parent) = p.parent() {
            if parent == home_path {
                return true;
            }
        }
    }
    false
}

/// XDG-compliant transcripts directory.
fn transcripts_dir() -> PathBuf {
    if let Ok(data) = std::env::var("XDG_DATA_HOME") {
        PathBuf::from(data).join("mae/transcripts")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/share/mae/transcripts")
    } else {
        PathBuf::from("/tmp/mae-transcripts")
    }
}

pub fn execute_ai_load(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'path' argument")?;

    let p = Path::new(path);
    match editor.ai_load(p) {
        Ok(n) => Ok(format!("Loaded {} entries from {}", n, p.display())),
        Err(e) => Err(e),
    }
}

pub fn execute_rename_file(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let raw_new_path = args
        .get("new_path")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'new_path' argument")?;
    let new_path = mae_core::file_picker::expand_tilde(raw_new_path);

    let idx = editor.active_buffer_idx();
    let old_path = editor.buffers[idx]
        .file_path()
        .map(|p| p.to_path_buf())
        .ok_or("Buffer has no file path")?;

    let new = PathBuf::from(&new_path);

    // @ai-caution: [security] Rename is a write in disguise — moving a buffer onto
    // `.mae/init.scm` reaches the same escalation `create_file` is guarded against
    // (ADR-089 D4). Both source and destination are checked: the destination so a
    // file cannot be moved *into* config, the source so config cannot be moved out
    // of the way to defeat a subsequent check.
    for candidate in [&old_path, &new] {
        if mae_core::workspace_trust::is_protected_config_path(candidate) {
            return Err(format!(
                "Refused: '{}' is MAE configuration, which governs what tools are permitted. \
                 Renaming it is not allowed at this permission tier.",
                candidate.display()
            ));
        }
    }

    // Confined at the effect (#969): the source is the file this call really
    // moves, the active buffer's, which the tool's `old_path` argument never
    // names. Checking only the arguments let a rename move a file from outside
    // the test sandbox into it.
    for candidate in [&old_path, &new] {
        editor.refuse_untrusted_write(candidate, WriteOrigin::Agent)?;
    }

    // An archived KB source file is the only copy of what the store lost at
    // ingest — see `kb_archive_removal_refusal`.
    if let Some(msg) = editor.kb_archive_removal_refusal(&old_path, "rename_file") {
        return Err(msg);
    }
    std::fs::rename(&old_path, &new).map_err(|e| format!("Rename failed: {}", e))?;

    editor.buffers[idx].set_file_path(new.clone());
    editor.buffers[idx].name = new
        .file_name()
        .map_or(new_path.to_string(), |n| n.to_string_lossy().to_string());
    editor.redetect_language_for(idx);

    Ok(format!(
        "Renamed: {} → {}",
        old_path.display(),
        new.display()
    ))
}

pub fn execute_create_file(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let raw_path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'path' argument")?;
    let path = mae_core::file_picker::expand_tilde(raw_path);
    let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");

    let file_path = Path::new(&path);

    // @ai-caution: [security] MAE's own config governs what the agent may do, so the
    // agent may not write it (ADR-089 D4). Without this, a write-tier agent plants
    // `.mae/init.scm` and escalates to arbitrary code execution on the next start —
    // the shape of CVE-2025-53773. The check resolves symlinks and `..` first.
    if mae_core::workspace_trust::is_protected_config_path(file_path) {
        return Err(format!(
            "Refused: '{}' is MAE configuration, which governs what tools are permitted. \
             Writing it is not allowed at this permission tier. Ask the user to edit it.",
            path
        ));
    }

    // A write into a detached KB's stale archive reports success -- byte count
    // and all -- while the content stays invisible to every KB surface. Checked
    // after the config guard above and before any directory is created, so a
    // refused write leaves nothing behind.
    if let Some(msg) = super::stale_archive::refuse_write(editor, &path, "create_file") {
        return Err(msg);
    }
    // The test sandbox, judged where this write lands (#969).
    editor.refuse_untrusted_write(file_path, WriteOrigin::Agent)?;

    // A shared buffer's text is not replaced from disk (the reload below).
    let shared = editor
        .buffers_visiting(file_path)
        .find_map(|i| editor.buffers[i].refuse_disk_text().err());
    if let Some(refusal) = shared {
        return Err(refusal);
    }

    // Writing under an open buffer with unsaved changes would make the reload
    // below discard them: refuse before anything is written.
    let unsaved = editor
        .buffers_visiting(file_path)
        .find(|&i| editor.buffers[i].modified);
    if let Some(idx) = unsaved {
        return Err(format!(
            "'{}' is open in buffer '{}' with unsaved changes; save or revert it \
             before replacing the file",
            path, editor.buffers[idx].name
        ));
    }

    // Create parent directories if needed
    if let Some(parent) = file_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directories: {}", e))?;
        }
    }

    // Write the file
    std::fs::write(file_path, content).map_err(|e| format!("Failed to create file: {}", e))?;

    surface_created_file(editor, &path, file_path, content.len())
}

/// Reflect a freshly created file into the editor: reload an already-open
/// buffer, then open it.
///
/// Split out of [`execute_create_file`] for length only — the ceiling is
/// per-function, and adding the stale-archive guard pushed the original over
/// it. Behaviour is unchanged, including ADR-086 D5's rule that a partial
/// success (file written, buffer step failed) reports BOTH halves rather than
/// collapsing into a bare error or a bare success.
fn surface_created_file(
    editor: &mut Editor,
    path: &str,
    file_path: &Path,
    written: usize,
) -> Result<String, String> {
    // If a buffer already has this file open, reload it from disk so
    // the editor sees the freshly written content (not stale buffer state).
    // A failed reload must not be silently swallowed (ADR-086): the open step
    // below short-circuits to this SAME buffer without re-reading if it's
    // already open, so a discarded reload failure here would leave stale
    // buffer content behind a reported success.
    // Matched by path, not by buffer name: a same-named buffer of another
    // directory is a different file and is left alone.
    for existing in editor.buffers_visiting(file_path).collect::<Vec<_>>() {
        if let Err(e) = editor.reload_buffer(existing) {
            return Err(format!(
                "Created '{}' ({} bytes) on disk, but the already-open buffer '{}' failed to \
                 reload the new content: {}",
                path, written, editor.buffers[existing].name, e
            ));
        }
    }

    // Open it as a buffer (reuses existing if present). The file is already durably
    // written above (`std::fs::write` succeeded), so a failure here is a partial
    // success: report both halves rather than a bare error that loses the fact the
    // write happened, and rather than a bare success that hides the open failed
    // (ADR-086 D5 — no partial success collapsed into unqualified prose).
    match editor.open_file_non_conversation(path) {
        Ok(new_idx) => Ok(format!(
            "Created '{}' ({} bytes) and opened as buffer '{}'",
            path, written, editor.buffers[new_idx].name
        )),
        Err(e) => Err(format!(
            "Created '{}' ({} bytes) on disk, but failed to open it as a buffer: {}",
            path, written, e
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-086 / CLAUDE.md #14: `open_file` on a path that cannot actually be
    /// opened must be `Err`, and that `Err` must come from the real
    /// `std::io::Error` `Buffer::from_file` hits (attempting to read a
    /// directory as a file), NOT from re-inspecting `editor.status_msg` for
    /// the substring "Error" — the exact defect this ADR fixes. A directory
    /// is used because it is a portable, permission-independent way to make
    /// `fs::read_to_string` fail (unlike a chmod-based permission-denied
    /// case, which behaves inconsistently when tests run as root).
    #[test]
    fn execute_open_file_on_a_directory_is_err_with_the_real_io_error() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_open_file_on_directory");
        std::fs::create_dir_all(&dir).unwrap();
        let mut editor = Editor::new();

        let result = execute_open_file(
            &mut editor,
            &serde_json::json!({"path": dir.to_str().unwrap()}),
        );

        let err = result.expect_err("opening a directory as a file must fail, not succeed");
        assert!(
            !err.is_empty(),
            "the error must carry the real io::Error text, not an empty/generic placeholder"
        );
        // No buffer for the directory should have been created — the refusal
        // must be complete, not a partial buffer-creation-then-fail.
        assert!(
            !editor
                .buffers
                .iter()
                .any(|b| b.file_path() == Some(dir.as_path())),
            "a failed open must not leave a half-created buffer behind"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ADR-086 D2 guard: the fix above must not over-correct into breaking
    /// the legitimate idempotent-retry path — opening the SAME already-open
    /// file a second time is a no-op success (the early "already open"
    /// return in `open_file_hidden`), not an error.
    #[test]
    fn execute_open_file_twice_on_the_same_file_both_succeed() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_open_file_twice");
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("reopen.txt");
        std::fs::write(&file_path, "hello\n").unwrap();
        let mut editor = Editor::new();
        let args = serde_json::json!({"path": file_path.to_str().unwrap()});

        execute_open_file(&mut editor, &args).expect("first open must succeed");
        execute_open_file(&mut editor, &args)
            .expect("re-opening the same already-open file must still succeed (idempotent)");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ADR-086 / CLAUDE.md #14: `create_file` targeting a path that IS a
    /// directory can never satisfy its postcondition (write a file at that
    /// path) — `std::fs::write` fails with `EISDIR`, and that must surface
    /// as `Err`, not a status-string-sniffed success.
    #[test]
    fn execute_create_file_onto_an_existing_directory_is_err() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_create_file_onto_directory");
        std::fs::create_dir_all(&dir).unwrap();
        let mut editor = Editor::new();

        let result = execute_create_file(
            &mut editor,
            &serde_json::json!({"path": dir.to_str().unwrap(), "content": "x"}),
        );

        assert!(
            result.is_err(),
            "creating a file at a path that is already a directory must fail: {result:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #576: an agent overwrites a file while the user is typing into it,
    /// after a save inside the insert session (so the buffer holds no unsaved
    /// change). The session goes on, and `u` undoes only what was typed after
    /// the reload.
    #[test]
    fn create_file_over_a_buffer_being_typed_into_keeps_undo_on_the_new_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("typed_into_576.txt");
        std::fs::write(&path, "one\n").unwrap();
        let mut editor = Editor::new();
        editor.open_file(&path);
        let idx = editor.active_buffer_idx();
        let type_text = |editor: &mut Editor, text: &str| {
            for ch in text.chars() {
                let win = editor.window_mgr.focused_window_mut();
                editor.buffers[idx].insert_char(win, ch);
            }
        };

        editor.dispatch_builtin("enter-insert-mode");
        type_text(&mut editor, "a long line typed before the reload ");
        editor.buffers[idx].save().unwrap();
        editor.with_ai_dispatch_scope(|e| {
            execute_create_file(
                e,
                &serde_json::json!({"path": path.to_str().unwrap(), "content": "new\n"}),
            )
            .unwrap();
        });
        editor.clamp_all_cursors();
        type_text(&mut editor, "after ");
        editor.dispatch_builtin("enter-normal-mode");
        editor.dispatch_builtin("undo");
        assert_eq!(editor.buffers[idx].text(), "new\n");
        editor.dispatch_builtin("dot-repeat");
        assert_eq!(editor.buffers[idx].text(), "new\n", "dot-repeat");
    }

    /// An agent's create_file over a file the user has unsaved changes in is
    /// refused before anything is written: the reload would discard them.
    #[test]
    fn create_file_over_a_buffer_with_unsaved_changes_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsaved.txt");
        std::fs::write(&path, "on disk\n").unwrap();
        let mut editor = Editor::new();
        editor.open_file(&path);
        let idx = editor.active_buffer_idx();
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[idx].insert_char(win, 'x');
        assert!(editor.buffers[idx].modified);
        let before = editor.buffers[idx].text();

        let result = editor.with_ai_dispatch_scope(|e| {
            execute_create_file(
                e,
                &serde_json::json!({"path": path.to_str().unwrap(), "content": "agent\n"}),
            )
        });

        let err = result.expect_err("refused");
        assert!(err.contains("unsaved changes"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "on disk\n");
        assert_eq!(editor.buffers[idx].text(), before);
    }

    /// The file left the disk under a buffer with unsaved changes (deleted, or
    /// its directory removed, as a checkout does): the buffer is still the one
    /// visiting that path, under any spelling of it, so create_file is refused.
    #[test]
    fn create_file_over_an_edited_buffer_whose_file_is_gone_is_refused() {
        for remove_parent in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sub");
            std::fs::create_dir(&sub).unwrap();
            let path = sub.join("gone.txt");
            std::fs::write(&path, "on disk\n").unwrap();
            let mut editor = Editor::new();
            editor.open_file(&path);
            let idx = editor.active_buffer_idx();
            let win = editor.window_mgr.focused_window_mut();
            editor.buffers[idx].insert_char(win, 'x');
            let before = editor.buffers[idx].text();
            if remove_parent {
                std::fs::remove_dir_all(&sub).unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }

            #[allow(unused_mut)]
            let mut spellings = vec![
                path.clone(),
                sub.join(".").join("gone.txt"),
                sub.join("never").join("..").join("gone.txt"),
            ];
            #[cfg(unix)]
            {
                let link = dir.path().join("link");
                std::os::unix::fs::symlink(dir.path(), &link).unwrap();
                spellings.push(link.join("sub").join("gone.txt"));
            }
            for spelling in spellings {
                let case = format!("remove_parent={remove_parent} {}", spelling.display());
                let result = editor.with_ai_dispatch_scope(|e| {
                    execute_create_file(
                        e,
                        &serde_json::json!({"path": spelling.to_str().unwrap(), "content": "agent\n"}),
                    )
                });
                let err = result.expect_err(&case);
                assert!(err.contains("unsaved changes"), "{case}: {err}");
                assert!(!path.exists(), "{case}");
                assert_eq!(editor.buffers[idx].text(), before, "{case}");
                assert!(editor.buffers[idx].modified, "{case}");
            }
        }
    }

    /// A buffer of the same NAME in another directory is another file: an
    /// agent's create_file leaves it, and its unsaved changes, alone.
    #[test]
    fn create_file_leaves_a_same_named_buffer_of_another_directory_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let open = a.join("notes.txt");
        std::fs::write(&open, "mine\n").unwrap();
        let mut editor = Editor::new();
        editor.open_file(&open);
        let idx = editor.active_buffer_idx();
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[idx].insert_char(win, 'x');
        let before = editor.buffers[idx].text();

        let target = b.join("notes.txt");
        editor
            .with_ai_dispatch_scope(|e| {
                execute_create_file(
                    e,
                    &serde_json::json!({"path": target.to_str().unwrap(), "content": "other\n"}),
                )
            })
            .unwrap();

        assert_eq!(
            editor.buffers[idx].text(),
            before,
            "unrelated buffer reloaded"
        );
        assert!(editor.buffers[idx].modified);
        assert_eq!(std::fs::read_to_string(&open).unwrap(), "mine\n");
    }

    /// #577 review B1: a repository ships `.mae/init.scm -> ../setup.scm` with
    /// `setup.scm` missing. `fs::write` follows the link, so a `create_file` of
    /// `.mae/init.scm` would create the file project init loads.
    #[cfg(unix)]
    #[test]
    fn create_file_through_a_config_link_out_of_dot_mae_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join(".mae")).unwrap();
        let link = proj.join(".mae").join("init.scm");
        std::os::unix::fs::symlink("../setup.scm", &link).unwrap();
        let mut editor = Editor::new();

        let result = execute_create_file(
            &mut editor,
            &serde_json::json!({
                "path": link.to_str().unwrap(),
                "content": "(set-option! \"ai_permission_tier\" \"full\")\n",
            }),
        );

        assert!(result.is_err(), "{result:?}");
        assert!(!proj.join("setup.scm").exists(), "created through the link");
    }

    /// `create_file` makes the parent directories, so a detour through a
    /// missing one reached config that the guard had not judged.
    #[test]
    fn create_file_with_a_detour_into_config_writes_nothing() {
        let _lock = mae_effect_sandbox::lock_env();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("mae")).unwrap();
        std::fs::create_dir_all(home.join("proj/.mae")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("proj/.mae", home.join("alias")).unwrap();
        let saved = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", &home);

        let spellings = [
            "zz/../mae/init.scm",
            "zz/../mae/trusted-projects",
            "./mae/./init.scm",
            "a/b/../../mae/trusted-projects",
            #[cfg(unix)]
            "zz/../alias/init.scm",
        ];
        let results: Vec<_> = spellings
            .iter()
            .map(|spelled| {
                let args = serde_json::json!({
                    "path": home.join(spelled).to_str().unwrap(),
                    "content": "planted\n",
                });
                (spelled, execute_create_file(&mut Editor::new(), &args))
            })
            .collect();
        match saved {
            Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }

        for (spelled, result) in results {
            assert!(result.is_err(), "{spelled}: {result:?}");
        }
        for dir in ["mae", "proj/.mae"] {
            let written = std::fs::read_dir(home.join(dir)).unwrap().count();
            assert_eq!(written, 0, "{dir}");
        }
    }

    /// The same commands through the agent's own tool surfaces, at the Write
    /// tier that lets them run.
    #[test]
    fn save_commands_dispatched_as_tools_cannot_write_config() {
        let tmp = tempfile::tempdir().unwrap();
        let dot = tmp.path().join(".mae");
        std::fs::create_dir_all(&dot).unwrap();
        let file = dot.join("init.scm");
        let path = file.to_str().unwrap();
        let tools = crate::tools::tools_from_registry(&mae_core::CommandRegistry::with_builtins());
        let mut all = tools;
        all.extend(crate::tools::ai_specific_tools(
            &mae_core::OptionRegistry::new(),
        ));
        let policy = crate::tools::PermissionPolicy {
            auto_approve_up_to: crate::types::PermissionTier::Write,
            ..Default::default()
        };
        for (name, args) in [
            (
                "execute_command",
                serde_json::json!({"command": "ai-save", "args": path}),
            ),
            (
                "execute_command",
                serde_json::json!({"command": "record-save", "args": path}),
            ),
            ("command_ai_save", serde_json::json!({"args": path})),
            ("command_record_save", serde_json::json!({"args": path})),
        ] {
            std::fs::write(&file, ";; original\n").unwrap();
            let mut editor = Editor::new();
            editor.open_conversation_buffer();
            let call = crate::types::ToolCall {
                id: "t".into(),
                name: name.into(),
                arguments: args,
            };

            let result = crate::executor::execute_tool(&mut editor, &call, &all, &policy);

            let crate::executor::ExecuteResult::Immediate(result) = result else {
                panic!("{name} did not run");
            };
            assert!(
                result.output.contains("Refused"),
                "{name}: {}",
                result.output
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), ";; original\n");
        }
    }
}

#[cfg(test)]
mod stale_archive_write_tests {
    use super::*;
    use crate::tool_impls::stale_archive::test_support::{
        editor_with_attached_kb, editor_with_detached_kb, editor_with_detached_kb_recording,
    };
    use tempfile::TempDir;

    /// **The failure this closes, and the one that made it worth finding.**
    ///
    /// `create_file` had no KB awareness at all: it called `std::fs::write` and
    /// reported `Created '{path}' ({n} bytes)`. Inside a DETACHED KB that is a
    /// write into a directory no ingest reads — invisible to `kb_search`,
    /// `kb_get`, the graph and the agenda — reported as a success, byte count
    /// and all. `federation.rs`'s own `@ai-caution` names this exact shape: "a
    /// path that skips this check silently reverts a detached KB to text."
    ///
    /// The load-bearing assertion is not the error string, it is that **nothing
    /// reached the disk**. A refusal that still wrote the file would satisfy a
    /// message-only oracle while doing the precise damage this guards.
    #[test]
    fn creating_a_file_inside_a_detached_kbs_archive_is_refused_and_writes_nothing() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("sub").join("note.org");
        // The KB imported this path, so a write to it is a write into the
        // archive. (The file itself need not exist — `source_files` is a
        // record of what was imported, and this one is about to be created.)
        let mut editor = editor_with_detached_kb_recording(dir.path(), &[&target]);

        let err = execute_create_file(
            &mut editor,
            &serde_json::json!({
                "path": target.to_string_lossy(),
                "content": "CONTENT THAT WOULD VANISH",
            }),
        )
        .expect_err("a write into a detached KB's stale archive must be refused");

        assert!(
            !target.exists(),
            "the file was WRITTEN despite the refusal -- the guard runs too late"
        );
        assert!(
            !target.parent().unwrap().exists(),
            "the refusal still created parent directories -- it must leave nothing behind"
        );
        // Actionable, per the same R10 reasoning as the read side: say the
        // consequence, redirect, and grant jurisdiction elsewhere.
        assert!(err.contains("kb_create"), "must redirect: {err}");
        assert!(
            err.contains("report success"),
            "must name the consequence -- a silent success is the whole bug: {err}"
        );
        assert!(
            err.contains("source code"),
            "must grant create_file jurisdiction elsewhere: {err}"
        );
    }

    /// The paired positive. Without it the test above passes just as well
    /// against a `create_file` that refuses everything.
    #[test]
    fn creating_a_file_inside_an_attached_kb_still_works() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("note.org");
        let mut editor = editor_with_attached_kb(dir.path());

        execute_create_file(
            &mut editor,
            &serde_json::json!({ "path": target.to_string_lossy(), "content": "LIVE" }),
        )
        .expect("an attached KB's org dir is still writable");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "LIVE");
    }

    /// And a path with no KB anywhere near it must be untouched by all of this.
    #[test]
    fn creating_an_ordinary_file_outside_any_kb_still_works() {
        let kb_dir = TempDir::new().unwrap();
        let other = TempDir::new().unwrap();
        let target = other.path().join("main.rs");
        let mut editor = editor_with_detached_kb(kb_dir.path());

        execute_create_file(
            &mut editor,
            &serde_json::json!({ "path": target.to_string_lossy(), "content": "fn main() {}" }),
        )
        .expect("a file outside every KB must still be creatable");
        assert!(target.exists());
    }

    /// `open_file` is both halves at once: the content shown is stale, and
    /// anything typed into the buffer is saved somewhere no ingest reads.
    #[test]
    fn opening_a_detached_kbs_stale_archive_is_refused() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("note.org");
        std::fs::write(&path, "STALE CONTENT nobody updates").unwrap();
        let mut editor = editor_with_detached_kb(dir.path());

        let err = execute_open_file(
            &mut editor,
            &serde_json::json!({ "path": path.to_string_lossy() }),
        )
        .expect_err("a stale archive must not be opened as an editable buffer");

        assert!(err.contains("kb_search"), "must redirect: {err}");
        assert!(
            !editor
                .buffers
                .iter()
                .any(|b| b.file_path().map(|p| p == path).unwrap_or(false)),
            "the refusal still opened a buffer on the stale file"
        );
        assert!(
            !err.contains("STALE CONTENT"),
            "and must not leak the content it refused to serve"
        );
    }
}

/// #969: the self-test sandbox is enforced at these tools' effects, not only
/// by the dispatcher's argument guard. Each call here bypasses that guard and
/// opens no dispatch scope, so only the effect can refuse.
#[cfg(test)]
mod sandbox_effect_tests {
    use super::*;

    struct Sandboxed {
        _tmp: tempfile::TempDir,
        editor: Editor,
        sandbox: PathBuf,
        outside: PathBuf,
    }

    fn sandboxed() -> Sandboxed {
        let tmp = tempfile::TempDir::new().unwrap();
        let sandbox = tmp.path().join("sandbox");
        let outside = tmp.path().join("real").join("victim.rs");
        std::fs::create_dir_all(&sandbox).unwrap();
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, "real\n").unwrap();
        let mut editor = Editor::new();
        editor.test_sandbox_dir = Some(sandbox.clone());
        Sandboxed {
            _tmp: tmp,
            editor,
            sandbox,
            outside,
        }
    }

    /// The rename moves the ACTIVE buffer's file, which no argument names, so
    /// an `old_path` inside the sandbox said nothing about what moved.
    #[test]
    fn rename_file_refuses_moving_a_real_file_into_the_sandbox() {
        let mut s = sandboxed();
        s.editor.open_file(s.outside.display().to_string());
        let decoy = s.sandbox.join("decoy.rs");
        let target = s.sandbox.join("stolen.rs");
        let result = execute_rename_file(
            &mut s.editor,
            &serde_json::json!({
                "old_path": decoy.display().to_string(),
                "new_path": target.display().to_string(),
            }),
        );
        assert!(result.is_err(), "{result:?}");
        assert!(
            s.outside.exists() && !target.exists(),
            "the real file moved"
        );
    }

    /// Positive control: a buffer whose file is inside the sandbox renames.
    #[test]
    fn rename_file_inside_the_sandbox_still_works() {
        let mut s = sandboxed();
        let from = s.sandbox.join("a.rs");
        std::fs::write(&from, "x\n").unwrap();
        s.editor.open_file(from.display().to_string());
        let to = s.sandbox.join("b.rs");
        execute_rename_file(
            &mut s.editor,
            &serde_json::json!({ "new_path": to.display().to_string() }),
        )
        .expect("rename inside the sandbox");
        assert!(to.exists() && !from.exists());
    }

    /// A create outside the sandbox is refused at the effect, and nothing is
    /// written. (A relative path is judged against the working directory; that
    /// is tested in mae-core without a write, so a regression here cannot
    /// litter the checkout.)
    #[test]
    fn create_file_outside_the_sandbox_is_refused_at_the_effect() {
        let mut s = sandboxed();
        let planted = s.outside.with_file_name("planted.rs");
        let result = execute_create_file(
            &mut s.editor,
            &serde_json::json!({ "path": planted.display().to_string(), "content": "x" }),
        );
        assert!(result.is_err() && !planted.exists(), "{result:?}");

        let inside = s.sandbox.join("ok.txt");
        execute_create_file(
            &mut s.editor,
            &serde_json::json!({ "path": inside.display().to_string(), "content": "x" }),
        )
        .expect("a create inside the sandbox");
    }

    /// `ai_save` writes a transcript to a path the agent chooses.
    #[test]
    fn ai_save_outside_the_sandbox_is_refused() {
        let mut s = sandboxed();
        s.editor
            .buffers
            .push(mae_core::buffer::Buffer::new_conversation("*AI*"));
        let planted = s.outside.with_file_name("transcript.json");
        let args = serde_json::json!({ "path": planted.display().to_string() });
        let result = execute_ai_save(&mut s.editor, &args);
        assert!(result.is_err() && !planted.exists(), "{result:?}");

        let inside = s.sandbox.join("transcript.json");
        let args = serde_json::json!({ "path": inside.display().to_string() });
        execute_ai_save(&mut s.editor, &args).expect("a save inside the sandbox");
        assert!(inside.exists());
    }

    /// Every buffer visiting the path counts, not only the first one.
    #[test]
    fn create_file_is_refused_when_any_buffer_visiting_the_path_has_unsaved_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twice.txt");
        std::fs::write(&path, "on disk\n").unwrap();
        let mut editor = Editor::new();
        editor.open_file(&path);
        let mut second = mae_core::Buffer::from_file(&path).unwrap();
        second.insert_text_at(0, "unsaved ");
        editor.buffers.push(second);

        let result = execute_create_file(
            &mut editor,
            &serde_json::json!({"path": path.to_str().unwrap(), "content": "new\n"}),
        );

        let err = result.expect_err("unsaved changes in a second buffer");
        assert!(err.contains("unsaved changes"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "on disk\n");
        assert_eq!(editor.buffers.last().unwrap().text(), "unsaved on disk\n");
    }

    /// An agent's create_file never replaces the text of a shared buffer.
    #[test]
    fn create_file_over_a_shared_buffer_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.txt");
        std::fs::write(&path, "on disk\n").unwrap();
        let mut editor = Editor::new();
        editor.open_file(&path);
        let idx = editor.active_buffer_idx();
        editor.buffers[idx].enable_sync(1);
        editor.buffers[idx].pending_sync_updates.clear();

        let result = execute_create_file(
            &mut editor,
            &serde_json::json!({"path": path.to_str().unwrap(), "content": "new\n"}),
        );

        let err = result.expect_err("the buffer is shared");
        assert!(err.contains("is shared"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "on disk\n");
        assert_eq!(editor.buffers[idx].text(), "on disk\n");
        assert!(editor.buffers[idx].pending_sync_updates.is_empty());
    }

    /// The buffer outlives its file: the result says the file is not there.
    #[test]
    fn open_file_on_a_deleted_file_says_it_is_not_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.txt");
        std::fs::write(&path, "kept\n").unwrap();
        let mut editor = Editor::new();
        let args = serde_json::json!({"path": path.to_str().unwrap()});
        execute_open_file(&mut editor, &args).unwrap();
        std::fs::remove_file(&path).unwrap();
        let dotted = dir.path().join("./gone.txt");
        for spelling in [&path, &dotted] {
            let args = serde_json::json!({"path": spelling.to_str().unwrap()});
            let result = execute_open_file(&mut editor, &args).unwrap();
            assert!(result.contains("not on disk"), "{result}");
        }
    }
}
