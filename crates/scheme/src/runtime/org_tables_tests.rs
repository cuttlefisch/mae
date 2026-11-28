//! `org-tables` on notes shaped like the verification KBs' (a network table
//! under a headline, a key-value sheet, a register with links in cells).

use super::*;

const NOTE: &str = "\
:PROPERTIES:
:ID: flow:dns
:END:
#+title: DNS flow

* Red
| Protocolo | Puerto | Aplicación | Estado | Nota |
|-----------+--------+------------+--------+------|
| UDP       |     53 | DNS        | activo |      |
| TCP       |     53 | DNS        | activo | AXFR |

* Ficha
** Detalle
#+NAME: ficha-dns
| Campo          | Valor                           |
|----------------+---------------------------------|
| Estado         | activo                          |
| Responsable    | [[id:person:ops][Operaciones]]  |
| Cifrado mínimo | *TLS 1.2*                       |

* Sin cabecera
| a | b |
| c | d |
";

#[test]
fn every_table_comes_with_its_name_headlines_header_and_lined_rows() {
    let t = tables(NOTE);
    assert_eq!(t.len(), 3);

    let red = &t[0];
    assert_eq!(red.name, None);
    assert_eq!(red.headlines, ["Red"]);
    assert_eq!(red.line, 7);
    assert_eq!(
        red.header.as_deref().unwrap(),
        ["Protocolo", "Puerto", "Aplicación", "Estado", "Nota"]
    );
    assert_eq!(
        red.rows,
        [
            (
                9,
                vec![
                    "UDP".into(),
                    "53".into(),
                    "DNS".into(),
                    "activo".into(),
                    "".into()
                ]
            ),
            (
                10,
                vec![
                    "TCP".into(),
                    "53".into(),
                    "DNS".into(),
                    "activo".into(),
                    "AXFR".into()
                ]
            ),
        ]
    );

    let ficha = &t[1];
    assert_eq!(ficha.name.as_deref(), Some("ficha-dns"));
    assert_eq!(ficha.headlines, ["Ficha", "Detalle"], "outermost first");
    let row = |key: &str| {
        ficha
            .rows
            .iter()
            .find(|(_, c)| c[0] == key)
            .map(|(line, c)| (*line, c[1].clone()))
    };
    assert_eq!(row("Estado"), Some((17, "activo".into())));
    assert_eq!(
        row("Responsable"),
        Some((18, "[[id:person:ops][Operaciones]]".into())),
        "links kept as written"
    );
    assert_eq!(
        row("Cifrado mínimo"),
        Some((19, "*TLS 1.2*".into())),
        "markup kept"
    );

    let bare = &t[2];
    assert_eq!(bare.header, None, "no rule after the first row: no header");
    assert_eq!(bare.rows.len(), 2);
}

/// Each row's line number names the line that holds it: a citation can
/// quote that exact line.
#[test]
fn a_rows_line_number_is_the_line_that_holds_it() {
    let lines: Vec<&str> = NOTE.lines().collect();
    for t in tables(NOTE) {
        for (line, cells) in &t.rows {
            let text = lines[line - 1];
            for c in cells.iter().filter(|c| !c.is_empty()) {
                assert!(
                    text.contains(c.as_str()),
                    "line {line} {text:?} lacks {c:?}"
                );
            }
        }
    }
}

#[test]
fn text_without_tables_has_none() {
    assert!(tables("").is_empty());
    assert!(tables("* Heading\nJust prose | with a pipe.\n").is_empty());
}

#[test]
fn the_scheme_primitive_returns_the_documented_shape() {
    let mut rt = crate::runtime::SchemeRuntime::new().unwrap();
    let src = "* Ficha\n| Campo | Valor |\n|---|---|\n| Estado | activo |\n";
    rt.eval(&format!("(define t (car (org-tables {src:?})))"))
        .unwrap();
    assert_eq!(
        rt.eval("(cdr (assq 'headlines t))").unwrap(),
        r#"("Ficha")"#
    );
    assert_eq!(
        rt.eval("(cdr (assq 'header t))").unwrap(),
        r#"("Campo" "Valor")"#
    );
    assert_eq!(
        rt.eval("(cdr (assq 'rows t))").unwrap(),
        r#"(((line . 4) (cells "Estado" "activo")))"#
    );
    assert_eq!(rt.eval("(cdr (assq 'name t))").unwrap(), "#f");
}
