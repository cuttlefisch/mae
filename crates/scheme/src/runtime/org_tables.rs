//! `(org-tables TEXT)`: the org tables in TEXT, read by MAE's one org parser
//! (mae-org, ADR-112) with the KB's own parse options, so a rule reads a
//! table exactly as ingest reads the note. A projection only: nothing is
//! stored, and the facts stay where people edit them.
//!
//! Each table is identified every way a note identifies one, so the caller
//! chooses: its `#+NAME:` (or #f), the path of headlines it sits under
//! (outermost first), and its header row (the first row, when a rule
//! follows it). Rows are the non-rule rows after the header, each with its
//! 1-based line number in TEXT (a finding can cite the line) and its cells as
//! written, trimmed: links and markup are kept verbatim. Org's table.el
//! tables (`+---+` borders) have no rows and are skipped.

use mae_org::SyntaxKind::{
    AFFILIATED_KEYWORD, HEADLINE, HEADLINE_TITLE, TABLE, TABLE_CELL, TABLE_ROW,
};
use mae_org::SyntaxNode;

use crate::lisp_error::Arity;
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

/// One table, as the projection gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub name: Option<String>,
    pub headlines: Vec<String>,
    /// 1-based line of the table's first row.
    pub line: usize,
    pub header: Option<Vec<String>>,
    /// (1-based line, cells).
    pub rows: Vec<(usize, Vec<String>)>,
}

fn is_rule(row: &SyntaxNode) -> bool {
    row.text().to_string().trim_start().starts_with("|-")
}

fn cells(row: &SyntaxNode) -> Vec<String> {
    row.children()
        .filter(|c| c.kind() == TABLE_CELL)
        .map(|c| {
            // A cell node holds its closing `|` (org has no literal pipe in a
            // cell: it is written `\vert`).
            let t = c.text().to_string();
            let t = t.trim_end_matches([' ', '\t']);
            t.strip_suffix('|')
                .unwrap_or(t)
                .trim_matches([' ', '\t'])
                .to_string()
        })
        .collect()
}

/// `#+NAME:`'s value among the table's affiliated keywords.
fn name_of(table: &SyntaxNode) -> Option<String> {
    table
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

/// The titles of the headlines `node` sits under, outermost first.
fn headlines_of(node: &SyntaxNode) -> Vec<String> {
    let mut out: Vec<String> = node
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

/// Every org table in `text`.
pub fn tables(text: &str) -> Vec<Table> {
    let options = &mae_kb::org_ingest::org_options().parse;
    let doc = mae_org::parse(text, options);
    // Line starts, to turn a byte offset into a 1-based line number.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |n: &SyntaxNode| {
        let at = usize::from(n.text_range().start());
        starts.partition_point(|s| *s <= at)
    };
    let mut out = Vec::new();
    for table in doc.syntax().descendants().filter(|n| n.kind() == TABLE) {
        let rows: Vec<SyntaxNode> = table.children().filter(|c| c.kind() == TABLE_ROW).collect();
        let Some(first) = rows.first() else {
            continue; // a table.el table: no rows to read
        };
        let header_follows = rows.get(1).is_some_and(is_rule) && !is_rule(first);
        let header = header_follows.then(|| cells(first));
        let body = rows
            .iter()
            .skip(usize::from(header_follows))
            .filter(|r| !is_rule(r))
            .map(|r| (line_of(r), cells(r)))
            .collect();
        out.push(Table {
            name: name_of(&table),
            headlines: headlines_of(&table),
            line: line_of(first),
            header,
            rows: body,
        });
    }
    out
}

fn strings(v: &[String]) -> Value {
    Value::list(v.iter().map(|s| Value::string(s.as_str())))
}

fn table_value(t: Table) -> Value {
    let entry = |k: &str, v: Value| Value::cons(Value::symbol(k), v);
    let rows = t.rows.into_iter().map(|(line, cells)| {
        Value::list(vec![
            entry("line", Value::Int(line as i64)),
            entry("cells", strings(&cells)),
        ])
    });
    Value::list(vec![
        entry("name", t.name.map_or(Value::Bool(false), Value::string)),
        entry("headlines", strings(&t.headlines)),
        entry("line", Value::Int(t.line as i64)),
        entry(
            "header",
            t.header.as_deref().map_or(Value::Bool(false), strings),
        ),
        entry("rows", Value::list(rows)),
    ])
}

/// Register `org-tables`.
pub(super) fn register_org_tables_fn(vm: &mut Vm) {
    vm.register_fn(
        "org-tables",
        "The org tables in TEXT (typically a KB node's body), read by MAE's org parser: \
         (org-tables TEXT) → a list of alists, one per table: name (its #+NAME, or #f), \
         headlines (the headline titles it sits under, outermost first), line (its first row's \
         1-based line), header (the first row's cells when a rule follows it, else #f), and \
         rows, each ((line . N) (cells . (STRING ...))), cells trimmed with links and markup \
         as written. Rule rows are not rows.",
        Arity::Fixed(1),
        tier::PURE,
        |args: &[Value]| {
            let text = args[0].as_str()?;
            Ok(Value::list(tables(text).into_iter().map(table_value)))
        },
    );
}

#[cfg(test)]
#[path = "org_tables_tests.rs"]
mod tests;
