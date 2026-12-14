//! An org tree as it is at a git revision, read without touching the
//! repository's working tree, index or HEAD.
//!
//! The tree's org files and its `.gitignore` / `.maeignore` files are copied
//! from the revision's objects into a fresh private temporary directory,
//! which is then read exactly as a working directory would be
//! ([`super::OrgTree::load`]), so the scope rule at a revision is the rule as
//! the revision wrote it. The directory is deleted when the read ends, on
//! success or failure.
//!
//! Only read-only plumbing runs (`rev-parse`, `ls-tree`, `cat-file`), with
//! argument vectors and never a shell, `--` before every path, and
//! `GIT_OPTIONAL_LOCKS=0`. The repository is the one containing DIR: the
//! `GIT_DIR`-family variables a hook or a worktree build may have exported
//! are removed, so they cannot point the read at another repository.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// Variables that would make git read a repository other than DIR's.
const REDIRECTING_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// Why a revision name is refused before git sees it, or `None`.
///
/// A leading `-` would be read as an option; `:` is the `REV:path` form,
/// which names a tree inside a commit (DIR already says which part of the
/// tree to read, and the two together would read the wrong path).
pub fn refuse_rev(rev: &str) -> Option<String> {
    if rev.is_empty() {
        return Some("the revision is empty".into());
    }
    if rev.starts_with('-') {
        return Some(format!("the revision {rev:?} starts with '-'"));
    }
    if rev.contains(':') {
        return Some(format!(
            "the revision {rev:?} contains ':'; name a commit and give the path as --dir"
        ));
    }
    if rev.chars().any(char::is_control) {
        return Some("the revision contains a control character".into());
    }
    None
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    for v in REDIRECTING_ENV {
        c.env_remove(v);
    }
    c.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(Stdio::null());
    c
}

/// Run `git -C dir ARGS` and return its stdout, or its stderr as the error.
fn git_out(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = git(dir)
        .args(args)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn line(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes)
        .trim_end_matches('\n')
        .to_string()
}

/// A private temporary directory, deleted on drop.
struct TempTree(PathBuf);

impl TempTree {
    fn new() -> Result<TempTree, String> {
        let base = std::env::temp_dir();
        for attempt in 0..16u32 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let p = base.join(format!(
                "mae-org-rev-{}-{nanos:x}-{attempt}",
                std::process::id()
            ));
            // `create_dir`, not `create_dir_all`: an existing path is never reused.
            match std::fs::create_dir(&p) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
                    }
                    return Ok(TempTree(p));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("{}: {e}", base.display())),
            }
        }
        Err("could not create a temporary directory".into())
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One file to copy out of the revision.
struct Entry {
    oid: String,
    /// Relative to DIR, every component a plain name.
    rel: PathBuf,
}

/// Whether a file of the tree is needed to read it as an org tree: an org
/// file or an ignore file. Nothing else affects any answer.
fn wanted(name: &str) -> bool {
    name.ends_with(".org") || name == ".gitignore" || name == crate::org_tree::MAE_IGNORE
}

/// `path` (repo-relative, from `ls-tree`) below `prefix`, as a safe relative
/// path, or `None` when it is outside the prefix or has a component that is
/// not a plain name (`..`, `.git`, an absolute part).
fn below(prefix: &str, path: &str) -> Option<PathBuf> {
    let rest = path.strip_prefix(prefix)?;
    let rel = Path::new(rest);
    let plain = rel.components().all(|c| match c {
        Component::Normal(s) => s != ".git",
        _ => false,
    });
    (plain && !rest.is_empty()).then(|| rel.to_path_buf())
}

fn list(top: &Path, tree: &str, prefix: &str) -> Result<Vec<Entry>, String> {
    let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", tree, "--"];
    if !prefix.is_empty() {
        args.push(prefix);
    }
    let raw = git_out(top, &args)?;
    let mut out = Vec::new();
    for rec in raw.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        let rec = String::from_utf8_lossy(rec);
        let Some((meta, path)) = rec.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (Some(mode), Some(kind), Some(oid)) = (meta.next(), meta.next(), meta.next()) else {
            continue;
        };
        // Regular files only: no symlink (120000), no submodule (160000).
        if kind != "blob" || !(mode == "100644" || mode == "100755") {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        if !wanted(name) {
            continue;
        }
        if let Some(rel) = below(prefix, path) {
            out.push(Entry {
                oid: oid.to_string(),
                rel,
            });
        }
    }
    Ok(out)
}

