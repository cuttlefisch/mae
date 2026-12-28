//! Project management commands (SPC p group).

use crate::command_palette::CommandPalette;
use crate::file_picker::FilePicker;
use crate::Mode;

use super::Editor;

impl Editor {
    /// `project-find-file` — open file picker rooted at the project root.
    pub(crate) fn project_find_file(&mut self) {
        let root = self
            .project
            .as_ref()
            .map(|p| p.root.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let mut picker = FilePicker::scan(
            &root,
            self.file_picker_max_depth,
            self.file_picker_max_candidates,
        );
        picker.reorder_by_recency(self.recent_files.list());
        self.file_picker = Some(picker);
        self.set_mode(Mode::FilePicker);
    }

    /// `project-browse` — open directory browser at project root.
    pub(crate) fn project_browse(&mut self) {
        let root = self
            .project
            .as_ref()
            .map(|p| p.root.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        self.file_browser = Some(crate::FileBrowser::open(&root));
        self.set_mode(Mode::FileBrowser);
    }

    /// `project-search` — interactive grep in project root, results in scratch buffer.
    pub(crate) fn project_search(&mut self) {
        self.set_mode(Mode::Command);
        let root = self
            .project
            .as_ref()
            .map(|p| p.root.display().to_string())
            .unwrap_or_else(|| ".".to_string());
        self.vi.command_line = format!("grep {} ", root);
        self.vi.command_cursor = self.vi.command_line.len();
        self.set_status("Project search: enter pattern");
    }

    /// `project-recent-files` — palette with recent files filtered to current project.
    pub(crate) fn project_recent_files(&mut self) {
        let files: Vec<String> = if let Some(ref proj) = self.project {
            self.recent_files
                .filter_by_dir(&proj.root)
                .iter()
                .map(|p| p.display().to_string())
                .collect()
        } else {
            self.recent_files
                .list()
                .iter()
                .map(|p| p.display().to_string())
                .collect()
        };
        if files.is_empty() {
            self.set_status("No recent files");
            return;
        }
        let name_refs: Vec<&str> = files.iter().map(|s| s.as_str()).collect();
        self.command_palette = Some(CommandPalette::for_recent_files(&name_refs));
        self.set_mode(Mode::CommandPalette);
    }

    /// `project-switch` — palette with recently used project roots.
    /// Opens even when empty so the user can type a new project path.
    pub(crate) fn project_switch_palette(&mut self) {
        // The project list on disk is shared by every window: one recorded by
        // another window since this one started is offered too (it used to
        // appear only once one of its files was opened here).
        if let Some(dir) = self.mae_data_dir() {
            for entry in crate::project::ProjectList::load(&dir).sorted() {
                self.recent_projects.add_known(entry.root.clone());
            }
        }
        let roots: Vec<String> = self
            .recent_projects
            .list()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        let name_refs: Vec<&str> = roots.iter().map(|s| s.as_str()).collect();
        self.command_palette = Some(CommandPalette::for_project_switch(&name_refs));
        self.set_mode(Mode::CommandPalette);
    }

    /// Record a project met in passing (cwd at startup, a file opened, Scheme):
    /// the MRU list and, unless clean mode or `record_projects` is off,
    /// `projects.toml`.
    ///
    /// @ai-caution: [persistence] `projects.toml` is the only persisted project
    /// list, and every change is written when it happens. Do not write the
    /// in-memory list back later (at exit, say): it restores entries removed
    /// since it was read.
    pub fn record_project(&mut self, root: std::path::PathBuf, name: String) {
        // One spelling per directory: a canonical root carries Windows'
        // verbatim prefix, a detected one does not.
        let root = mae_kb::project_identity::plain_path(&root);
        self.recent_projects.push(root.clone());
        if self.clean_mode || !self.record_projects {
            self.project_list.touch(root, name);
        } else {
            self.update_project_list(|pl| {
                pl.touch(root, name);
            });
        }
    }

    /// `add-project` — add a directory to recent projects and switch to it.
    pub fn add_project(&mut self, path_str: &str) {
        let path = std::path::PathBuf::from(crate::file_picker::expand_tilde(path_str));
        if path.is_dir() {
            self.recent_projects.push(path.clone());
            let proj = crate::project::Project::from_root(path.clone());
            self.update_project_list(|pl| {
                pl.touch(path.clone(), proj.name.clone());
            });
            self.project = Some(proj);
            self.refresh_git_branch();
            self.lsp.pending_root_change = Some(format!("file://{}", path.display()));
            self.set_status(format!("Added & switched to project: {}", path.display()));
        } else {
            self.set_status(format!("Not a directory: {}", path_str));
        }
    }

    /// `remove-project` — remove a directory from recent projects.
    pub fn remove_project(&mut self, path_str: &str) {
        let path = std::path::PathBuf::from(crate::file_picker::expand_tilde(path_str));
        let before = self.recent_projects.len();
        self.recent_projects.remove(&path);
        if self.recent_projects.len() < before {
            self.update_project_list(|pl| pl.remove(&path));
            self.set_status(format!("Removed project: {}", path.display()));
        } else {
            self.set_status(format!("Project not found: {}", path_str));
        }
    }

    /// `project-clean` — prune subprojects and missing entries from the project list.
    pub(crate) fn project_clean(&mut self) {
        let before: Vec<String> = self
            .project_list
            .projects
            .iter()
            .map(|e| e.root.display().to_string())
            .collect();
        self.update_project_list(|pl| {
            pl.prune_subprojects();
            pl.prune_missing();
        });
        let after: std::collections::HashSet<String> = self
            .project_list
            .projects
            .iter()
            .map(|e| e.root.display().to_string())
            .collect();
        let removed: Vec<&str> = before
            .iter()
            .filter(|p| !after.contains(p.as_str()))
            .map(|s| s.as_str())
            .collect();
        // Sync back to in-memory recent_projects
        self.recent_projects = crate::project::RecentProjects::default();
        self.project_list.sync_to_recent(&mut self.recent_projects);
        if removed.is_empty() {
            self.set_status(format!(
                "Project list clean: {} projects, nothing removed",
                after.len()
            ));
        } else {
            self.set_status(format!(
                "Removed {} project(s): {}",
                removed.len(),
                removed.join(", ")
            ));
        }
    }

    /// `project-forget` — open palette to select a project to remove.
    pub(crate) fn project_forget_palette(&mut self) {
        let roots: Vec<String> = self
            .project_list
            .sorted()
            .iter()
            .map(|e| e.root.display().to_string())
            .collect();
        if roots.is_empty() {
            self.set_status("No projects to forget");
            return;
        }
        let name_refs: Vec<&str> = roots.iter().map(|s| s.as_str()).collect();
        self.command_palette = Some(CommandPalette::for_forget_project(&name_refs));
        self.set_mode(Mode::CommandPalette);
    }

    /// Apply `mutate` to the freshest on-disk `projects.toml` and persist it
    /// (see `ProjectList::update`), replacing `self.project_list` with the
    /// merged result so concurrent additions from other `mae` processes
    /// aren't lost. Best-effort: a save failure is logged, not fatal — the
    /// in-memory mutation still applies.
    fn update_project_list(&mut self, mutate: impl FnOnce(&mut crate::project::ProjectList)) {
        let Some(data_dir) = self.mae_data_dir() else {
            mutate(&mut self.project_list);
            return;
        };
        let (project_list, (), saved) = crate::project::ProjectList::update(&data_dir, mutate);
        if let Err(e) = saved {
            tracing::warn!(error = %e, "failed to persist project list");
        }
        self.project_list = project_list;
    }

    /// `recent-files` — palette with all recent files.
    pub(crate) fn recent_files_palette(&mut self) {
        let files: Vec<String> = self
            .recent_files
            .list()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        if files.is_empty() {
            self.set_status("No recent files");
            return;
        }
        let name_refs: Vec<&str> = files.iter().map(|s| s.as_str()).collect();
        self.command_palette = Some(CommandPalette::for_recent_files(&name_refs));
        self.set_mode(Mode::CommandPalette);
    }
    /// Returns the active buffer's project root, falling back to the editor-wide project root.
    pub fn active_project_root(&self) -> Option<&std::path::Path> {
        let buf = self.active_buffer();
        if let Some(root) = &buf.project_root {
            return Some(root.as_path());
        }
        self.project.as_ref().map(|p| p.root.as_path())
    }

    /// Returns the git repository root, falling back to the project root.
    /// Walks up from the current project root looking for `.git`.
    /// This gives the VCS-level root rather than a subcrate Cargo.toml directory.
    pub fn git_or_project_root(&self) -> Option<std::path::PathBuf> {
        let start = self
            .project
            .as_ref()
            .map(|p| p.root.as_path())
            .or_else(|| self.active_buffer().project_root.as_deref())?;
        let mut dir = start.to_path_buf();
        loop {
            if dir.join(".git").exists() {
                return Some(dir);
            }
            if !dir.pop() {
                break;
            }
        }
        Some(start.to_path_buf())
    }
}
