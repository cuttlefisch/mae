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
//! A change that needs no mutant (a read-only query added to a store file, a
//! doc comment) is recorded instead in `mutants/exemptions.toml`: the file and
//! a reason. Like a mutant, an exemption counts only when it is new in the
//! branch, so a past one never excuses a later change. A branch with no new
//! mutant passes only if every changed guarded file has a new exemption.
//!
//! What this does not prove: that the mutant is caught. `make mutate
//! ARGS="--only <id>"` shows that, locally or with the `mutation` label.

use crate::config::{self, Mutant};
use crate::git;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;

pub const GUARDS_FILE: &str = "guarded.toml";
pub const EXEMPTIONS_FILE: &str = "exemptions.toml";

/// An exemption's reason is a sentence about this change: what it does and
/// why no stored data can go wrong. Shorter is a token ("read-only", "n/a"),
/// which tells a reviewer nothing, so it does not count.
pub const MIN_REASON_CHARS: usize = 40;

#[derive(Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Exemption {
    pub file: String,
    pub reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExemptionsFile {
    #[serde(default)]
    exemption: Vec<Exemption>,
}

pub fn parse_exemptions(text: &str) -> Result<Vec<Exemption>, String> {
    let file: ExemptionsFile =
        toml::from_str(text).map_err(|e| format!("{EXEMPTIONS_FILE}: {e}"))?;
    Ok(file.exemption)
}

/// The declared mutants and exemptions at one end of the comparison.
#[derive(Default)]
pub struct Declared {
    pub mutants: Vec<Mutant>,
    pub exemptions: Vec<Exemption>,
}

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
    /// Changed guarded files with a new exemption whose reason is long enough.
    pub exempted: BTreeSet<String>,
    /// New exemptions for a changed guarded file whose reason is too short.
    pub weak: Vec<Exemption>,
}

impl Finding {
    pub fn passes(&self) -> bool {
        self.guarded.is_empty()
            || !self.covering.is_empty()
            || self.guarded.iter().all(|(f, _)| self.exempted.contains(f))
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
    base: &Declared,
    head: &Declared,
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
        .mutants
        .iter()
        .filter(|m| !m.is_equivalent())
        .filter(|m| m.edits.iter().any(|e| files.contains(e.file.as_str())))
        .filter(|m| !base.mutants.iter().any(|b| same(b, m)))
        .map(|m| m.id.clone())
        .collect();
    let (strong, weak): (Vec<&Exemption>, Vec<&Exemption>) = head
        .exemptions
        .iter()
        .filter(|x| files.contains(x.file.as_str()) && !base.exemptions.contains(x))
        .partition(|x| x.reason.trim().chars().count() >= MIN_REASON_CHARS);
    Finding {
        guarded,
        covering,
        exempted: strong.into_iter().map(|x| x.file.clone()).collect(),
        weak: weak.into_iter().cloned().collect(),
    }
}

/// The mutants and exemptions as they were at `rev`. None is an empty list.
fn declared_at(root: &Path, rev: &str) -> Result<Declared, String> {
    let names = git::git(
        root,
        &[
            "ls-tree",
            "--name-only",
            rev,
            &format!("{}/", config::LIST_DIR),
        ],
    )?;
    let mut out = Declared::default();
    for path in names.lines() {
        let name = path.rsplit('/').next().unwrap_or(path);
        let show = || git::git(root, &["show", &format!("{rev}:{path}")]);
        if name == EXEMPTIONS_FILE {
            out.exemptions = parse_exemptions(&show()?)?;
        } else if config::is_area_file(name) {
            out.mutants.extend(config::parse_area(name, &show()?)?);
        }
    }
    Ok(out)
}

/// The exemptions in the working tree. No file is none.
fn exemptions_here(root: &Path) -> Result<Vec<Exemption>, String> {
    let path = root.join(config::LIST_DIR).join(EXEMPTIONS_FILE);
    if !path.exists() {
        return Ok(Vec::new());
    }
    parse_exemptions(&config::read(&path)?)
}

/// `mae-mutate require --base REF`: 0 when it passes, 1 when it fails.
pub fn run(root: &Path, base_ref: &str, head: &[Mutant]) -> Result<u8, String> {
    let guards = load_guards(root)?;
    let base = git::git(root, &["merge-base", base_ref, "HEAD"])?
        .trim()
        .to_string();
    let changed = git::changed_since(root, &base)?;
    let base_declared = declared_at(root, &base)?;
    let head_declared = Declared {
        mutants: head.to_vec(),
        exemptions: exemptions_here(root)?,
    };
    let exists = |f: &str| root.join(f).is_file();
    let finding = evaluate(&guards, &changed, &exists, &base_declared, &head_declared);
    if finding.guarded.is_empty() {
        println!("require: no guarded source file changed since {base_ref}");
        return Ok(0);
    }
    if finding.passes() && !finding.covering.is_empty() {
        println!(
            "require: {} guarded file(s) changed; new or changed mutants in them: {}",
            finding.guarded.len(),
            finding.covering.join(", ")
        );
        return Ok(0);
    }
    if finding.passes() {
        println!(
            "require: {} guarded file(s) changed, each with a new exemption in {}/{EXEMPTIONS_FILE}",
            finding.guarded.len(),
            config::LIST_DIR
        );
        return Ok(0);
    }
    eprintln!(
        "require: guarded source files changed since {base_ref}, and no new or changed mutant edits any of them:"
    );
    for (file, guard) in finding
        .guarded
        .iter()
        .filter(|(f, _)| !finding.exempted.contains(f))
    {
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
    eprintln!(
        "A change that needs no mutant: add an [[exemption]] (file, reason) to {}/{EXEMPTIONS_FILE} for each\n\
         file above, saying what the change does and why no stored data can go wrong ({MIN_REASON_CHARS}+ characters).",
        config::LIST_DIR
    );
    for x in &finding.weak {
        eprintln!(
            "  too short to count ({} characters): {} {:?}",
            x.reason.trim().chars().count(),
            x.file,
            x.reason
        );
    }
    Ok(1)
}

#[cfg(test)]
#[path = "require_tests.rs"]
mod tests;
