//! Which files under a KB's root are that KB's org sources — the one rule
//! that every importer, checker and watcher asks (research 126, R1c).
//!
//! A file is in scope when it:
//! - ends in `.org` and is not the instance sentinel;
//! - has no path component *below the root* that starts with `.` (no hidden
//!   directory, no hidden file), as ripgrep, fd and Obsidian treat them;
//! - is not ignored by a `.gitignore` at the root or in a directory below it.
//!
//! **The per-KB override is a `.maeignore` file** (as `.rgignore` is to
//! ripgrep): gitignore syntax, read after the same directory's `.gitignore`, so
//! its `!pattern` lines bring back what git ignores (`!scratch/`) and its plain
//! lines exclude more. It is also the only way to bring back a hidden path
//! (`!.notes/`): a `.gitignore` negation never does, because `!*.org` there is
//! common and is not a request to index every tool's dot-directory. The override
//! lives in the tree, not in the registry, so it travels with the KB.
//!
//! **Only ignore files at or below the root count.** A KB registered at a path
//! its enclosing repository ignores (a local `.mae-kb/`, say) keeps all of its
//! files, and a KB's scope never depends on where it was cloned or on the
//! machine's global git excludes — two peers holding the same tree agree on
//! what the KB is.
//!
//! Why this exists: a KB root that holds gitignored scratch copies of its own
//! tree, or agents' git worktrees, made most of its ids appear in several files,
//! and the node MAE stored was whichever copy the walk reached first. A live
//! watcher on such a root would re-ingest every worktree edit over the canonical
//! node.
//!
//! @ai-caution: [kb-scope] Do NOT add another `.org` directory walker. Call
//! [`org_files`] (a full listing) or [`OrgScope::contains`] (one path, e.g. a
//! watcher event). Six hand-written walkers with no shared rule is what this
//! module replaced (principle #8).

