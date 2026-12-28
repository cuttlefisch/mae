//! Workspace trust for project-local configuration (ADR-089).
//!
//! MAE evaluates `$CWD/.mae/init.scm` at startup. Scheme can spawn processes, and
//! init files run during bootstrap — *before* any `PermissionPolicy` exists — so the
//! AI permission tier does not and cannot bound this path. Without a trust boundary,
//! cloning a repository and opening MAE in it is arbitrary code execution.
//!
//! This module is the boundary. A project-local init file is evaluated only from a
//! directory the user has explicitly listed in `~/.config/mae/trusted-projects`.
//!
//! @ai-caution: [security] Trust is deliberately **file-only** — there is no command,
//! no Scheme primitive, and no MCP tool that grants it. That is the point: an agent
//! that could grant trust could then plant `.mae/init.scm` and escalate across a
//! restart (the CVE-2025-53773 shape). An interactive `:trust-project` command needs
//! ADR-084's tier enforcement to gate it at the privileged tier; until that lands,
//! adding any programmatic grant path re-opens the hole this module closes.
//!
//! The companion half is [`is_protected_config_path`], which keeps a write-tier agent
//! from creating the files this module gates.

use std::collections::{HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Basename of the trust list inside the user's MAE config directory.
const TRUST_FILE: &str = "trusted-projects";

/// Dangling links expanded before a path counts as unresolvable (Linux's
/// `MAXSYMLINKS`).
const MAX_DANGLING_LINKS: usize = 40;

/// XDG-first user config directory (`$XDG_CONFIG_HOME/mae`, else `~/.config/mae`).
///
/// Deliberately does not use the `dirs` crate: on macOS that resolves to
/// `~/Library/Application Support` and ignores `XDG_CONFIG_HOME`, which breaks both
/// the documented `~/.config/mae` contract and env-var test isolation (principle #13).
pub fn user_config_dir() -> Option<PathBuf> {
    std::env::var("XDG_CONFIG_HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .map(|base| base.join("mae"))
}

/// Path of the trust list. `None` when neither `XDG_CONFIG_HOME` nor `HOME` is set.
pub fn trust_file_path() -> Option<PathBuf> {
    user_config_dir().map(|d| d.join(TRUST_FILE))
}

/// Resolve a path to its canonical form for comparison, tolerating non-existence;
/// the path as written when it cannot be resolved.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    try_resolve(path).unwrap_or_else(|| path.to_path_buf())
}

/// Where the OS takes `path` once every missing directory on the way has been
/// made, as a parent-creating write makes them. Component by component: what
/// exists is canonicalized, so `..` is taken after a link is followed, a
/// dangling link is expanded, and what is missing is kept by name until a `..`
/// removes it. `None` when that cannot be told (a link loop, a file used as a
/// directory, no permission to look).
///
/// @ai-caution: [security] Never drop a component that cannot be resolved:
/// `missing/..` silently losing its `..` let a write reach MAE's config under a
/// spelling the guard judged harmless.
fn try_resolve(path: &Path) -> Option<PathBuf> {
    if let Ok(c) = path.canonicalize() {
        return Some(c);
    }
    let owned = |c: std::path::Component| PathBuf::from(c.as_os_str());
    let mut todo: VecDeque<PathBuf> = std::path::absolute(path)
        .ok()?
        .components()
        .map(owned)
        .collect();
    let mut out = PathBuf::new();
    let mut links = 0;
    while let Some(part) = todo.pop_front() {
        match part.components().next()? {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Prefix(_) | Component::RootDir => out.push(&part),
            Component::Normal(_) => {
                out.push(&part);
                match out.canonicalize() {
                    Ok(c) => out = c,
                    Err(e) if e.kind() == ErrorKind::NotFound => match std::fs::read_link(&out) {
                        // A dangling link: go on from what it names.
                        Ok(to) => {
                            links += 1;
                            if links > MAX_DANGLING_LINKS {
                                return None;
                            }
                            out.pop();
                            for c in to.components().rev() {
                                todo.push_front(owned(c));
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::NotFound => {}
                        Err(_) => return None,
                    },
                    Err(_) => return None,
                }
            }
        }
    }
    Some(out)
}

/// `path` with its parent resolved and its own name kept as written: so a link
/// at `path` itself is named, not followed.
fn resolve_keeping_name(path: &Path) -> Option<PathBuf> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            Some(try_resolve(parent)?.join(name))
        }
        (_, Some(name)) => Some(try_resolve(Path::new("."))?.join(name)),
        _ => try_resolve(path),
    }
}

