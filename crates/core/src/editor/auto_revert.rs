//! Keeping file buffers current with their files (research 126, R2).
//!
//! Agents and other tools edit files MAE has open. Before this, a buffer was
//! checked only when the user switched to it or the GUI regained focus, and a
//! clean buffer that had changed got a y/n prompt; agents compensated by
//! calling `revert-buffer` hundreds of times a week.
//!
//! The rule follows Emacs's `global-auto-revert-mode`, whose behaviour is the
//! settled prior art (`docs/research/126-event-driven-refresh-prior-art.md`):
//! - a **clean** buffer is reloaded, keeping each window's cursor line;
//! - a **dirty** buffer is never reloaded — the user is told once per change
//!   on disk, and `file-changed-on-disk` fires;
//! - a buffer shared for collaborative editing is never reloaded here, since
//!   a wholesale reload would be broadcast to every peer as a rewrite.
//!
//! Only buffers shown in a window are checked, every `auto_revert_interval_ms`
//! (a `stat` each). A hidden buffer is checked when it is shown again
//! (`check_and_reload_buffer`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use super::Editor;

/// Auto-revert's options and bookkeeping.
#[derive(Debug)]
pub struct AutoRevertState {
    /// Reload clean buffers whose file changed (`auto_revert`).
    pub enabled: bool,
    /// Minimum time between checks of the visible buffers
    /// (`auto_revert_interval_ms`).
    pub interval_ms: u64,
    last_check: Option<Instant>,
    /// Dirty buffers already told about, by path, with the disk mtime they
    /// were told about: one notice per change on disk, not one per check.
    flagged: HashMap<PathBuf, SystemTime>,
}

impl Default for AutoRevertState {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_ms: 2000,
            last_check: None,
            flagged: HashMap::new(),
        }
    }
}

/// What a disk change means for one buffer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DiskChange {
    /// Unchanged on disk, or no file behind it.
    None,
    /// Clean and changed: reload it.
    Reload,
    /// Unsaved edits and changed on disk: tell the user, never reload.
    Conflict,
    /// Shared for collaborative editing: tell the user, never reload.
    Shared,
}

impl Editor {
    /// Classify buffer `idx` against its file. Pure apart from one `stat`.
    pub(crate) fn disk_change(&self, idx: usize) -> DiskChange {
        let Some(buf) = self.buffers.get(idx) else {
            return DiskChange::None;
        };
        if !buf.check_disk_changed() {
            return DiskChange::None;
        }
        if buf.modified {
            DiskChange::Conflict
        } else if buf.sync_doc.is_some() {
            DiskChange::Shared
        } else {
            DiskChange::Reload
        }
    }

    /// The idle-tick half: check the buffers shown in windows, at most every
    /// `auto_revert_interval_ms`. Returns whether anything visible changed.
    pub fn auto_revert_visible_buffers(&mut self) -> bool {
        if !self.auto_revert.enabled {
            return false;
        }
        let due = self
            .auto_revert
            .last_check
            .is_none_or(|t| t.elapsed().as_millis() as u64 >= self.auto_revert.interval_ms);
        if !due {
            return false;
        }
        self.auto_revert.last_check = Some(Instant::now());
        let mut shown: Vec<usize> = self
            .window_mgr
            .iter_windows()
            .map(|w| w.buffer_idx)
            .collect();
        shown.sort_unstable();
        shown.dedup();
        let mut changed = false;
        for idx in shown {
            changed |= self.apply_disk_change(idx);
        }
        changed
    }

    /// Act on buffer `idx`'s disk state. Shared by the idle check and by
    /// `check_and_reload_buffer` (buffer switch, focus regained). Returns
    /// whether the buffer was reloaded.
    pub(crate) fn apply_disk_change(&mut self, idx: usize) -> bool {
        match self.disk_change(idx) {
            DiskChange::None => false,
            DiskChange::Reload if self.auto_revert.enabled => self.auto_revert_reload(idx),
            DiskChange::Reload => {
                let name = self.buffers[idx].name.clone();
                if self.flag_once(idx) {
                    let question = format!("{name} changed on disk. Reload? (y/n)");
                    self.mini_dialog = Some(crate::command_palette::MiniDialogState::confirm(
                        question,
                        crate::command_palette::MiniDialogContext::RevertBuffer { buf_idx: idx },
                    ));
                }
                false
            }
            DiskChange::Conflict | DiskChange::Shared => {
                if self.flag_once(idx) {
                    let name = self.buffers[idx].name.clone();
                    let why = if self.buffers[idx].modified {
                        "This buffer has unsaved changes — the external edit was NOT applied."
                    } else {
                        "This buffer is shared for collaborative editing — the external edit \
                         was NOT applied. Revert it explicitly to take the file's version."
                    };
                    // ADR-024's motivating example (issue #79): routed onto the
                    // notification bus, not a clobberable status line.
                    self.notify(
                        crate::notifications::Notification::warning(
                            "file",
                            format!("{name} changed on disk"),
                        )
                        .body(why)
                        .key(format!("file-changed-on-disk:{name}")),
                    );
                    self.fire_hook("file-changed-on-disk");
                }
                false
            }
        }
    }

    /// Record that buffer `idx`'s current disk version has been reported.
    /// Returns `false` if it already was.
    fn flag_once(&mut self, idx: usize) -> bool {
        let buf = &self.buffers[idx];
        let Some(path) = buf.file_path().map(|p| p.to_path_buf()) else {
            return true;
        };
        let Some(mtime) = std::fs::metadata(&path).and_then(|m| m.modified()).ok() else {
            return true;
        };
        if self.auto_revert.flagged.get(&path) == Some(&mtime) {
            return false;
        }
        self.auto_revert.flagged.insert(path, mtime);
        true
    }

    /// Reload a clean buffer from its file, keeping every window's cursor on
    /// the same line (clamped), as `auto-revert-mode` keeps point.
    fn auto_revert_reload(&mut self, idx: usize) -> bool {
        self.fire_hook("before-revert");
        if let Err(e) = self.buffers[idx].reload_from_disk() {
            self.set_status(format!(
                "Auto-revert of {} failed: {e}",
                self.buffers[idx].name
            ));
            return false;
        }
        if let Some(p) = self.buffers[idx].file_path() {
            self.auto_revert.flagged.remove(p);
        }
        self.clamp_all_cursors();
        self.fire_hook("after-revert");
        self.set_status(format!(
            "Reverted {} (changed on disk)",
            self.buffers[idx].name
        ));
        self.mark_full_redraw();
        true
    }
}

#[cfg(test)]
#[path = "auto_revert_tests.rs"]
mod tests;
