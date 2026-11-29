//! The table view (ADR-121 D2): the one derivation of an Org table, read from
//! the tree, so the editor, the daemon and the browser read a table the same
//! way. It moved here from `crates/scheme` (`org-tables`), which now reads
//! through it.
//!
//! A table is identified every way a note identifies one: its `#+NAME:`, the
//! titles of the headlines it sits under, and its header row (the first row,
//! when a rule follows it). A cell is its text as written, trimmed, with its
//! span; `\vert` is Org's way to write a `|` inside a cell, and
//! [`TableCell::value`] decodes it. A row whose first cell is one of Org's row
//! marks (`! ^ _ $ # * /`) is special: [`TableRow::mark`] names it, so a
//! reader that must refuse special rows (a KB type, ADR-121 D2) can. A
//! table.el table (`+---+` borders) has no rows.

use crate::kind::SyntaxKind::{
    AFFILIATED_KEYWORD, HEADLINE, HEADLINE_TITLE, TABLE, TABLE_CELL, TABLE_ROW,
};
use crate::kind::SyntaxNode;
use crate::Span;

/// Org's row marks, in the first column of a table that uses them.
pub const ROW_MARKS: [char; 7] = ['!', '^', '_', '$', '#', '*', '/'];

/// An Org table.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Table(SyntaxNode);

/// One row: a rule (`|---+---|`) or a row of cells.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableRow(SyntaxNode);

/// One cell: its text as written, trimmed, and where that text is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableCell {
    pub text: String,
    pub span: Span,
}

impl Table {
    /// The view of `node`, if it is a table.
    pub fn cast(node: SyntaxNode) -> Option<Self> {
        (node.kind() == TABLE).then(|| Self(node))
    }

    /// The underlying node.
    pub fn syntax(&self) -> &SyntaxNode {
        &self.0
    }

    pub fn span(&self) -> Span {
        Span::of(&self.0)
    }

    /// Its `#+NAME:`, if it has one.
    pub fn name(&self) -> Option<String> {
        self.0
            .children()
            .filter(|c| c.kind() == AFFILIATED_KEYWORD)
            .find_map(|k| {
                let text = k.text().to_string();
                let rest = text.trim().strip_prefix("#+")?;
                let (key, value) = rest.split_once(':')?;
                key.eq_ignore_ascii_case("NAME")
                    .then(|| value.trim().to_string())
            })
    }

    /// The titles of the headlines it sits under, outermost first.
    pub fn headline_path(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .0
            .ancestors()
            .filter(|a| a.kind() == HEADLINE)
            .filter_map(|h| {
                h.children()
                    .find(|c| c.kind() == HEADLINE_TITLE)
                    .map(|t| t.text().to_string().trim().to_string())
            })
            .collect();
        out.reverse();
        out
    }

    /// Every row, rules included, in order. Empty for a table.el table.
    pub fn rows(&self) -> Vec<TableRow> {
        self.0
            .children()
            .filter(|c| c.kind() == TABLE_ROW)
            .map(TableRow)
            .collect()
    }

    /// A table.el table (`+---+` borders): Org gives it no rows.
    pub fn is_table_el(&self) -> bool {
        self.rows().is_empty()
    }

    /// The header row: the first row, when it is not a rule and a rule follows it.
    pub fn header(&self) -> Option<TableRow> {
        let rows = self.rows();
        let first = rows.first()?;
        (!first.is_rule() && rows.get(1).is_some_and(TableRow::is_rule)).then(|| first.clone())
    }

    /// The rows of cells after the header (all of them without one); rules
    /// are not rows here. Special rows are included: see [`TableRow::mark`].
    pub fn body(&self) -> Vec<TableRow> {
        let skip = usize::from(self.header().is_some());
        self.rows()
            .into_iter()
            .skip(skip)
            .filter(|r| !r.is_rule())
            .collect()
    }
}

impl TableRow {
    /// The underlying node.
    pub fn syntax(&self) -> &SyntaxNode {
        &self.0
    }

    pub fn span(&self) -> Span {
        Span::of(&self.0)
    }

    /// A rule row (`|---+---|`).
    pub fn is_rule(&self) -> bool {
        self.0.text().to_string().trim_start().starts_with("|-")
    }

    /// The cells, in order (none for a rule).
    pub fn cells(&self) -> Vec<TableCell> {
        self.0
            .children()
            .filter(|c| c.kind() == TABLE_CELL)
            .map(|c| cell(&c))
            .collect()
    }

    /// The row mark in its first cell, if the row is special.
    pub fn mark(&self) -> Option<char> {
        let first = self.cells().into_iter().next()?;
        let mut chars = first.text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if ROW_MARKS.contains(&c) => Some(c),
            _ => None,
        }
    }
}

impl TableCell {
    /// The cell's value: its text with Org's `\vert` read as `|`.
    pub fn value(&self) -> String {
        // An entity name ends at the first non-letter (`\vert{}` ends it
        // explicitly), so `\vertical` is not `\vert` followed by `ical`.
        let t = &self.text;
        let mut out = String::with_capacity(t.len());
        let mut i = 0;
        while let Some(at) = t[i..].find("\\vert") {
            let at = i + at;
            let after = at + "\\vert".len();
            out.push_str(&t[i..at]);
            if t[after..].starts_with("{}") {
                out.push('|');
                i = after + 2;
            } else if t[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            {
                out.push_str("\\vert");
                i = after;
            } else {
                out.push('|');
                i = after;
            }
        }
        out.push_str(&t[i..]);
        out
    }
}

/// A cell node holds its closing `|` (there is no literal pipe in a cell):
/// the text is what is between, trimmed, and the span is that text's.
fn cell(c: &SyntaxNode) -> TableCell {
    let raw = c.text().to_string();
    let start = u32::from(c.text_range().start()) as usize;
    let body = raw.trim_end_matches([' ', '\t']);
    let body = body.strip_suffix('|').unwrap_or(body);
    let lead = body.len() - body.trim_start_matches([' ', '\t']).len();
    let text = body.trim_matches([' ', '\t']).to_string();
    TableCell {
        span: Span::new(start + lead, start + lead + text.len()),
        text,
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
