//! The table view: identification, rows, cells and their spans, row marks,
//! and `\vert` (see `mutants/org-table-view.toml`).

use super::*;
use crate::{parse, ParseOptions};

fn tables(text: &str) -> Vec<Table> {
    parse(text, &ParseOptions::default())
        .syntax()
        .descendants()
        .filter_map(Table::cast)
        .collect()
}

const NOTE: &str = "\
* Red
| Protocolo | Puerto | Ubicación |
|-----------+--------+-----------|
| UDP       |     53 | Señor     |
|-----------+--------+-----------|
| TCP       |     53 |           |

* Ficha
** Detalle
#+NAME: ficha
| Estado | activo |
| Nota   | a\\vert b |
";

#[test]
fn a_table_is_identified_by_name_headlines_and_header() {
    let ts = tables(NOTE);
    assert_eq!(ts.len(), 2);
    let red = &ts[0];
    assert_eq!(red.name(), None);
    assert_eq!(red.headline_path(), ["Red"]);
    let header: Vec<_> = red
        .header()
        .unwrap()
        .cells()
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(header, ["Protocolo", "Puerto", "Ubicación"]);
    let body: Vec<Vec<String>> = red
        .body()
        .iter()
        .map(|r| r.cells().into_iter().map(|c| c.text).collect())
        .collect();
    assert_eq!(
        body,
        [vec!["UDP", "53", "Señor"], vec!["TCP", "53", ""]],
        "rules are not rows"
    );
    let ficha = &ts[1];
    assert_eq!(ficha.name().as_deref(), Some("ficha"));
    assert_eq!(ficha.headline_path(), ["Ficha", "Detalle"]);
    assert!(
        ficha.header().is_none(),
        "no rule follows the first row: no header"
    );
    assert_eq!(ficha.body().len(), 2);
}

/// Every cell's span slices the parsed text back to the cell's text, so a
/// finding can cite the cell exactly (non-ASCII text included).
#[test]
fn every_cell_span_slices_back_to_its_text() {
    for t in tables(NOTE) {
        for row in t.rows() {
            for c in row.cells() {
                assert_eq!(&NOTE[c.span.range()], c.text, "{c:?}");
            }
        }
    }
}

#[test]
fn a_first_row_that_is_a_rule_is_no_header() {
    let ts = tables("|---+---|\n| a | b |\n|---+---|\n");
    assert!(ts[0].header().is_none());
    assert_eq!(ts[0].body().len(), 1);
}

#[test]
fn a_table_el_table_has_no_rows() {
    let ts = tables("+---+---+\n| a | b |\n+---+---+\n");
    assert!(
        ts.iter().all(|t| t.is_table_el() && t.body().is_empty()),
        "{ts:?}"
    );
}

#[test]
fn special_rows_are_marked_and_only_by_a_lone_mark() {
    let ts =
        tables("| ! | x  | y |\n| # | 1  | 2 |\n|   | 3  | 4 |\n| #x | 5 | 6 |\n| / | 7 | 8 |\n");
    let marks: Vec<Option<char>> = ts[0].rows().iter().map(TableRow::mark).collect();
    assert_eq!(marks, [Some('!'), Some('#'), None, None, Some('/')]);
}

#[test]
fn vert_is_a_pipe_only_as_a_whole_entity() {
    let cell = |text: &str| TableCell {
        text: text.into(),
        span: Span::default(),
    };
    assert_eq!(cell("a\\vert b").value(), "a| b");
    assert_eq!(cell("x\\vert{}y").value(), "x|y");
    assert_eq!(cell("\\vert").value(), "|");
    assert_eq!(
        cell("\\vertical").value(),
        "\\vertical",
        "another entity name"
    );
    assert_eq!(cell("plain").value(), "plain");
    let ts = tables(NOTE);
    assert_eq!(ts[1].body()[1].cells()[1].value(), "a| b");
}

/// Body rows are ragged: a row has the cells it is written with, never
/// padded to the header's width or cut to it. A trailing `|` closes the last
/// cell without adding one, an empty cell between bars is a cell, and an
/// unclosed last cell is still a cell. A KB type reads this to refuse a
/// record row with the wrong number of fields (ADR-121 D2).
#[test]
fn body_rows_are_ragged_never_padded_or_cut() {
    let ts = tables("| a | b | c |\n|---+---+---|\n| x |\n| y | |\n| w | v\n| 1 | 2 | 3 | 4 |\n");
    let body: Vec<Vec<String>> = ts[0]
        .body()
        .iter()
        .map(|r| r.cells().into_iter().map(|c| c.text).collect())
        .collect();
    assert_eq!(
        body,
        [
            vec!["x"],
            vec!["y", ""],
            vec!["w", "v"],
            vec!["1", "2", "3", "4"],
        ]
    );
}
