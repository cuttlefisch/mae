//! A record table's rows (ADR-121 D5.9, Amendment 1 E2): an instance note's
//! `#+NAME:`d table, read once, over `mae-org`'s table view, never a second
//! table parser. `mae_kbtypes` reads a kind's record-table SCHEMA; this reads
//! a note's ROWS, for `floor_model`'s port tables and, later, D6's table
//! checks.
//!
//! A cell is its value as written (`\vert` read as `|`, [`mae_org::TableCell::value`])
//! and the KB links in it, resolved to the node ids they name exactly as the
//! note's edges are derived ([`crate::org_ingest::edges_of_body`]: the same
//! parse, the same link filter), so a cell's link and the note's edge are
//! one fact. Which column is link-typed is the schema's business, not this
//! reader's: every cell carries both.

use mae_org::Table;

use crate::org_ingest::{derive, is_edge};

/// A KB link in a cell: the node id it names, and the KB a `?kb=`
/// qualifies it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellLink {
    pub target: String,
    pub kb: Option<String>,
}

/// One cell: its value as written, trimmed, and the links in it, in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordCell {
    pub text: String,
    pub links: Vec<CellLink>,
}

/// One body row, keyed by its table's header. A ragged row's missing cells
/// are absent; an empty one is present with empty text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordRow {
    pub cells: Vec<(String, RecordCell)>,
}

impl RecordRow {
    /// The cell under `column` (D4's match key: case and normalisation do not
    /// matter); the first, if the header repeats a column.
    pub fn get(&self, column: &str) -> Option<&RecordCell> {
        self.cells
            .iter()
            .find(|(c, _)| mae_kbtypes::key_matches(c, column))
            .map(|(_, v)| v)
    }

    /// The cell's text under `column`, `None` when absent or empty.
    pub fn text(&self, column: &str) -> Option<&str> {
        self.get(column)
            .map(|c| c.text.as_str())
            .filter(|t| !t.is_empty())
    }
}

/// A record table: its header, as written, and its body rows in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTable {
    pub columns: Vec<String>,
    pub rows: Vec<RecordRow>,
}

/// Why a note's table named so cannot be read. Each is said, never guessed
/// around: two tables of one name are not "the first".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordTableError {
    /// More than one table has the name.
    Duplicate { name: String, count: usize },
    /// No header row followed by a rule.
    NoHeader { name: String },
    /// A table.el table, which Org gives no rows.
    TableEl { name: String },
}

impl std::fmt::Display for RecordTableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Duplicate { name, count } => write!(f, "{count} tables are named {name:?}"),
            Self::NoHeader { name } => {
                write!(f, "table {name:?} has no header row followed by a rule")
            }
            Self::TableEl { name } => write!(f, "table {name:?} is a table.el table"),
        }
    }
}

/// The table `body` names `name` (`#+NAME:`, compared ignoring case), read
/// as records; `Ok(None)` when there is none. A special row (Org's row marks)
/// is not a record and is skipped.
pub fn record_table(body: &str, name: &str) -> Result<Option<RecordTable>, RecordTableError> {
    if !body.contains('|') {
        return Ok(None);
    }
    let (doc, sem) = derive(body);
    let named: Vec<Table> = doc
        .syntax()
        .descendants()
        .filter_map(Table::cast)
        .filter(|t| {
            t.name()
                .is_some_and(|n| n.eq_ignore_ascii_case(name.trim()))
        })
        .collect();
    let err_name = || name.to_string();
    let table = match named.as_slice() {
        [] => return Ok(None),
        [one] => one,
        many => {
            return Err(RecordTableError::Duplicate {
                name: err_name(),
                count: many.len(),
            })
        }
    };
    if table.is_table_el() {
        return Err(RecordTableError::TableEl { name: err_name() });
    }
    let header = table
        .header()
        .ok_or_else(|| RecordTableError::NoHeader { name: err_name() })?;
    let columns: Vec<String> = header.cells().into_iter().map(|c| c.value()).collect();
    // By start, so each cell finds its links by a binary search rather than a
    // scan of the whole note: a table of many linked cells would otherwise
    // cost cells × links before any cap could refuse it. Stable, so links
    // that start together keep the parse's order.
    let mut links: Vec<_> = sem
        .links
        .iter()
        .filter(|l| is_edge(l) && !l.target.is_empty())
        .collect();
    links.sort_by_key(|l| l.span.start);
    let rows = table
        .body()
        .into_iter()
        .filter(|r| r.mark().is_none())
        .map(|r| RecordRow {
            cells: columns
                .iter()
                .cloned()
                .zip(r.cells().into_iter().map(|c| RecordCell {
                    links: links_in(&links, c.span),
                    text: c.value(),
                }))
                .collect(),
        })
        .collect();
    Ok(Some(RecordTable { columns, rows }))
}

/// The links whose text lies inside `span`, as the note's edges name them.
/// `links` is sorted by start: the ones starting inside the span are one run.
fn links_in(links: &[&mae_org::SemanticLink], span: mae_org::Span) -> Vec<CellLink> {
    let from = links.partition_point(|l| l.span.start < span.start);
    links[from..]
        .iter()
        .take_while(|l| l.span.start < span.end)
        .filter(|l| l.span.end <= span.end)
        .map(|l| CellLink {
            target: l.target.clone(),
            kb: l
                .attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("kb"))
                .map(|(_, v)| v.clone()),
        })
        .collect()
}

#[cfg(test)]
#[path = "record_table_tests.rs"]
mod tests;
