//! The scope rule, tried against the trees that broke the old walkers: scratch
//! copies, agents' worktrees, hidden files, nested and negated ignores, and a KB
//! registered at a path its enclosing repository ignores.

use super::*;
use std::fs;

fn touch(root: &Path, rel: &str) -> PathBuf {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, ":PROPERTIES:\n:ID: x\n:END:\n#+title: x\n").unwrap();
    p
}

fn rels(root: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|p| {
            p.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// A tree shaped like the one in the study: canonical notes, a gitignored
/// scratch copy, an agent worktree under a hidden directory.
fn study_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "scratch/\n*.tmp.org\n").unwrap();
    touch(r, "notes/a.org");
    touch(r, "notes/deep/b.org");
    touch(r, "scratch/copy/notes/a.org");
    touch(r, ".claude/worktrees/w1/notes/a.org");
    touch(r, "notes/.hidden.org");
    touch(r, "notes/draft.tmp.org");
    touch(r, "eor-instance.org");
    fs::write(r.join("notes/readme.md"), "not org").unwrap();
    d
}

#[test]
fn only_canonical_notes_are_in_scope() {
    let d = study_tree();
    let files = org_files(d.path());
    assert_eq!(
        rels(d.path(), &files),
        vec!["notes/a.org", "notes/deep/b.org"]
    );
}

/// The watcher judges one path at a time; it must agree with the listing on
/// every file in the tree, listed or not, or a live edit and a reimport would
/// disagree about what the KB is.
#[test]
fn contains_agrees_with_the_listing_on_every_file() {
    let d = study_tree();
    let (scope, files) = OrgScope::build(d.path());
    for entry in walkdir::WalkDir::new(d.path()) {
        let entry = entry.unwrap();
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        assert_eq!(
            scope.contains(p),
            files.iter().any(|f| f == p),
            "contains() and org_files() disagree on {}",
            p.display()
        );
    }
}

#[test]
fn a_removed_file_is_judged_by_its_path() {
    let d = study_tree();
    let (scope, _) = OrgScope::build(d.path());
    let gone = d.path().join("notes/a.org");
    fs::remove_file(&gone).unwrap();
    assert!(scope.contains(&gone));
    let gone_scratch = d.path().join("scratch/copy/notes/a.org");
    fs::remove_file(&gone_scratch).unwrap();
    assert!(!scope.contains(&gone_scratch));
}

#[test]
fn a_deeper_ignore_file_overrides_a_shallower_one() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "*.org\n!keep/\n").unwrap();
    fs::create_dir_all(r.join("keep")).unwrap();
    fs::write(r.join("keep/.gitignore"), "!*.org\nlocal.org\n").unwrap();
    touch(r, "top.org");
    touch(r, "keep/kept.org");
    touch(r, "keep/local.org");
    assert_eq!(rels(r, &org_files(r)), vec!["keep/kept.org"]);
}

/// Ignore files above the root never count: a KB registered at a path its
/// repository ignores keeps every file.
#[test]
fn ignore_files_above_the_root_do_not_count() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join(".gitignore"), ".kb/\n*.org\n").unwrap();
    let root = d.path().join(".kb");
    touch(&root, "a.org");
    touch(&root, "sub/b.org");
    assert_eq!(rels(&root, &org_files(&root)), vec!["a.org", "sub/b.org"]);
}

#[test]
fn paths_outside_the_root_are_never_in_scope() {
    let d = study_tree();
    let (scope, _) = OrgScope::build(&d.path().join("notes"));
    assert!(scope.contains(&d.path().join("notes/a.org")));
    assert!(!scope.contains(&d.path().join("other/a.org")));
    assert!(!scope.contains(&d.path().join("notes/../escape.org")));
}

#[test]
fn an_ignored_directory_is_not_entered() {
    // A directory the walk prunes must not have its own `.gitignore` loaded:
    // its negation would otherwise resurrect files under an ignored parent.
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "scratch/\n").unwrap();
    fs::create_dir_all(r.join("scratch")).unwrap();
    fs::write(r.join("scratch/.gitignore"), "!*.org\n").unwrap();
    touch(r, "scratch/a.org");
    touch(r, "n.org");
    let (scope, files) = OrgScope::build(r);
    assert_eq!(rels(r, &files), vec!["n.org"]);
    assert!(!scope.contains(&r.join("scratch/a.org")));
}

/// `.maeignore` is the per-KB override: it brings back a gitignored directory
/// and a hidden one, and excludes more; a `.gitignore` negation never brings
/// back a hidden path.
#[test]
fn maeignore_overrides_and_gitignore_negation_does_not_unhide() {
    let d = study_tree();
    let r = d.path();
    // A `.gitignore` negation alone: the hidden worktree stays out.
    fs::write(r.join(".gitignore"), "scratch/\n*.tmp.org\n!.claude/\n").unwrap();
    assert_eq!(
        rels(r, &org_files(r)),
        vec!["notes/a.org", "notes/deep/b.org"]
    );

    fs::write(r.join(MAE_IGNORE), "!scratch/\n!.claude/\nnotes/deep/\n").unwrap();
    let (scope, files) = OrgScope::build(r);
    assert_eq!(
        rels(r, &files),
        vec![
            ".claude/worktrees/w1/notes/a.org",
            "notes/a.org",
            "scratch/copy/notes/a.org",
        ]
    );
    // The single-path judgement agrees (the watcher's view).
    assert!(scope.contains(&r.join("scratch/copy/notes/a.org")));
    assert!(!scope.contains(&r.join("notes/deep/b.org")));
    // A hidden file not named by the override stays out.
    assert!(!scope.contains(&r.join("notes/.hidden.org")));
}

/// Review finding: a file-glob negation must not re-include a file under an
/// excluded directory (git's rule). Before the parent check, `contains` said
/// yes while the walk never entered the directory — so the recursive watcher
/// (FSEvents, Windows) would have taken worktree edits.
#[test]
fn a_file_negation_does_not_reach_into_an_excluded_directory() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "worktrees/\n!*.org\n").unwrap();
    touch(r, "worktrees/w/a.org");
    touch(r, "n.org");
    let (scope, files) = OrgScope::build(r);
    assert_eq!(rels(r, &files), vec!["n.org"]);
    assert!(!scope.contains(&r.join("worktrees/w/a.org")));
    assert!(!scope.contains_dir(&r.join("worktrees/w")));
}

#[cfg(unix)]
#[test]
fn an_unreadable_directory_is_counted() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    touch(r, "ok.org");
    touch(r, "locked/x.org");
    fs::set_permissions(r.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let (files, errors) = org_files_checked(r);
    fs::set_permissions(r.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    // Root bypasses permissions; the case only means something as a user.
    if errors == 0 && files.len() == 2 {
        return;
    }
    assert!(
        errors > 0,
        "a directory the walk could not read went uncounted"
    );
}
