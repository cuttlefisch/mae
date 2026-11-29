//! A type note as content, without positions: what [`crate::Tree`] shows and
//! what [`Note::to_org`] writes. A [`KbType`] carries spans, so two readings
//! of one note compare through this form.

use crate::model::*;

/// The five declaration classes, in the order a note is written.
pub(crate) const CLASSES: [(&str, &str); 5] = [
    ("kinds", "kind"),
    ("relations", "relation"),
    ("checks", "check"),
    ("views", "view"),
    ("tests", "test"),
];

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Note {
    pub id: String,
    pub version: Option<u32>,
    pub title: Option<String>,
    /// The file drawer without `ID`, `KIND` and `TYPE_VERSION`, uppercase
    /// keys in key order ([`file_props`]).
    pub props: Vec<(String, String)>,
    /// One list per class, in [`CLASSES`] order.
    pub decls: [Vec<DeclNote>; 5],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct DeclNote {
    pub name: String,
    /// The drawer, in order, without `DECL` and `NAME`.
    pub props: Vec<(String, String)>,
    pub tables: Vec<TableNote>,
    pub values: Vec<ValueNote>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct TableNote {
    pub name: Option<String>,
    pub header: Vec<String>,
    /// Ragged as written.
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ValueNote {
    pub id: String,
    pub label: String,
    pub order: Option<i64>,
    pub aliases: Vec<String>,
}

pub(crate) const FILE_KEYS: [&str; 3] = ["ID", "KIND", "TYPE_VERSION"];

/// The file drawer as the KB stores it: the store lowercases its keys on
/// ingest and writes them back uppercased and sorted (`mae_kb::export::
/// node_to_org`), so the canonical form is uppercase keys in key order.
pub(crate) fn file_props(props: &[Prop]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = without(props, &FILE_KEYS)
        .into_iter()
        .map(|(k, v)| (k.to_ascii_uppercase(), v))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
pub(crate) const DECL_KEYS: [&str; 2] = ["DECL", "NAME"];

fn without(props: &[Prop], skip: &[&str]) -> Vec<(String, String)> {
    props
        .iter()
        .filter(|p| !skip.iter().any(|k| p.key.eq_ignore_ascii_case(k)))
        .map(|p| (p.key.clone(), p.value.clone()))
        .collect()
}

pub(crate) fn decl_note(d: &Decl, values: &[VocabValue]) -> DeclNote {
    DeclNote {
        name: d.name.clone(),
        props: without(&d.props, &DECL_KEYS),
        tables: d
            .tables
            .iter()
            .map(|t| TableNote {
                name: t.name.clone(),
                header: t.header.iter().map(|c| c.text.clone()).collect(),
                rows: t
                    .rows
                    .iter()
                    .map(|r| r.iter().map(|c| c.text.clone()).collect())
                    .collect(),
            })
            .collect(),
        values: values
            .iter()
            .map(|v| ValueNote {
                id: v.id.clone(),
                label: v.label.clone(),
                order: v.order,
                aliases: v.aliases.clone(),
            })
            .collect(),
    }
}

impl Note {
    pub fn of(ty: &KbType) -> Note {
        let plain = |ds: &[Decl]| ds.iter().map(|d| decl_note(d, &[])).collect();
        Note {
            id: ty.id.clone(),
            version: ty.version,
            title: ty.title.clone(),
            props: file_props(&ty.props),
            decls: [
                ty.kinds
                    .iter()
                    .map(|k| decl_note(&k.decl, &k.values))
                    .collect(),
                ty.relations
                    .iter()
                    .map(|r| decl_note(&r.decl, &[]))
                    .collect(),
                plain(&ty.checks),
                plain(&ty.views),
                plain(&ty.tests),
            ],
        }
    }

    /// The note as org text: the file drawer, the title, then one top-level
    /// headline per declaration, kinds first. Tables are aligned; a `|` in a
    /// cell is written `\vert` (D2).
    pub fn to_org(&self) -> String {
        let mut out = String::from(":PROPERTIES:\n");
        line(&mut out, "ID", &self.id);
        line(&mut out, "KIND", "kb-type");
        if let Some(v) = self.version {
            line(&mut out, "TYPE_VERSION", &v.to_string());
        }
        for (k, v) in &self.props {
            line(&mut out, k, v);
        }
        out.push_str(":END:\n");
        if let Some(t) = &self.title {
            out.push_str(&format!("#+title: {t}\n"));
        }
        for ((_, class), decls) in CLASSES.iter().zip(&self.decls) {
            for d in decls {
                d.write(class, &mut out);
            }
        }
        out
    }
}

impl DeclNote {
    fn write(&self, class: &str, out: &mut String) {
        let vocabulary = self
            .props
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("VOCABULARY"));
        let heading = match class {
            "kind" if vocabulary => "Vocabulary",
            "kind" => "Kind",
            "relation" => "Relation",
            "check" => "Check",
            "view" => "View",
            _ => "Test",
        };
        out.push_str(&format!("\n* {heading} {}\n:PROPERTIES:\n", self.name));
        line(out, "DECL", class);
        line(out, "NAME", &self.name);
        for (k, v) in &self.props {
            line(out, k, v);
        }
        out.push_str(":END:\n");
        for (i, t) in self.tables.iter().enumerate() {
            if i > 0 {
                out.push('\n'); // adjacent tables would read as one
            }
            t.write(out);
        }
        for v in &self.values {
            v.write(out);
        }
    }
}

impl TableNote {
    fn write(&self, out: &mut String) {
        if let Some(n) = &self.name {
            out.push_str(&format!("#+NAME: {n}\n"));
        }
        let cell = |s: &str| vert(s);
        let all = std::iter::once(&self.header).chain(&self.rows);
        let mut width: Vec<usize> = Vec::new();
        for row in all.clone() {
            for (i, c) in row.iter().enumerate() {
                let w = cell(c).chars().count();
                match width.get_mut(i) {
                    Some(m) => *m = (*m).max(w),
                    None => width.push(w),
                }
            }
        }
        let write_row = |row: &[String], out: &mut String| {
            for (i, c) in row.iter().enumerate() {
                let c = cell(c);
                let pad = width[i] - c.chars().count();
                out.push_str(&format!("| {c}{} ", " ".repeat(pad)));
            }
            out.push_str("|\n");
        };
        write_row(&self.header, out);
        let rule: Vec<String> = width.iter().map(|w| "-".repeat(w + 2)).collect();
        out.push_str(&format!("|{}|\n", rule.join("+")));
        for row in &self.rows {
            write_row(row, out);
        }
    }
}

impl ValueNote {
    fn write(&self, out: &mut String) {
        out.push_str(&format!("** {}\n:PROPERTIES:\n", self.label));
        line(out, "ID", &self.id);
        if let Some(o) = self.order {
            line(out, "ORDER", &o.to_string());
        }
        if !self.aliases.is_empty() {
            let quoted: Vec<String> = self
                .aliases
                .iter()
                .map(|a| {
                    if a.contains(char::is_whitespace) {
                        format!("\"{a}\"")
                    } else {
                        a.clone()
                    }
                })
                .collect();
            line(out, "ALIASES", &quoted.join(" "));
        }
        out.push_str(":END:\n");
    }
}

fn line(out: &mut String, key: &str, value: &str) {
    if value.is_empty() {
        out.push_str(&format!(":{key}:\n"));
    } else {
        out.push_str(&format!(":{key}: {value}\n"));
    }
}

/// A cell's text with `|` written as Org's `\vert`, or `\vert{}` before a
/// letter, since an entity name runs to the first non-letter (`\vertb` is no
/// `\vert`).
fn vert(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '|' {
            let letter = chars.peek().is_some_and(|n| n.is_ascii_alphabetic());
            out.push_str(if letter { "\\vert{}" } else { "\\vert" });
        } else {
            out.push(c);
        }
    }
    out
}