use std::path::{Component, Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;

/// The per-KB override file. See the module docs.
pub const MAE_IGNORE: &str = ".maeignore";

/// The scope rule for one KB root: the root, plus every `.gitignore` and
/// `.maeignore` found at or below it, outermost first and `.maeignore` after
/// `.gitignore` within a directory (so the later rule wins, as in git).
#[derive(Debug, Clone)]
pub struct OrgScope {
    root: PathBuf,
    /// Each matcher, and whether it came from a `.maeignore`.
    ignores: Vec<(Gitignore, bool)>,
}

impl OrgScope {
    /// Build the rule for `root` and list its in-scope `.org` files, sorted.
    ///
    /// One walk does both: a directory's `.gitignore` is loaded when the walk
    /// enters it, before anything inside it is judged, and an out-of-scope
    /// directory is never entered.
    pub fn build(root: &Path) -> (Self, Vec<PathBuf>) {
        let (scope, files, _) = Self::walk(root);
        (scope, files)
    }

    /// [`build`](Self::build), also returning every in-scope directory below
    /// the root (not the root itself), sorted: what a watcher that cannot
    /// watch recursively for free (inotify) has to watch.
    pub fn walk(root: &Path) -> (Self, Vec<PathBuf>, Vec<PathBuf>) {
        let (scope, files, dirs, _) = Self::walk_counting_errors(root);
        (scope, files, dirs)
    }

    /// [`walk`](Self::walk), also counting the entries the walk could not
    /// read (a permission error, a filesystem that went away). A caller that
    /// removes what it did not see must not trust a listing that has gaps.
    pub fn walk_counting_errors(root: &Path) -> (Self, Vec<PathBuf>, Vec<PathBuf>, usize) {
        let mut errors = 0usize;
        let mut dirs = Vec::new();
        let mut scope = OrgScope {
            root: root.to_path_buf(),
            ignores: Vec::new(),
        };
        scope.load_dir(root);
        let mut files = Vec::new();
        let mut walker = walkdir::WalkDir::new(root).follow_links(false).into_iter();
        while let Some(entry) = walker.next() {
            let Ok(entry) = entry else {
                errors += 1;
                continue;
            };
            let path = entry.path();
            if entry.depth() == 0 {
                continue;
            }
            let is_dir = entry.file_type().is_dir();
            if is_dir {
                if scope.excluded(path, true) {
                    walker.skip_current_dir();
                } else {
                    scope.load_dir(path);
                    dirs.push(path.to_path_buf());
                }
                continue;
            }
            if entry.file_type().is_file() && scope.contains(path) {
                files.push(path.to_path_buf());
            }
        }
        files.sort();
        dirs.sort();
        (scope, files, dirs, errors)
    }

    /// The root this rule was built for.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Is `path` (a file) one of this KB's org sources? `false` for a path
    /// outside the root. Judged on the path alone, so it also answers for a
    /// file that was just removed.
    pub fn contains(&self, path: &Path) -> bool {
        is_org_name(path) && !self.excluded(path, false) && !self.parent_excluded(path)
    }

    /// Is any directory between the root and `path` excluded? As in git, a
    /// file under an excluded directory cannot be brought back by a pattern
    /// naming the file (`worktrees/` then `!*.org`): the walk never enters
    /// that directory, and a single-path judgement must agree with it.
    fn parent_excluded(&self, path: &Path) -> bool {
        let mut ancestors: Vec<&Path> = path
            .ancestors()
            .skip(1)
            .take_while(|a| *a != self.root && a.starts_with(&self.root))
            .collect();
        ancestors.reverse();
        ancestors.into_iter().any(|a| self.excluded(a, true))
    }

    /// Is `path` (a directory) inside the KB's scope — one a watcher should
    /// watch? Judged by the rules loaded when the scope was built: a new
    /// directory's own `.gitignore` counts from the next build.
    pub fn contains_dir(&self, path: &Path) -> bool {
        path == self.root
            || (path.starts_with(&self.root)
                && !self.excluded(path, true)
                && !self.parent_excluded(path))
    }

    /// Hidden below the root, outside the root, or ignored by a `.gitignore`.
    fn excluded(&self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return true;
        };
        // `..` would leave the root; refuse rather than reason about it.
        if rel.components().any(|c| matches!(c, Component::ParentDir)) {
            return true;
        }
        let hidden = rel.components().any(|c| match c {
            Component::Normal(s) => s.to_string_lossy().starts_with('.'),
            _ => false,
        });
        // Hidden starts out excluded; only a `.maeignore` negation lifts that.
        let mut ignored = hidden;
        for (gi, from_mae) in &self.ignores {
            // `matched_path_or_any_parents` panics on a path outside the
            // matcher's own directory, so only ancestors' files are asked.
            if !path.starts_with(gi.path()) {
                continue;
            }
            match gi.matched_path_or_any_parents(path, is_dir) {
                Match::Ignore(_) => ignored = true,
                Match::Whitelist(_) if *from_mae || !hidden => ignored = false,
                Match::Whitelist(_) | Match::None => {}
            }
        }
        ignored
    }

    /// Load `dir/.gitignore` then `dir/.maeignore`, where present. A file that
    /// can't be read or parsed contributes the rules it could parse (git does
    /// the same).
    fn load_dir(&mut self, dir: &Path) {
        for (name, from_mae) in [(".gitignore", false), (MAE_IGNORE, true)] {
            let file = dir.join(name);
            if !file.is_file() {
                continue;
            }
            let mut b = GitignoreBuilder::new(dir);
            let _ = b.add(&file);
            if let Ok(gi) = b.build() {
                self.ignores.push((gi, from_mae));
            }
        }
    }
}

/// The in-scope `.org` files under `root`, sorted. See the module docs.
pub fn org_files(root: &Path) -> Vec<PathBuf> {
    OrgScope::build(root).1
}

/// [`org_files`], and how many entries under `root` could not be read. Use
/// this where files missing from the listing are about to be deleted.
pub fn org_files_checked(root: &Path) -> (Vec<PathBuf>, usize) {
    let (_, files, _, errors) = OrgScope::walk_counting_errors(root);
    (files, errors)
}

fn is_org_name(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("org")
        && !crate::federation::is_instance_sentinel(path)
}

#[cfg(test)]
#[path = "org_tree_tests.rs"]
mod tests;
