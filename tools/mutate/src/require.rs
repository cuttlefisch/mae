//! `require`: a change to a guarded source file comes with a declared mutant.
//!
//! The guarded paths are listed once, in `mutants/guarded.toml`. A branch that
//! changes a guarded, non-test `.rs` file must add or change a `[[mutant]]`
//! (one that is run, not one marked equivalent) whose edit is in one of the
//! changed guarded files. Without one it fails, naming the files.
//!
//! Why (the #1262 review, F5): a stored-data PR's body claimed eleven
//! "declared mutants" that were never committed, so no one else could re-run
//! them and nothing checked the claim. A mutant that is committed is one
//! `make mutate-check` keeps applying and the nightly run keeps running.
//!
//! What this does not prove: that the mutant is caught. `make mutate
//! ARGS="--only <id>"` shows that, locally or with the `mutation` label.

use crate::config::{self, Mutant};
use crate::git;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;

pub const GUARDS_FILE: &str = "guarded.toml";

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub name: String,
    /// Why a change here needs a mutant: shown with every file it names.
    pub reason: String,
    /// Path prefixes from the repository root. `daemon/src/doc_store` covers
    /// `doc_store.rs` and everything under `doc_store/`.
    pub paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuardsFile {
    guard: Vec<Guard>,
}

/// The guards. A missing or empty list is an error, not "nothing guarded":
/// deleting the file must not switch the check off.
pub fn load_guards(root: &Path) -> Result<Vec<Guard>, String> {
    let path = root.join(config::LIST_DIR).join(GUARDS_FILE);
    let file: GuardsFile =
        toml::from_str(&config::read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    if file.guard.iter().all(|g| g.paths.is_empty()) {
        return Err(format!("{}: no guarded paths", path.display()));
    }
    Ok(file.guard)
}

/// Test and benchmark code: changing it needs no mutant of its own.
pub fn is_test_path(p: &str) -> bool {
    p.ends_with("_tests.rs")
        || p.ends_with("/tests.rs")
        || p.contains("/tests/")
        || p.contains("/benches/")
        || p.ends_with("/bench.rs")
}

#[derive(Debug, PartialEq)]
pub struct Finding {
    /// Changed guarded source files, each with the guard that holds it.
    pub guarded: Vec<(String, String)>,
    /// New or changed mutants whose edit is in one of those files.
    pub covering: Vec<String>,
}

impl Finding {
    pub fn passes(&self) -> bool {
        self.guarded.is_empty() || !self.covering.is_empty()
    }
}

/// The same mutant: what it does and what must catch it. `ref` and the area it
/// sits in are bookkeeping, so changing only those is not a new mutant.
fn same(a: &Mutant, b: &Mutant) -> bool {
    a.id == b.id
        && a.runner == b.runner
        && a.filter == b.filter
        && a.targets == b.targets
        && a.equivalent == b.equivalent
        && a.edits.len() == b.edits.len()
        && a.edits
            .iter()
            .zip(&b.edits)
            .all(|(x, y)| x.file == y.file && x.find == y.find && x.replace == y.replace)
}

/// The rule, on plain data. `exists` says whether a changed file is still in
/// the tree: a deleted file has nothing left to mutate.
pub fn evaluate(
    guards: &[Guard],
    changed: &BTreeSet<String>,
    exists: &dyn Fn(&str) -> bool,
    base: &[Mutant],
    head: &[Mutant],
) -> Finding {
    let guarded: Vec<(String, String)> = changed
        .iter()
        .filter(|f| f.ends_with(".rs") && !is_test_path(f) && exists(f))
        .filter_map(|f| {
            guards
                .iter()
                .find(|g| g.paths.iter().any(|p| f.starts_with(p.as_str())))
                .map(|g| (f.clone(), g.name.clone()))
        })
        .collect();
    let files: BTreeSet<&str> = guarded.iter().map(|(f, _)| f.as_str()).collect();
    let covering = head
        .iter()
        .filter(|m| !m.is_equivalent())
        .filter(|m| m.edits.iter().any(|e| files.contains(e.file.as_str())))
        .filter(|m| !base.iter().any(|b| same(b, m)))
        .map(|m| m.id.clone())
        .collect();
    Finding { guarded, covering }
}

/// The mutant lists as they were at `rev`. None at all is an empty list.
fn mutants_at(root: &Path, rev: &str) -> Result<Vec<Mutant>, String> {
    let names = git::git(
        root,
        &[
            "ls-tree",
            "--name-only",
            rev,
            &format!("{}/", config::LIST_DIR),
        ],
    )?;
    let mut out = Vec::new();
    for path in names.lines() {
        let name = path.rsplit('/').next().unwrap_or(path);
        if !config::is_area_file(name) {
            continue;
        }
        let text = git::git(root, &["show", &format!("{rev}:{path}")])?;
        out.extend(config::parse_area(name, &text)?);
    }
    Ok(out)
}

/// `mae-mutate require --base REF`: 0 when it passes, 1 when it fails.
pub fn run(root: &Path, base_ref: &str, head: &[Mutant]) -> Result<u8, String> {
    let guards = load_guards(root)?;
    let base = git::git(root, &["merge-base", base_ref, "HEAD"])?
        .trim()
        .to_string();
    let changed = git::changed_since(root, &base)?;
    let base_mutants = mutants_at(root, &base)?;
    let exists = |f: &str| root.join(f).is_file();
    let finding = evaluate(&guards, &changed, &exists, &base_mutants, head);
    if finding.guarded.is_empty() {
        println!("require: no guarded source file changed since {base_ref}");
        return Ok(0);
    }
    if finding.passes() {
        println!(
            "require: {} guarded file(s) changed; new or changed mutants in them: {}",
            finding.guarded.len(),
            finding.covering.join(", ")
        );
        return Ok(0);
    }
    eprintln!(
        "require: guarded source files changed since {base_ref}, and no new or changed mutant edits any of them:"
    );
    for (file, guard) in &finding.guarded {
        let reason = guards
            .iter()
            .find(|g| &g.name == guard)
            .map(|g| g.reason.as_str())
            .unwrap_or("");
        eprintln!("  {file}\t[{guard}] {reason}");
    }
    eprintln!(
        "Add or change a [[mutant]] in mutants/<area>.toml whose edit is in one of these files and whose\n\
         filter names the test that must catch it, then show it caught: make mutate ARGS=\"--only <id>\"."
    );
    Ok(1)
}

#[cfg(test)]
#[path = "require_tests.rs"]
mod tests;