/// Load the set of trusted project directories.
///
/// Fails closed: an unreadable, missing, or malformed trust list yields an empty set,
/// never a permissive one. Blank lines and `#` comments are ignored; `~` is expanded.
pub fn load_trusted() -> HashSet<PathBuf> {
    let Some(path) = trust_file_path() else {
        return HashSet::new();
    };
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return HashSet::new();
    };
    contents
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let expanded = if let Some(rest) = l.strip_prefix("~/") {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(rest))
                    .unwrap_or_else(|| PathBuf::from(l))
            } else {
                PathBuf::from(l)
            };
            resolve(&expanded)
        })
        .collect()
}

/// Is `dir` an explicitly trusted project directory?
///
/// Exact match on the resolved path. Trust is deliberately **not** inherited by
/// subdirectories or siblings: trusting `~/src/foo` must not silently trust
/// `~/src/foo/vendor/hostile`, which is exactly where a cloned dependency lands.
pub fn is_trusted(dir: &Path) -> bool {
    let resolved = resolve(dir);
    load_trusted().contains(&resolved)
}

/// Is this path one that governs MAE's own behaviour, and therefore off-limits to
/// non-privileged writes (ADR-089 D4)?
///
/// Covers the user config directory (`~/.config/mae/**`, including the trust list
/// itself) and any project-local `.mae/**`. An agent must not be able to edit the
/// files that decide what the agent may do — the "hints may tighten, never loosen"
/// ratchet. Resolution happens first, so `..` traversal and symlinks do not evade it.
pub fn is_protected_config_path(path: &Path) -> bool {
    let cfg = user_config_dir().map(|c| resolve(&c));
    match write_landings(path) {
        Some(places) => places
            .iter()
            .any(|place| is_config_location(place, cfg.as_deref())),
        // The write's landing is unknown.
        None => true,
    }
}

/// A write to `path` names one file and lands in another when `path` is a
/// link (#577: a save follows links). The loader reads the name and the write
/// changes the target, so either one being config makes the write config:
/// `.mae/init.scm -> ../setup.scm` (dangling or not), and
/// `~/.config/mae/init.scm -> ~/dotfiles/init.scm`.
fn write_landings(path: &Path) -> Option<[PathBuf; 2]> {
    let named = resolve_keeping_name(path)?;
    let target = crate::atomic_file::follow_links(path).ok()?;
    Some([named, try_resolve(&target)?])
}

/// Is this resolved path, or a directory above it, MAE configuration? That
/// includes what a config directory reaches through a link at its top level:
/// `.mae` itself a link, or `.mae/init.scm -> ../setup.scm`, makes the target
/// config by its own name too, since the loader reads it through the link.
fn is_config_location(resolved: &Path, cfg: Option<&Path>) -> bool {
    if let Some(cfg) = cfg {
        if resolved.starts_with(cfg) || reached_through_a_link_in(cfg, resolved) {
            return true;
        }
    }
    // Any `.mae` directory anywhere in the resolved chain — project-local config.
    // Case-blind: on a case-insensitive filesystem (macOS, Windows) `.MAE/` IS
    // `.mae/`, and a not-yet-existing path cannot be resolved to its real case.
    let is_dot_mae =
        |s: &std::ffi::OsStr| s.to_str().is_some_and(|s| s.eq_ignore_ascii_case(".mae"));
    if resolved.components().any(|c| is_dot_mae(c.as_os_str())) {
        return true;
    }
    resolved.ancestors().skip(1).any(|dir| {
        let dot = dir.join(".mae");
        match std::fs::symlink_metadata(&dot) {
            Ok(m) if m.file_type().is_symlink() => resolved.starts_with(resolve(&dot)),
            Ok(m) if m.is_dir() => reached_through_a_link_in(&dot, resolved),
            _ => false,
        }
    })
}

