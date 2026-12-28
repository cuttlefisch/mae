//! #690: a pruned or removed project stays gone across restarts.

use super::super::*;
use mae_core::{Editor, ProjectList};
use std::path::Path;

/// Private HOME/XDG dirs for one test. The root sits beside the test binary,
/// not under the temp dir: the project lists reject temp paths.
struct Sandbox {
    root: tempfile::TempDir,
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    _env: Box<dyn std::any::Any>,
}

impl Sandbox {
    fn new() -> Self {
        let env = mae_core::effect_sandbox::lock_env();
        let exe = std::env::current_exe().unwrap();
        let root = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
        let saved = [
            ("HOME", "home"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
        ]
        .map(|(var, dir)| {
            let old = std::env::var_os(var);
            std::env::set_var(var, root.path().join(dir));
            (var, old)
        })
        .to_vec();
        Sandbox {
            root,
            saved,
            _env: Box::new(env),
        }
    }

    fn project(&self, name: &str) -> PathBuf {
        let dir = self.root.path().join(name);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        dir
    }

    fn data_dir(&self) -> PathBuf {
        self.root.path().join("data/mae")
    }

    /// The project half of startup, in `main`'s order.
    fn start(&self) -> Editor {
        let mut editor = Editor::new();
        editor.data_dir_override = Some(self.data_dir());
        load_projects(&mut editor);
        load_history(&mut editor);
        editor
    }

    /// What every event loop does on quit.
    fn quit(&self, editor: &Editor) {
        save_history_on_exit(editor).unwrap();
    }

    /// Both stores as an earlier release left them.
    fn seed(&self, projects: &[&Path], file: &Path) {
        let (_, (), saved) = ProjectList::update(&self.data_dir(), |pl| {
            for p in projects {
                pl.touch(p.to_path_buf(), "p".into());
            }
        });
        saved.unwrap();
        let mut script = format!("(recent-files-add! \"{}\")\n", scheme_str(file));
        for p in projects {
            script.push_str(&format!("(recent-projects-add! \"{}\")\n", scheme_str(p)));
        }
        std::fs::write(history_file_path().unwrap(), script).unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        for (var, old) in &self.saved {
            match old {
                Some(v) => std::env::set_var(var, v),
                None => std::env::remove_var(var),
            }
        }
    }
}

/// A path as the history writer quotes it: backslashes and quotes escaped, so
/// a Windows path reads back unchanged.
fn scheme_str(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn recent(editor: &Editor) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = editor.recent_projects.list().iter().cloned().collect();
    v.sort();
    v
}

fn listed(sandbox: &Sandbox) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ProjectList::load(&sandbox.data_dir())
        .projects
        .into_iter()
        .map(|e| e.root)
        .collect();
    v.sort();
    v
}

/// The startup prune and `remove-project` both survive a restart, even when a
/// window that started before the removal quits after it.
#[test]
fn pruned_and_removed_projects_stay_gone_across_restarts() {
    let sb = Sandbox::new();
    let live = sb.project("live");
    let forgotten = sb.project("forgotten");
    let gone = sb.root.path().join("gone");
    let file = live.join("a.txt");
    sb.seed(&[&live, &forgotten, &gone], &file);

    let older_window = sb.start();
    assert_eq!(recent(&older_window), [forgotten.clone(), live.clone()]);

    let mut editor = sb.start();
    editor.remove_project(forgotten.to_str().unwrap());
    sb.quit(&editor);
    sb.quit(&older_window);

    let next = sb.start();
    assert_eq!(recent(&next), std::slice::from_ref(&live));
    assert_eq!(listed(&sb), std::slice::from_ref(&live));
    assert_eq!(next.recent_files.list().iter().collect::<Vec<_>>(), [&file]);
}

/// `project-clean` drops a nested root for good and keeps its parent.
#[test]
fn project_clean_survives_a_restart() {
    let sb = Sandbox::new();
    let parent = sb.project("parent");
    let nested = sb.project("parent/vendor/module");
    sb.seed(&[&parent, &nested], &parent.join("a.txt"));

    let mut editor = sb.start();
    editor.dispatch_builtin("project-clean");
    sb.quit(&editor);

    assert_eq!(recent(&sb.start()), std::slice::from_ref(&parent));
}

/// A project recorded from Scheme is stored with the rest, `~` expanded.
#[test]
fn a_project_recorded_from_scheme_is_stored() {
    let sb = Sandbox::new();
    let project = sb.project("home/scripted");
    let mut editor = sb.start();
    let mut scheme = require_scheme!();
    scheme
        .eval("(recent-projects-add! \"~/scripted\")")
        .unwrap();
    scheme.apply_to_editor(&mut editor);

    assert_eq!(listed(&sb), [project]);
}

/// A project met by opening one of its files is offered after a restart.
#[test]
fn a_project_opened_through_a_file_is_remembered() {
    let sb = Sandbox::new();
    let project = sb.project("opened");
    let file = project.join("a.txt");
    std::fs::write(&file, "x").unwrap();

    let mut editor = sb.start();
    editor.open_file(&file);
    sb.quit(&editor);

    assert_eq!(recent(&sb.start()), [project]);
}

/// The `--test` runner opens fixture files under the user's own config
/// (`make test-scheme-editor` is not hermetic): that must not add them to
/// `projects.toml`. An ordinary editor still records the same project.
#[test]
fn the_test_runner_records_no_project_it_passes_through() {
    let sb = Sandbox::new();
    let fixture = sb.project("fixture");

    let mut runner = crate::cli::test_mode_editor(false);
    runner.data_dir_override = Some(sb.data_dir());
    runner.record_project(fixture.clone(), "fixture".into());
    assert_eq!(
        recent(&runner),
        std::slice::from_ref(&fixture),
        "still offered in this run"
    );
    assert!(listed(&sb).is_empty(), "nothing written: {:?}", listed(&sb));

    let mut editor = Editor::new();
    editor.data_dir_override = Some(sb.data_dir());
    editor.record_project(fixture.clone(), "fixture".into());
    assert_eq!(listed(&sb), [fixture]);
}
