//! A neutral tree of a type note (ADR-121 D2's `(kb-type NAME)` and
//! `define-kb-type`), for the Scheme runtime to turn into association lists.
//! The crate knows nothing of Scheme; the runtime maps [`Tree`] to values.
//!
//! - [`reading_to_tree`] is the raw note as written, plus its read errors,
//!   never dropped. It is not the composed schema: writing a composed view
//!   back would copy inherited declarations into the note, where they clash.
//! - [`tree_to_org`] writes a tree as a note, and then reads it back with the
//!   one reader. A tree that does not read back as written (a value that
//!   would become a tag, a TODO keyword, a special row or a second property)
//!   is refused with the first path that differs, so nothing is injected.
//! - [`rewrite_keeps_text`] says whether rewriting an existing note from its
//!   reading loses nothing but table alignment and blank lines.

use crate::compose::{Composition, Sourced};
use crate::error::DeclError;
use crate::model::*;
use crate::note::*;
use crate::read::{read, Reading};

/// A value of a type note's tree. `Assoc` keeps insertion order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tree {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<Tree>),
    Assoc(Vec<(String, Tree)>),
}

/// A tree that cannot be written as a type note, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeError {
    /// Where in the tree, as `kinds[2].props.STATUS`.
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for TreeError {}

fn bad(path: &str, message: impl Into<String>) -> TreeError {
    TreeError {
        path: path.to_string(),
        message: message.into(),
    }
}

/// The note as written, without its errors.
pub fn to_tree(ty: &KbType) -> Tree {
    note_tree(&Note::of(ty))
}

/// The note as written, with an `errors` key holding every read error.
pub fn reading_to_tree(r: &Reading) -> Tree {
    let Tree::Assoc(mut entries) = to_tree(&r.ty) else {
        unreachable!("a note's tree is an assoc")
    };
    let errors = r.errors.iter().map(|e| error_tree(e, None)).collect();
    entries.push(("errors".into(), Tree::List(errors)));
    Tree::Assoc(entries)
}

