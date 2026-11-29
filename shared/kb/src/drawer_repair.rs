//! Bodies that hold their own drawer (#1075): the plan for one node.
//!
//! Before mae-org ingest (#941), the old parser stored a file node's whole
//! text as its body, its `:PROPERTIES:` drawer and header keywords included,
//! and a headline node's body began with its own headline line and drawer.
//! It also coerced a domain kind (`:KIND: procedure`) to `note`. In a KB with
//! its org files (attached, ADR-110) the next full reimport re-derives every
//! node from its file and corrects both. A native KB has no file: its stored
//! body IS the source. This module decides, for one node of such a KB, what
//! its body and kind should be.
//!
//! **Lossless by construction.** The repair only ever removes a PREFIX of the
//! stored body, and only when every value that prefix holds is already in the
//! node's fields (ADR-092 D3: document-scoped attributes live in the fields,
//! and the drawer is a rendering of them). What follows the prefix is kept
//! byte for byte, nested headlines included. That is the body today's
//! node-buffer save stores (`org::parse_org`), not mae-org's clipped
//! `body_span`: in a native KB, text after a nested node lives nowhere else.
//! Anything the prefix holds that no field holds -- a comment, a planning
//! line, a header keyword with no field, a property the fields lack, a title
//! or tag the fields disagree with, a second kind -- REFUSES the node, which
//! is then left exactly as it is and counted by reason.
//!
//! The one field the repair writes besides `body` is the kind: a row that
//! holds `note` while its own drawer names a domain kind gets that kind
//! (ADR-114 D1). A drawer kind that disagrees with a domain kind the row
//! already holds is refused, never picked.

use crate::Node;

/// Why a node holding its own drawer is left unchanged.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refusal {
    /// A comment or text line before the drawer (Org's front matter would
    /// swallow a comment; text means the drawer is not the node's).
    TextBeforeDrawer,
    /// The body starts with a headline whose text does not hold the title.
    HeadlineDiffers,
    /// A `SCHEDULED:`/`DEADLINE:`/`CLOSED:` line: no field holds it.
    PlanningLine,
    /// A drawer line that is not `:KEY: value`.
    MalformedDrawer,
    /// A drawer key the node's properties do not hold with the same value.
    PropertyNotInFields(String),
    /// `:ALIASES:` that differ from the node's aliases.
    AliasesDiffer,
    /// The drawer's kind is a domain kind other than the row's.
    KindConflict,
    /// A header keyword with no field (`#+date:`, `#+startup:` …).
    KeywordWithoutField(String),
    /// `#+title:` other than the node's title.
    TitleDiffers,
    /// `#+filetags:` tags the node's tags do not hold.
    TagsDiffer,
    /// What remains still holds a drawer with this node's `:ID:`.
    SecondDrawer,
}

/// What [`plan`] decides for one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// The body holds no drawer with this node's `:ID:` before its first
    /// headline (or the node's own headline): nothing to do.
    Clean,
    /// Store `body` (a suffix of the stored body), and, when `kind` is
    /// `Some`, that written kind.
    Repair {
        body: String,
        kind: Option<String>,
    },
    Refuse(Refusal),
}

/// One line of the body, with the byte offset just past it.
struct Line<'a> {
    text: &'a str,
    end: usize,
}

fn lines(body: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    for raw in body.split_inclusive('\n') {
        at += raw.len();
        out.push(Line {
            text: raw.trim_end_matches(['\n', '\r']),
            end: at,
        });
    }
    out
}

fn headline(t: &str) -> Option<&str> {
    let stars = t.chars().take_while(|c| *c == '*').count();
    (stars > 0 && t[stars..].starts_with(' ')).then(|| t[stars..].trim())
}

/// Whether a headline's text (after its stars) holds nothing the fields do
/// not: `[TODO ][[#P] ]TITLE[ :tag:…:]`, where TODO is the node's todo
/// state, P its priority, TITLE exactly its title and every tag one of its
/// tags. Anything else (a keyword, cookie or word the fields lack, an empty
/// title) means removing the headline would lose it.
fn headline_matches(node: &Node, text: &str) -> bool {
    let title = node.title.trim();
    if title.is_empty() {
        return false;
    }
    let mut rest = text.trim();
    if let Some(todo) = node.todo_state.as_deref() {
        match rest.strip_prefix(todo).filter(|r| r.starts_with(' ')) {
            Some(r) => rest = r.trim_start(),
            None => return false,
        }
    }
    if let Some(p) = node.priority {
        match rest
            .strip_prefix(&format!("[#{p}]"))
            .filter(|r| r.starts_with(' '))
        {
            Some(r) => rest = r.trim_start(),
            None => return false,
        }
    }
    // Trailing `:a:b:` tags, each one the node holds.
    if let Some(at) = rest.rfind(char::is_whitespace) {
        let last = &rest[at..].trim();
        if last.len() > 2 && last.starts_with(':') && last.ends_with(':') {
            let ok = last
                .trim_matches(':')
                .split(':')
                .all(|t| !t.is_empty() && node.tags.iter().any(|n| n == t));
            if !ok {
                return false;
            }
            rest = rest[..at].trim_end();
        }
    }
    rest == title
}

