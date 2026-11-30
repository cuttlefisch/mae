//! A filter must name a test that exists. A renamed test leaves a filter that
//! selects nothing, so the mutant's control run finds no test and the whole
//! shard fails (#1145): the anchors still matched, so `--check` said nothing.
//!
//! Only nextest `test(...)` predicates are checked, as nextest matches them:
//! a plain or `~` operand is a substring of the test's name, `=` is the whole
//! name (checked here as a substring of a function name, which is weaker), and
//! a `/regex/` is checked per `|` alternative when the alternative is a plain
//! name. A `#glob`, a regex alternative with metacharacters, and a filter with
//! no `test(...)` at all (the scheme runner's names) are not checked.

use crate::config::{Lists, Mutant};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The names a filter's `test(...)` predicates must find.
pub fn names_in(filter: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = filter;
    while let Some(at) = rest.find("test(") {
        let inner = &rest[at + "test(".len()..];
        let Some(end) = inner.find(')') else { break };
        names.extend(operand_names(&inner[..end]));
        rest = &inner[end..];
    }
    names
}

fn operand_names(op: &str) -> Vec<String> {
    let op = op.trim();
    if let Some(re) = op.strip_prefix('/').and_then(|r| r.strip_suffix('/')) {
        return re
            .split('|')
            .map(|alt| alt.trim_start_matches('^').trim_end_matches('$'))
            .filter(|alt| is_plain(alt))
            .map(str::to_string)
            .collect();
    }
    let name = op.trim_start_matches(['=', '~']);
    if is_plain(name) {
        vec![name.to_string()]
    } else {
        Vec::new()
    }
}

/// A plain name: what a test path is made of. The last `::` segment is what a
/// function name has to contain.
fn is_plain(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
}

/// Every `fn` name in the `.rs` files under `dir`, skipping `target` and
/// hidden directories (other checkouts live under `.claude/worktrees`).
pub fn fn_names(dir: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    stack.push(path);
                }
            } else if name.ends_with(".rs") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    names.extend(fns_in(&text));
                }
            }
        }
    }
    names
}

fn fns_in(text: &str) -> Vec<String> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (i, _) in text.match_indices("fn ") {
        if text[..i].chars().next_back().is_some_and(ident) {
            continue;
        }
        let name: String = text[i + 3..].chars().take_while(|&c| ident(c)).collect();
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

/// One problem per name no function in the runner's workspace contains.
pub fn check_filters(root: &Path, lists: &Lists, mutants: &[&Mutant]) -> Vec<String> {
    let mut by_workspace: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut problems = Vec::new();
    for m in mutants {
        let Some(runner) = lists.runners.get(&m.runner) else {
            continue;
        };
        let fns = by_workspace
            .entry(runner.workspace.clone())
            .or_insert_with(|| fn_names(&root.join(&runner.workspace)));
        for name in names_in(&m.filter) {
            let last = name.rsplit("::").next().unwrap_or(&name);
            if !fns.iter().any(|f| f.contains(last)) {
                problems.push(format!(
                    "{}: filter names {name:?}, which no test in {} contains",
                    m.id, runner.workspace
                ));
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operand_form_yields_what_nextest_would_match() {
        assert_eq!(names_in("test(a_b)"), ["a_b"]);
        assert_eq!(names_in("test(a) | test(=b) & test(~c)"), ["a", "b", "c"]);
        assert_eq!(names_in("test(/^a|b_c$|d.*e/)"), ["a", "b_c"]);
        assert_eq!(names_in("test(m::n)"), ["m::n"]);
        assert!(names_in("test(#glob*)").is_empty());
        assert!(names_in("should-equal raises").is_empty());
    }

    #[test]
    fn only_whole_fn_tokens_are_names() {
        let src = "fn alpha() {}\nasync fn beta_2() {}\nlet cfn = 1; xfn gamma\n";
        assert_eq!(fns_in(src), ["alpha", "beta_2"]);
    }
}