/// A KB's composed schema: each declaration with its `source`, the
/// replacements, the clashing names, and every error with its source.
pub fn composition_to_tree(c: &Composition) -> Tree {
    fn decls<T>(items: &[Sourced<T>], decl: impl Fn(&T) -> DeclNote) -> Tree {
        Tree::List(
            items
                .iter()
                .map(|s| {
                    let Tree::Assoc(mut e) = decl_tree(&decl(&s.item)) else {
                        unreachable!()
                    };
                    e.push(("source".into(), Tree::Str(s.source.clone())));
                    Tree::Assoc(e)
                })
                .collect(),
        )
    }
    let one = |d: &Decl| decl_note(d, &[]);
    let kind = |k: &Kind| decl_note(&k.decl, &k.values);
    let relation = |r: &Relation| decl_note(&r.decl, &[]);
    let s = &c.schema;
    Tree::Assoc(vec![
        ("kinds".into(), decls(&s.kinds, kind)),
        ("relations".into(), decls(&s.relations, relation)),
        ("checks".into(), decls(&s.checks, one)),
        ("views".into(), decls(&s.views, one)),
        ("tests".into(), decls(&s.tests, one)),
        (
            "replaced".into(),
            Tree::List(
                s.replaced
                    .iter()
                    .map(|r| {
                        assoc([
                            ("class", str(format!("{:?}", r.class).to_lowercase())),
                            ("name", str(&r.name)),
                            ("by", str(&r.by)),
                            ("replaced", str(&r.replaced)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "ambiguous".into(),
            Tree::List(
                s.ambiguous
                    .iter()
                    .map(|(class, key)| {
                        assoc([
                            ("class", str(format!("{class:?}").to_lowercase())),
                            ("key", str(key)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("refused".into(), Tree::Bool(c.refused())),
        (
            "errors".into(),
            Tree::List(
                c.errors
                    .iter()
                    .map(|e| error_tree(&e.error, Some(&e.source)))
                    .collect(),
            ),
        ),
    ])
}

fn str(s: impl Into<String>) -> Tree {
    Tree::Str(s.into())
}

fn assoc<const N: usize>(entries: [(&str, Tree); N]) -> Tree {
    Tree::Assoc(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn error_tree(e: &DeclError, source: Option<&str>) -> Tree {
    let mut entries = vec![
        ("code".to_string(), str(e.kind.code())),
        ("message".to_string(), str(&e.detail)),
        ("start".to_string(), Tree::Int(e.span.start as i64)),
        ("end".to_string(), Tree::Int(e.span.end as i64)),
    ];
    if let Some(s) = source {
        entries.push(("source".to_string(), str(s)));
    }
    Tree::Assoc(entries)
}

fn pairs(props: &[(String, String)]) -> Tree {
    Tree::Assoc(props.iter().map(|(k, v)| (k.clone(), str(v))).collect())
}

fn strings(xs: &[String]) -> Tree {
    Tree::List(xs.iter().map(str).collect())
}

fn note_tree(n: &Note) -> Tree {
    let mut e = vec![("id".to_string(), str(&n.id))];
    if let Some(v) = n.version {
        e.push(("version".into(), Tree::Int(v.into())));
    }
    if let Some(t) = &n.title {
        e.push(("title".into(), str(t)));
    }
    e.push(("props".into(), pairs(&n.props)));
    for ((key, _), decls) in CLASSES.iter().zip(&n.decls) {
        e.push((
            key.to_string(),
            Tree::List(decls.iter().map(decl_tree).collect()),
        ));
    }
    Tree::Assoc(e)
}

fn decl_tree(d: &DeclNote) -> Tree {
    let mut e = vec![
        ("name".to_string(), str(&d.name)),
        ("props".to_string(), pairs(&d.props)),
        (
            "tables".to_string(),
            Tree::List(d.tables.iter().map(table_tree).collect()),
        ),
    ];
    if !d.values.is_empty() {
        let values = d.values.iter().map(value_tree).collect();
        e.push(("values".into(), Tree::List(values)));
    }
    Tree::Assoc(e)
}

fn table_tree(t: &TableNote) -> Tree {
    let mut e = Vec::new();
    if let Some(n) = &t.name {
        e.push(("name".to_string(), str(n)));
    }
    e.push(("header".into(), strings(&t.header)));
    e.push((
        "rows".into(),
        Tree::List(t.rows.iter().map(|r| strings(r)).collect()),
    ));
    Tree::Assoc(e)
}

fn value_tree(v: &ValueNote) -> Tree {
    let mut e = vec![
        ("id".to_string(), str(&v.id)),
        ("label".to_string(), str(&v.label)),
    ];
    if let Some(o) = v.order {
        e.push(("order".into(), Tree::Int(o)));
    }
    e.push(("aliases".into(), strings(&v.aliases)));
    Tree::Assoc(e)
}

/// A tree as a note's org text: refused unless it reads back as written.
pub fn tree_to_org(t: &Tree) -> Result<String, TreeError> {
    let note = parse::note(t)?;
    let org = note.to_org();
    let back = note_tree(&Note::of(&read(&org).ty));
    let want = note_tree(&note);
    match first_difference(&want, &back, "") {
        None => Ok(org),
        Some(path) => Err(bad(&path, "would not read back as written")),
    }
}

/// A tree as a reading: written as org, then read by the one reader, so its
/// errors are exactly a hand-written note's.
pub fn from_tree(t: &Tree) -> Result<Reading, TreeError> {
    tree_to_org(t).map(|org| read(&org))
}

/// A type as the org text that reads back to it.
pub fn to_org(ty: &KbType) -> String {
    Note::of(ty).to_org()
}

/// The id of the note `define-kb-type NAME` writes: `type:NAME`, so a second
/// definition of one name updates that note. NAME is a lowercase slug.
pub fn type_note_id(name: &str) -> Result<String, TreeError> {
    let mut chars = name.chars();
    let slug = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !slug {
        return Err(bad(
            "name",
            format!("{name:?} is not a lowercase slug ([a-z0-9][a-z0-9-]*)"),
        ));
    }
    Ok(format!("type:{name}"))
}

/// Whether rewriting `old` from its reading loses nothing but table
/// alignment and blank lines: no prose, no comment, no heading text, no
/// property the model does not keep. `define-kb-type` refuses otherwise.
pub fn rewrite_keeps_text(old: &str) -> bool {
    normalize(old) == normalize(&to_org(&read(old).ty))
}

/// Lines that differ only in layout compare equal. The file drawer compares
/// caselessly and in key order, as the KB stores it ([`file_props`]).
fn normalize(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let drawer_end = match lines.first() {
        Some(l) if l.eq_ignore_ascii_case(":PROPERTIES:") => lines
            .iter()
            .position(|l| l.eq_ignore_ascii_case(":END:"))
            .map_or(0, |i| i + 1),
        _ => 0,
    };
    let mut drawer: Vec<String> = lines[..drawer_end]
        .iter()
        .map(
            |l| match l.strip_prefix(':').and_then(|r| r.split_once(':')) {
                Some((k, v)) => format!(":{}:{}", k.to_ascii_uppercase(), v.trim_end()),
                None => l.to_string(),
            },
        )
        .collect();
    if drawer.len() > 2 {
        let n = drawer.len();
        drawer[1..n - 1].sort();
    }
    let body = lines[drawer_end..].iter().map(|l| {
        if l.starts_with("|-") {
            "|-".to_string()
        } else if l.starts_with('|') {
            l.split('|').map(str::trim).collect::<Vec<_>>().join("|")
        } else {
            l.to_string()
        }
    });
    drawer.into_iter().chain(body).collect()
}

/// The first path at which two trees differ.
fn first_difference(a: &Tree, b: &Tree, path: &str) -> Option<String> {
    match (a, b) {
        (Tree::Assoc(x), Tree::Assoc(y)) => {
            for (i, (k, v)) in x.iter().enumerate() {
                let here = join(path, k);
                match y.get(i) {
                    Some((k2, v2)) if k2 == k => {
                        if let Some(p) = first_difference(v, v2, &here) {
                            return Some(p);
                        }
                    }
                    _ => return Some(here),
                }
            }
            (y.len() > x.len()).then(|| join(path, &y[x.len()].0))
        }
        (Tree::List(x), Tree::List(y)) => {
            for (i, v) in x.iter().enumerate() {
                let here = format!("{path}[{i}]");
                match y.get(i) {
                    Some(v2) => {
                        if let Some(p) = first_difference(v, v2, &here) {
                            return Some(p);
                        }
                    }
                    None => return Some(here),
                }
            }
            (y.len() > x.len()).then(|| format!("{path}[{}]", x.len()))
        }
        _ => (a != b).then(|| path.to_string()),
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Reading a tree into a [`Note`], shape by shape.
mod parse {
    use super::{bad, join, Tree, TreeError};
    use crate::note::*;

    type R<T> = Result<T, TreeError>;

    /// An association list. The empty list is one too: in Scheme `()` is
    /// both, so an empty alist comes back from the runtime as a list.
    fn as_assoc<'t>(t: &'t Tree, path: &str) -> R<&'t [(String, Tree)]> {
        match t {
            Tree::Assoc(e) => Ok(e),
            Tree::List(xs) if xs.is_empty() => Ok(&[]),
            _ => Err(bad(path, "expected an association list")),
        }
    }

    fn entries<'t>(t: &'t Tree, path: &str, known: &[&str]) -> R<&'t [(String, Tree)]> {
        let e = as_assoc(t, path)?;
        if let Some((k, _)) = e.iter().find(|(k, _)| !known.contains(&k.as_str())) {
            return Err(bad(&join(path, k), format!("not one of {known:?}")));
        }
        Ok(e)
    }

    fn get<'t>(e: &'t [(String, Tree)], key: &str) -> Option<&'t Tree> {
        e.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn text(t: &Tree, path: &str) -> R<String> {
        match t {
            Tree::Str(s) if s.contains(['\n', '\r']) => {
                Err(bad(path, "a value holds no line break"))
            }
            Tree::Str(s) => Ok(s.clone()),
            _ => Err(bad(path, "expected a string")),
        }
    }

    fn need(e: &[(String, Tree)], key: &str, path: &str) -> R<String> {
        let at = join(path, key);
        text(get(e, key).ok_or_else(|| bad(&at, "missing"))?, &at)
    }

    fn opt_text(e: &[(String, Tree)], key: &str, path: &str) -> R<Option<String>> {
        get(e, key).map(|t| text(t, &join(path, key))).transpose()
    }

    fn opt_int(e: &[(String, Tree)], key: &str, path: &str) -> R<Option<i64>> {
        match get(e, key) {
            None => Ok(None),
            Some(Tree::Int(i)) => Ok(Some(*i)),
            Some(_) => Err(bad(&join(path, key), "expected an integer")),
        }
    }

    fn list<'t>(e: &'t [(String, Tree)], key: &str, path: &str) -> R<&'t [Tree]> {
        match get(e, key) {
            None => Ok(&[]),
            Some(Tree::List(xs)) => Ok(xs),
            Some(_) => Err(bad(&join(path, key), "expected a list")),
        }
    }

    fn texts(xs: &[Tree], path: &str) -> R<Vec<String>> {
        xs.iter()
            .enumerate()
            .map(|(i, x)| text(x, &format!("{path}[{i}]")))
            .collect()
    }

    /// A drawer: ASCII keys (D4), none of `reserved`.
    fn props(e: &[(String, Tree)], path: &str, reserved: &[&str]) -> R<Vec<(String, String)>> {
        let at = join(path, "props");
        let Some(t) = get(e, "props") else {
            return Ok(Vec::new());
        };
        let kv = as_assoc(t, &at)?;
        kv.iter()
            .map(|(k, v)| {
                let here = join(&at, k);
                let ok = !k.is_empty()
                    && k.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                if !ok {
                    return Err(bad(&here, "a drawer key is ASCII letters, digits, _ and -"));
                }
                if reserved.iter().any(|r| k.eq_ignore_ascii_case(r)) {
                    return Err(bad(&here, "written from its own key, not a property"));
                }
                Ok((k.clone(), text(v, &here)?))
            })
            .collect()
    }

    /// The file drawer as the KB stores it (see [`file_props`]): uppercase
    /// keys in key order. The store drops an empty value and turns
    /// `:ALIASES:` into the node's aliases, so neither can be written here.
    fn file_level(props: Vec<(String, String)>) -> R<Vec<(String, String)>> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (k, v) in props {
            let here = join("props", &k);
            let key = k.to_ascii_uppercase();
            if key == "ALIASES" {
                return Err(bad(
                    &here,
                    "the store keeps a note's aliases outside its drawer",
                ));
            }
            if v.is_empty() {
                return Err(bad(&here, "the store drops a file property with no value"));
            }
            if out.iter().any(|(o, _)| *o == key) {
                return Err(bad(
                    &here,
                    "a drawer key is written once, whatever its case",
                ));
            }
            out.push((key, v));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    pub(super) fn note(t: &Tree) -> R<Note> {
        let mut known = vec!["id", "version", "title", "props", "errors"];
        known.extend(CLASSES.iter().map(|(k, _)| *k));
        let e = entries(t, "", &known)?;
        let version = match opt_int(e, "version", "")? {
            None => None,
            Some(v) => Some(
                u32::try_from(v)
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| bad("version", "a positive integer"))?,
            ),
        };
        let mut n = Note {
            id: need(e, "id", "")?,
            version,
            title: opt_text(e, "title", "")?,
            props: file_level(props(e, "", &FILE_KEYS)?)?,
            decls: Default::default(),
        };
        for (slot, (key, _)) in n.decls.iter_mut().zip(CLASSES) {
            for (i, d) in list(e, key, "")?.iter().enumerate() {
                slot.push(decl(d, &format!("{key}[{i}]"))?);
            }
        }
        Ok(n)
    }

    fn decl(t: &Tree, path: &str) -> R<DeclNote> {
        let e = entries(t, path, &["name", "props", "tables", "values", "source"])?;
        let mut tables = Vec::new();
        for (i, x) in list(e, "tables", path)?.iter().enumerate() {
            tables.push(table(x, &format!("{}[{i}]", join(path, "tables")))?);
        }
        let mut values = Vec::new();
        for (i, x) in list(e, "values", path)?.iter().enumerate() {
            values.push(value(x, &format!("{}[{i}]", join(path, "values")))?);
        }
        Ok(DeclNote {
            name: need(e, "name", path)?,
            props: props(e, path, &DECL_KEYS)?,
            tables,
            values,
        })
    }

    fn table(t: &Tree, path: &str) -> R<TableNote> {
        let e = entries(t, path, &["name", "header", "rows"])?;
        let header = texts(list(e, "header", path)?, &join(path, "header"))?;
        if header.is_empty() {
            return Err(bad(&join(path, "header"), "a table needs a header"));
        }
        let mut rows = Vec::new();
        for (i, r) in list(e, "rows", path)?.iter().enumerate() {
            let here = format!("{}[{i}]", join(path, "rows"));
            let Tree::List(cells) = r else {
                return Err(bad(&here, "expected a list of cells"));
            };
            rows.push(texts(cells, &here)?);
        }
        Ok(TableNote {
            name: opt_text(e, "name", path)?,
            header,
            rows,
        })
    }

    fn value(t: &Tree, path: &str) -> R<ValueNote> {
        let e = entries(t, path, &["id", "label", "order", "aliases"])?;
        Ok(ValueNote {
            id: need(e, "id", path)?,
            label: need(e, "label", path)?,
            order: opt_int(e, "order", path)?,
            aliases: texts(list(e, "aliases", path)?, &join(path, "aliases"))?,
        })
    }
}
