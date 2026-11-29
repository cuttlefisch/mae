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

/// Every org table in `text`, through mae-org's table view (the one table
/// derivation, ADR-121 D2), parsed with the KB's own options.
pub fn tables(text: &str) -> Vec<Table> {
    let options = &mae_kb::org_ingest::org_options().parse;
    let doc = mae_org::parse(text, options);
    // Line starts, to turn a byte offset into a 1-based line number.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_at = |at: u32| starts.partition_point(|s| *s <= at as usize);
    let texts = |row: &mae_org::TableRow| row.cells().into_iter().map(|c| c.text).collect();
    doc.syntax()
        .descendants()
        .filter_map(mae_org::Table::cast)
        .filter(|t| !t.is_table_el())
        .map(|t| Table {
            name: t.name(),
            headlines: t.headline_path(),
            line: line_at(t.rows()[0].span().start),
            header: t.header().as_ref().map(texts),
            rows: t
                .body()
                .iter()
                .map(|r| (line_at(r.span().start), texts(r)))
                .collect(),
        })
        .collect()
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