fn is_planning(t: &str) -> bool {
    let t = t.trim_start();
    ["SCHEDULED:", "DEADLINE:", "CLOSED:"]
        .iter()
        .any(|k| t.starts_with(k))
}

/// `:KEY: value` of a drawer line (`None` for anything else).
fn prop(t: &str) -> Option<(String, String)> {
    let (k, v) = t.trim().strip_prefix(':')?.split_once(':')?;
    (!k.is_empty() && !k.contains(char::is_whitespace))
        .then(|| (k.to_ascii_uppercase(), v.trim().to_string()))
}

/// `#+key: value` of a header keyword line, as the old parser read them
/// (`begin`/`end` lines are blocks, not keywords).
fn keyword(t: &str) -> Option<(String, String)> {
    let (k, v) = t.trim_start().strip_prefix("#+")?.split_once(':')?;
    let k = k.to_ascii_lowercase();
    (!k.starts_with("begin") && !k.starts_with("end")).then(|| (k, v.trim().to_string()))
}

/// A drawer's `:KEY: value` lines (keys upper-cased), the index of the line
/// after its `:END:`, and whether every line inside was a property.
type Drawer = (Vec<(String, String)>, usize, bool);

/// The drawer that starts at line `at` (see [`Drawer`]). `None` when line
/// `at` does not open a drawer, or the drawer never closes.
fn drawer(ls: &[Line<'_>], at: usize) -> Option<Drawer> {
    if !ls.get(at)?.text.trim().eq_ignore_ascii_case(":PROPERTIES:") {
        return None;
    }
    let mut props = Vec::new();
    let mut well_formed = true;
    for (i, l) in ls.iter().enumerate().skip(at + 1) {
        if l.text.trim().eq_ignore_ascii_case(":END:") {
            return Some((props, i + 1, well_formed));
        }
        match prop(l.text) {
            Some(p) => props.push(p),
            None => well_formed = false,
        }
    }
    None
}

fn same_kind(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn is_note(k: &str) -> bool {
    k.trim().is_empty() || same_kind(k, "note")
}

/// Check the drawer's values against the node's fields; the kind to write.
fn check_drawer(node: &Node, props: &[(String, String)]) -> Result<Option<String>, Refusal> {
    let mut kind = None;
    for (k, v) in props {
        match k.as_str() {
            "ID" if *v == node.id => {}
            // A second `:ID:` naming another node: not this node's to drop.
            "ID" => return Err(Refusal::MalformedDrawer),
            "KIND" => {
                let row = node.kind_str();
                if is_note(v) || same_kind(v, row) {
                } else if is_note(row) {
                    kind = Some(v.clone());
                } else {
                    return Err(Refusal::KindConflict);
                }
            }
            "ALIASES" => {
                let mut want: Vec<&str> = node.aliases.iter().map(String::as_str).collect();
                want.sort_unstable();
                // Stored aliases are one value each; a drawer spells them
                // space-separated, quoted when they hold a space.
                let mut have = split_aliases(v);
                have.sort_unstable();
                if have.iter().map(String::as_str).collect::<Vec<_>>() != want {
                    return Err(Refusal::AliasesDiffer);
                }
            }
            other => {
                let key = other.to_ascii_lowercase();
                if node.properties.get(&key) != Some(v) {
                    return Err(Refusal::PropertyNotInFields(key));
                }
            }
        }
    }
    Ok(kind)
}

fn split_aliases(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            out.push(r[..end].to_string());
            rest = r.get(end + 1..).unwrap_or("").trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            out.push(rest[..end].to_string());
            rest = rest[end..].trim_start();
        }
    }
    out
}