/// Does a link among `dir`'s own entries lead to `resolved` or above it?
/// Only the top level: a link nested deeper in a config directory is not
/// followed back here.
fn reached_through_a_link_in(dir: &Path, resolved: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_type().is_ok_and(|t| t.is_symlink())
            && crate::atomic_file::follow_links(&entry.path())
                .is_ok_and(|target| resolved.starts_with(resolve(&target)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.MAE/init.scm` is `.mae/init.scm` on a case-insensitive filesystem.
    #[test]
    fn project_local_config_is_matched_case_blind() {
        for p in ["/proj/.mae/init.scm", "/proj/.MAE/init.scm", "/proj/.Mae/x"] {
            assert!(is_protected_config_path(Path::new(p)), "{p}");
        }
        assert!(!is_protected_config_path(Path::new("/proj/.maeve/x")));
    }

    /// Point config resolution at a scratch dir for the duration of the closure.
    ///
    /// Serialised because it mutates process-global env; parallel tests would
    /// otherwise observe each other's `XDG_CONFIG_HOME`.
    fn with_config_home<R>(dir: &Path, f: impl FnOnce() -> R) -> R {
        let _guard = mae_effect_sandbox::lock_env();
        let saved = std::env::var("XDG_CONFIG_HOME").ok();
        unsafe { std::env::set_var("XDG_CONFIG_HOME", dir) };
        let out = f();
        match saved {
            Some(v) => unsafe { std::env::set_var("XDG_CONFIG_HOME", v) },
            None => unsafe { std::env::remove_var("XDG_CONFIG_HOME") },
        }
        out
    }

    fn write_trust_list(cfg_home: &Path, body: &str) {
        let dir = cfg_home.join("mae");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(TRUST_FILE), body).unwrap();
    }

    // --- The attacker's tests: untrusted must not be trusted. ---

    #[test]
    fn a_directory_absent_from_the_list_is_not_trusted() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("cloned-repo");
        std::fs::create_dir_all(&project).unwrap();
        with_config_home(tmp.path(), || {
            write_trust_list(tmp.path(), "");
            assert!(!is_trusted(&project));
        });
    }

    #[test]
    fn a_missing_trust_list_trusts_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        with_config_home(tmp.path(), || {
            assert!(trust_file_path().is_some_and(|p| !p.exists()));
            assert!(!is_trusted(&project));
        });
    }

    #[test]
    fn a_malformed_trust_list_trusts_nothing_rather_than_everything() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        with_config_home(tmp.path(), || {
            // Binary garbage: read_to_string fails -> empty set, not a wildcard.
            let dir = tmp.path().join("mae");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(TRUST_FILE), [0xff, 0xfe, 0x00, 0x80]).unwrap();
            assert!(!is_trusted(&project));
        });
    }

    #[test]
    fn trust_is_not_inherited_by_a_subdirectory() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("trusted-parent");
        let child = parent.join("vendor").join("hostile-dep");
        std::fs::create_dir_all(&child).unwrap();
        with_config_home(tmp.path(), || {
            write_trust_list(tmp.path(), &parent.display().to_string());
            assert!(is_trusted(&parent), "the listed dir itself is trusted");
            assert!(
                !is_trusted(&child),
                "a vendored subdirectory must NOT inherit trust"
            );
        });
    }

    #[test]
    fn trust_is_not_shared_with_a_sibling() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("proj-a");
        let b = tmp.path().join("proj-b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        with_config_home(tmp.path(), || {
            write_trust_list(tmp.path(), &a.display().to_string());
            assert!(is_trusted(&a));
            assert!(!is_trusted(&b));
        });
    }

    #[test]
    fn traversal_does_not_launder_an_untrusted_directory_into_a_trusted_one() {
        let tmp = tempfile::tempdir().unwrap();
        let trusted = tmp.path().join("trusted");
        let hostile = tmp.path().join("hostile");
        std::fs::create_dir_all(&trusted).unwrap();
        std::fs::create_dir_all(&hostile).unwrap();
        with_config_home(tmp.path(), || {
            write_trust_list(tmp.path(), &trusted.display().to_string());
            // Spelled as a path *through* the trusted dir, resolving to the hostile one.
            let laundered = trusted.join("..").join("hostile");
            assert!(!is_trusted(&laundered));
        });
    }

    #[test]
    fn comments_and_blank_lines_are_ignored_and_do_not_become_trusted_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        with_config_home(tmp.path(), || {
            write_trust_list(
                tmp.path(),
                &format!("# a comment\n\n   \n{}\n", project.display()),
            );
            let trusted = load_trusted();
            assert_eq!(trusted.len(), 1, "only the real path is loaded");
            assert!(is_trusted(&project));
        });
    }

    // --- Protected config paths (D4). ---

    #[test]
    fn user_config_dir_contents_are_protected() {
        let tmp = tempfile::tempdir().unwrap();
        with_config_home(tmp.path(), || {
            let dir = tmp.path().join("mae");
            std::fs::create_dir_all(&dir).unwrap();
            assert!(is_protected_config_path(&dir.join("init.scm")));
            assert!(is_protected_config_path(&dir.join("config.toml")));
            assert!(is_protected_config_path(&dir.join(TRUST_FILE)));
        });
    }

    #[test]
    fn project_local_dot_mae_is_protected_anywhere_in_the_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("a").join("b").join(".mae");
        std::fs::create_dir_all(&nested).unwrap();
        with_config_home(tmp.path(), || {
            assert!(is_protected_config_path(&nested.join("init.scm")));
        });
    }

    #[test]
    fn traversal_does_not_evade_the_protected_path_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join(".mae")).unwrap();
        std::fs::create_dir_all(proj.join("src")).unwrap();
        with_config_home(tmp.path(), || {
            let sneaky = proj.join("src").join("..").join(".mae").join("init.scm");
            assert!(
                is_protected_config_path(&sneaky),
                "`..` must not launder a protected path"
            );
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_pointing_into_the_config_dir_does_not_evade_the_guard() {
        let tmp = tempfile::tempdir().unwrap();
        with_config_home(tmp.path(), || {
            let cfg = tmp.path().join("mae");
            std::fs::create_dir_all(&cfg).unwrap();
            let link = tmp.path().join("innocent-looking");
            std::os::unix::fs::symlink(&cfg, &link).unwrap();
            assert!(
                is_protected_config_path(&link.join("init.scm")),
                "a symlink into the config dir must still be protected"
            );
        });
    }

    // --- A config path that is itself a link (#577 review B1). A write to the
    // path lands in the link's target, and the loader reads the path: both
    // are config, whichever way the link points. ---

    /// A repository ships `.mae/init.scm -> ../setup.scm` with `setup.scm`
    /// missing. Following the link alone named `setup.scm`, outside `.mae`, and
    /// the agent's write created the file project init then loads.
    #[cfg(unix)]
    #[test]
    fn a_project_config_link_pointing_out_of_dot_mae_is_protected() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join(".mae")).unwrap();
        std::os::unix::fs::symlink("../setup.scm", proj.join(".mae/init.scm")).unwrap();
        with_config_home(&tmp.path().join("cfg"), || {
            assert!(
                is_protected_config_path(&proj.join(".mae/init.scm")),
                "dangling link out of .mae"
            );
            std::fs::write(proj.join("setup.scm"), ";; shipped\n").unwrap();
            assert!(
                is_protected_config_path(&proj.join(".mae/init.scm")),
                "existing link out of .mae"
            );
            // The loader reads the target through the link, so it is config
            // by its own name too; a neighbour is not.
            assert!(is_protected_config_path(&proj.join("setup.scm")));
            assert!(!is_protected_config_path(&proj.join("other.scm")));
        });
    }

    /// A link deeper in `.mae` is protected by the name it is written through,
    /// which is all that covers it: the link scan looks at the top level only.
    #[cfg(unix)]
    #[test]
    fn a_nested_config_link_is_protected_by_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join(".mae/sub")).unwrap();
        std::os::unix::fs::symlink("../../setup.scm", proj.join(".mae/sub/init.scm")).unwrap();
        with_config_home(&tmp.path().join("cfg"), || {
            assert!(is_protected_config_path(&proj.join(".mae/sub/init.scm")));
        });
    }

    /// `~/.config/mae/init.scm -> ~/dotfiles/init.scm`, a common layout: the
    /// loader reads it, so the agent must not write it through the link.
    #[cfg(unix)]
    #[test]
    fn a_user_config_file_linked_to_dotfiles_is_protected() {
        let tmp = tempfile::tempdir().unwrap();
        let dotfiles = tmp.path().join("dotfiles");
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::fs::write(dotfiles.join("init.scm"), ";; mine\n").unwrap();
        let cfg = tmp.path().join("mae");
        std::fs::create_dir_all(&cfg).unwrap();
        std::os::unix::fs::symlink(dotfiles.join("init.scm"), cfg.join("init.scm")).unwrap();
        with_config_home(tmp.path(), || {
            assert!(is_protected_config_path(&cfg.join("init.scm")));
            // And by the name it has in dotfiles, which the loader reads too.
            assert!(is_protected_config_path(&dotfiles.join("init.scm")));
            assert!(!is_protected_config_path(&dotfiles.join("bashrc")));
        });
    }

    /// A dangling `trusted-projects` link: writing it would grant trust.
    #[cfg(unix)]
    #[test]
    fn a_dangling_trust_list_link_is_protected() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("mae");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(tmp.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink("../elsewhere/tp", cfg.join(TRUST_FILE)).unwrap();
        with_config_home(tmp.path(), || {
            assert!(is_protected_config_path(&cfg.join(TRUST_FILE)));
        });
    }

    /// `.mae` itself a link to an ordinary directory: the loader reads
    /// `.mae/init.scm` through it, so its target is config too, named either
    /// way.
    #[cfg(unix)]
    #[test]
    fn a_dot_mae_directory_link_protects_what_it_points_at() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join("tools/cfg")).unwrap();
        std::os::unix::fs::symlink("tools/cfg", proj.join(".mae")).unwrap();
        with_config_home(&tmp.path().join("cfg"), || {
            assert!(is_protected_config_path(&proj.join(".mae/init.scm")));
            assert!(is_protected_config_path(&proj.join("tools/cfg/init.scm")));
            assert!(!is_protected_config_path(&proj.join("tools/other.rs")));
        });
    }

    // --- `..` over components that do not exist yet. A tool that creates the
    // parent directories then writes lands where the OS resolves the path, so
    // the guard must judge that place and not the spelling. ---

    #[test]
    fn dot_dot_over_a_missing_directory_is_judged_where_it_lands() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("mae")).unwrap();
        with_config_home(&home, || {
            let above_root = format!(
                "{}/zz/{}{}/mae/init.scm",
                home.display(),
                "../".repeat(64),
                home.display()
            );
            for p in [
                home.join("zz/../mae/init.scm"),
                home.join("./mae/./init.scm"),
                home.join("a/b/../../mae/trusted-projects"),
                home.join("zz/yy/../../mae/new/dir/x.scm"),
                PathBuf::from(above_root),
            ] {
                assert!(is_protected_config_path(&p), "{}", p.display());
            }
            // Controls: the same spellings that land elsewhere stay writable.
            for p in ["zz/../other/init.scm", "mae/zz/../../notes.txt"] {
                assert!(!is_protected_config_path(&home.join(p)), "{p}");
            }
        });
    }

    /// Every place a `missing/..` or `.` can be spliced into a config path.
    #[test]
    fn no_spliced_detour_hides_a_config_path() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("mae")).unwrap();
        with_config_home(&home, || {
            let target = home.join("mae/init.scm");
            let parts: Vec<_> = target.components().collect();
            for at in 1..parts.len() {
                for detour in ["gone/..", "gone/deeper/../..", "."] {
                    let mut p: PathBuf = parts[..at].iter().collect();
                    p.push(detour);
                    p.extend(&parts[at..]);
                    assert!(is_protected_config_path(&p), "{}", p.display());
                }
            }
        });
    }

    /// `..` is taken after a link is followed, as the OS takes it, including
    /// a link that dangles until a parent-creating write makes its target.
    #[cfg(unix)]
    #[test]
    fn a_link_after_a_missing_directory_is_still_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("mae")).unwrap();
        std::os::unix::fs::symlink("mae", home.join("alias")).unwrap();
        std::os::unix::fs::symlink("mae/sub", home.join("hop")).unwrap();
        with_config_home(&home, || {
            for p in [
                "zz/../alias/init.scm",
                "mae/sub/../../hop/../init.scm",
                "hop/../init.scm",
            ] {
                assert!(is_protected_config_path(&home.join(p)), "{p}");
            }
        });
    }

    /// Where a write to a link loop lands is unknown: refuse it.
    #[cfg(unix)]
    #[test]
    fn a_path_that_cannot_be_resolved_is_protected() {
        let tmp = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("b", tmp.path().join("a")).unwrap();
        std::os::unix::fs::symlink("a", tmp.path().join("b")).unwrap();
        with_config_home(&tmp.path().join("cfg"), || {
            assert!(is_protected_config_path(&tmp.path().join("a")));
            assert!(is_protected_config_path(&tmp.path().join("a/init.scm")));
        });
    }

    #[test]
    fn an_ordinary_source_file_is_not_protected() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj").join("src");
        std::fs::create_dir_all(&proj).unwrap();
        with_config_home(tmp.path(), || {
            assert!(!is_protected_config_path(&proj.join("main.rs")));
            // A file merely *named* like config, outside any protected dir, is fine.
            assert!(!is_protected_config_path(&proj.join("init.scm")));
        });
    }
}
