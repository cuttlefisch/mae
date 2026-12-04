//! The record-table row reader: rows keyed by the header, link cells as the
//! note's edges name them, and the near misses (another table, an unnamed
//! one, a link outside the table) that must not be read as rows.

use super::*;

const BODY: &str = "\
Some text naming [[id:outside][o]].

#+NAME: other
| port | peer |
|------+------|
| x    | [[id:not-this][n]] |

#+NAME: Ports
| port     | peer                              | note        | vlan |
|----------+-----------------------------------+-------------+------|
| ge-1     | [[id:sw:a][a]] [[id:sw:b?kb=K2][b]] | a \\vert{} b |      |
| ge-2     |                                   |             |
| #        | marked                            |             |      |
| ae0      | plain text                        |             | [[id:vlan:10][10]] |
";

#[test]
fn a_named_tables_rows_are_keyed_by_its_header_with_links_resolved() {
    let t = record_table(BODY, "ports")
        .unwrap()
        .expect("found, ignoring case");
    assert_eq!(t.columns, ["port", "peer", "note", "vlan"]);
    let ports: Vec<&str> = t.rows.iter().map(|r| r.text("port").unwrap()).collect();
    assert_eq!(
        ports,
        ["ge-1", "ge-2", "ae0"],
        "the marked row is not a record"
    );
    let r = &t.rows[0];
    assert_eq!(
        r.get("PEER").unwrap().links,
        [
            CellLink {
                target: "sw:a".into(),
                kb: None
            },
            CellLink {
                target: "sw:b".into(),
                kb: Some("K2".into())
            },
        ]
    );
    assert_eq!(r.text("note"), Some("a | b"), "\\vert is a bar");
    assert_eq!(r.text("vlan"), None, "an empty cell is unspecified");
    // A ragged row: the missing cell is absent, the empty ones present.
    let short = &t.rows[1];
    assert!(short.get("vlan").is_none());
    assert_eq!(short.get("note").map(|c| c.text.as_str()), Some(""));
    // Plain text in a cell is no link; a link in another cell is that cell's.
    let ae0 = &t.rows[2];
    assert!(ae0.get("peer").unwrap().links.is_empty());
    assert_eq!(ae0.get("vlan").unwrap().links[0].target, "vlan:10");
    // Nothing from outside the table, nor from the other table.
    let all: Vec<&str> = t
        .rows
        .iter()
        .flat_map(|r| r.cells.iter().flat_map(|(_, c)| &c.links))
        .map(|l| l.target.as_str())
        .collect();
    assert_eq!(all, ["sw:a", "sw:b", "vlan:10"]);
}

#[test]
fn a_cells_links_are_the_notes_edges() {
    let t = record_table(BODY, "ports").unwrap().unwrap();
    let edges: Vec<String> = crate::org_ingest::edges_of_body(BODY)
        .into_iter()
        .map(|l| l.target)
        .collect();
    for l in t
        .rows
        .iter()
        .flat_map(|r| r.cells.iter().flat_map(|(_, c)| &c.links))
    {
        assert!(
            edges.contains(&l.target),
            "{} is an edge of the note",
            l.target
        );
    }
}

#[test]
fn no_table_of_the_name_is_none_and_two_are_refused_never_the_first() {
    assert_eq!(record_table(BODY, "port").unwrap(), None);
    assert_eq!(record_table("no table here", "ports").unwrap(), None);
    // An unnamed table is no named table.
    assert_eq!(
        record_table("| port |\n|------|\n| a |\n", "ports").unwrap(),
        None
    );
    let two = format!("{BODY}\n#+NAME: ports\n| port |\n|------|\n| z |\n");
    assert_eq!(
        record_table(&two, "ports"),
        Err(RecordTableError::Duplicate {
            name: "ports".into(),
            count: 2
        })
    );
}

#[test]
fn a_table_without_a_header_is_refused() {
    let body = "#+NAME: ports\n| ge-1 | x |\n| ge-2 | y |\n";
    assert!(matches!(
        record_table(body, "ports"),
        Err(RecordTableError::NoHeader { .. })
    ));
}

#[test]
fn a_table_in_a_block_is_not_a_table() {
    let body = "#+begin_example\n#+NAME: ports\n| port |\n|------|\n| a |\n#+end_example\n";
    assert_eq!(record_table(body, "ports").unwrap(), None);
}

/// Every cell gets exactly its own links, in order, whatever lies around it:
/// links in the neighbouring cells, several in one cell, a link at a cell's
/// very start or end, and links before, after and in another table. Seeded,
/// so a failing case is reproducible from its seed.
#[test]
fn each_cell_gets_exactly_its_own_links_in_order() {
    for seed in 1..=40u64 {
        let mut s = seed;
        let mut next = move |n: u64| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        let mut want: Vec<Vec<Vec<String>>> = Vec::new();
        let mut body = String::from("Before [[id:pre:1][p]] and [[id:pre:2][q]].\n\n");
        body.push_str("#+NAME: other\n| a |\n|---|\n| [[id:other:1][o]] |\n\n");
        body.push_str("#+NAME: ports\n| port | peer | vlan |\n|------+------+------|\n");
        for row in 0..(1 + next(12)) {
            let mut cells = vec![vec![]];
            let mut line = format!("| p{row} |");
            for col in 0..2 {
                let ids: Vec<String> = (0..next(4)).map(|i| format!("n:{row}-{col}-{i}")).collect();
                // no padding, so a link may touch the cell's own bars
                let text: Vec<String> = ids.iter().map(|id| format!("[[id:{id}][x]]")).collect();
                let pad = if next(2) == 0 { "" } else { " " };
                line.push_str(&format!("{pad}{}{pad}|", text.join(" ")));
                cells.push(ids);
            }
            body.push_str(&line);
            body.push('\n');
            want.push(cells);
        }
        body.push_str("\nAfter [[id:post:1][z]].\n");
        let t = record_table(&body, "ports").unwrap().expect("the table");
        assert_eq!(t.rows.len(), want.len(), "seed {seed}");
        for (r, w) in t.rows.iter().zip(&want) {
            assert!(r.cells[0].1.links.is_empty(), "seed {seed}: the port cell");
            for ((_, cell), ids) in r.cells.iter().zip(w).skip(1) {
                let got: Vec<&str> = cell.links.iter().map(|l| l.target.as_str()).collect();
                assert_eq!(&got, ids, "seed {seed}\n{body}");
            }
        }
    }
}