/// Check one header keyword after a file node's drawer against the fields.
fn check_keyword(node: &Node, k: &str, v: &str) -> Result<(), Refusal> {
    match k {
        "title" if v == node.title => Ok(()),
        "title" => Err(Refusal::TitleDiffers),
        "filetags" => {
            let ok = v
                .split(':')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .all(|t| node.tags.iter().any(|n| n == t));
            ok.then_some(()).ok_or(Refusal::TagsDiffer)
        }
        "aliases" => {
            let ok = v
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .all(|a| node.aliases.iter().any(|n| n == a));
            ok.then_some(()).ok_or(Refusal::AliasesDiffer)
        }
        "todo_state" if node.todo_state.as_deref() == Some(v) => Ok(()),
        "priority" if node.priority.map(String::from).as_deref() == Some(v) => Ok(()),
        other => Err(Refusal::KeywordWithoutField(other.to_string())),
    }
}

/// The plan for `node` (see the module doc). Pure: reads only the node.
pub fn plan(node: &Node) -> Plan {
    let ls = lines(&node.body);
    let mut i = 0;
    while ls.get(i).is_some_and(|l| l.text.trim().is_empty()) {
        i += 1;
    }
    // The node's own headline, when its body starts with one. A first line
    // that is exactly the title, right before the node's drawer, is that
    // headline with its stars lost (an older store migration wrote bodies so).
    let bare_title = ls
        .get(i)
        .is_some_and(|l| !node.title.is_empty() && l.text.trim() == node.title.trim());
    let own_headline = ls
        .get(i)
        .and_then(|l| headline(l.text))
        .or_else(|| bare_title.then_some(node.title.as_str()));
    if let Some(h) = own_headline {
        let mut j = i + 1;
        let mut planning = false;
        while ls.get(j).is_some_and(|l| is_planning(l.text)) {
            planning = true;
            j += 1;
        }
        let Some((props, after, ok)) = drawer(&ls, j) else {
            return Plan::Clean;
        };
        if !props.iter().any(|(k, v)| k == "ID" && *v == node.id) {
            return Plan::Clean;
        }
        if !headline_matches(node, h) {
            return Plan::Refuse(Refusal::HeadlineDiffers);
        }
        if planning {
            return Plan::Refuse(Refusal::PlanningLine);
        }
        if !ok {
            return Plan::Refuse(Refusal::MalformedDrawer);
        }
        return finish(node, &ls, &props, after, false);
    }
    // A file node: the first drawer before any headline, anything before it.
    let mut j = i;
    let mut before = false;
    while let Some(l) = ls.get(j) {
        if headline(l.text).is_some() {
            return Plan::Clean;
        }
        if let Some((props, after, ok)) = drawer(&ls, j) {
            if !props.iter().any(|(k, v)| k == "ID" && *v == node.id) {
                // Some other drawer: the node's own may still follow.
                j = after;
                before = true;
                continue;
            }
            if before {
                return Plan::Refuse(Refusal::TextBeforeDrawer);
            }
            if !ok {
                return Plan::Refuse(Refusal::MalformedDrawer);
            }
            return finish(node, &ls, &props, after, true);
        }
        if !l.text.trim().is_empty() {
            before = true;
        }
        j += 1;
    }
    Plan::Clean
}

/// Check the drawer and, for a file node, the header keywords and blank
/// lines after it; the body from there on.
fn finish(
    node: &Node,
    ls: &[Line<'_>],
    props: &[(String, String)],
    mut at: usize,
    file: bool,
) -> Plan {
    let kind = match check_drawer(node, props) {
        Ok(k) => k,
        Err(r) => return Plan::Refuse(r),
    };
    // The body starts after the blank lines that follow the drawer, and for a
    // file node after the header keywords among them: the node-buffer save
    // (`org::parse_org`) strips both, so a body that kept a leading blank
    // line would change on its first unchanged save. Org renders no
    // difference.
    while let Some(l) = ls.get(at) {
        if l.text.trim().is_empty() {
            at += 1;
            continue;
        }
        match keyword(l.text).filter(|_| file) {
            Some((k, v)) => {
                if let Err(r) = check_keyword(node, &k, &v) {
                    return Plan::Refuse(r);
                }
                at += 1;
            }
            None => break,
        }
    }
    let start = at
        .checked_sub(1)
        .and_then(|p| ls.get(p))
        .map_or(0, |l| l.end);
    let body = node.body[start..].to_string();
    let mut probe = node.clone();
    probe.body = body.clone();
    if !matches!(plan(&probe), Plan::Clean) {
        return Plan::Refuse(Refusal::SecondDrawer);
    }
    Plan::Repair { body, kind }
}

#[cfg(test)]
#[path = "drawer_repair_tests.rs"]
mod tests;