/// Write each entry's blob under `root`, through one `git cat-file --batch`.
fn extract(top: &Path, entries: &[Entry], root: &Path) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut child = git(top)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run git: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let requests: String = entries.iter().map(|e| format!("{}\n", e.oid)).collect();
    // Write from a thread: git answers while it reads, and a full pipe on
    // either side would otherwise deadlock.
    let writer = std::thread::spawn(move || {
        let r = stdin.write_all(requests.as_bytes());
        drop(stdin);
        r
    });
    let mut reader = BufReader::new(child.stdout.take().expect("piped stdout"));
    let result = (|| -> Result<(), String> {
        for e in entries {
            let mut header = String::new();
            reader
                .read_line(&mut header)
                .map_err(|err| format!("git cat-file: {err}"))?;
            let mut parts = header.split_whitespace();
            let (Some(_), Some(kind), Some(size)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(format!("git cat-file: {} is {}", e.oid, header.trim()));
            };
            if kind != "blob" {
                return Err(format!("git cat-file: {} is a {kind}", e.oid));
            }
            let size: usize = size
                .parse()
                .map_err(|_| format!("git cat-file: bad size {size:?}"))?;
            let mut body = vec![0; size + 1];
            reader
                .read_exact(&mut body)
                .map_err(|err| format!("git cat-file: {err}"))?;
            body.truncate(size);
            let dest = root.join(&e.rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|err| format!("{err}"))?;
            }
            std::fs::write(&dest, &body).map_err(|err| format!("{}: {err}", dest.display()))?;
        }
        Ok(())
    })();
    drop(reader);
    let _ = writer.join();
    let status = child.wait().map_err(|e| format!("git cat-file: {e}"))?;
    result?;
    if !status.success() {
        return Err("git cat-file failed".into());
    }
    Ok(())
}

/// Run `f` on the tree at `dir` as it is at revision `rev`, from a temporary
/// copy that is deleted afterwards. Errors: a refused or unknown revision,
/// a `dir` outside any git repository, or a `dir` the revision does not
/// hold.
pub fn with_revision<R>(dir: &Path, rev: &str, f: impl FnOnce(&Path) -> R) -> Result<R, String> {
    if let Some(why) = refuse_rev(rev) {
        return Err(why);
    }
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let top = git_out(dir, &["rev-parse", "--show-toplevel"])
        .map_err(|e| format!("{} is not in a git repository: {e}", dir.display()))?;
    let top = PathBuf::from(line(top));
    let prefix = line(git_out(dir, &["rev-parse", "--show-prefix"])?);
    let spec = format!("{rev}^{{tree}}");
    let tree = git_out(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ],
    )
    .map_err(|_| format!("no revision {rev:?} in the repository at {}", dir.display()))?;
    let tree = line(tree);
    if !prefix.is_empty() {
        // The directory itself must exist at the revision.
        let held = git_out(
            &top,
            &[
                "ls-tree",
                "--full-tree",
                &tree,
                "--",
                prefix.trim_end_matches('/'),
            ],
        )?;
        if held.is_empty() {
            return Err(format!(
                "{} does not exist at revision {rev:?}",
                dir.display()
            ));
        }
    }
    let entries = list(&top, &tree, &prefix)?;
    let tmp = TempTree::new()?;
    extract(&top, &entries, &tmp.0)?;
    Ok(f(&tmp.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_that_look_like_options_or_paths_are_refused() {
        for bad in ["", "-x", "--output=/tmp/x", "HEAD:notes", "a\nb"] {
            assert!(refuse_rev(bad).is_some(), "{bad:?} accepted");
        }
        for good in ["HEAD", "HEAD~1", "main", "v0.14.1", "abc123", "@{u}"] {
            assert_eq!(refuse_rev(good), None, "{good:?} refused");
        }
    }

    #[test]
    fn only_plain_paths_below_the_prefix_are_extracted() {
        assert_eq!(below("notes/", "notes/a.org"), Some("a.org".into()));
        assert_eq!(below("", "a/b.org"), Some("a/b.org".into()));
        assert_eq!(below("notes/", "other/a.org"), None);
        assert_eq!(below("", "../a.org"), None);
        assert_eq!(below("", "x/.git/a.org"), None);
        assert_eq!(below("", "/abs.org"), None);
    }
}
