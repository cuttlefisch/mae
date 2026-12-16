//! The index finds a private note in text shaped as tools really emit it
//! (JSON-escaped, snippeted, re-cased), and does not find a public note.

use super::*;

const SECRET_BODY: &str = "Reunión con el proveedor: el contrato se renueva\n\
    en marzo, con la cláusula de penalización \"revisada\" y\n\tuna nueva tarifa \
    que nadie fuera de este equipo debe conocer todavía.";
const PUBLIC_BODY: &str = "How to run the build: make build, then make test. \
    Nothing here is secret and every word of it may leave the machine.";

fn index() -> PrivateIndex {
    PrivateIndex::build([NoteText {
        id: "7f1c2a9e-secret-note",
        title: "Contrato del proveedor 2027",
        aliases: &["Renovación de marzo".to_string()],
        texts: [
            SECRET_BODY,
            "continuación privada que sigue al título hijo y es larga",
        ],
    }])
}

#[test]
fn a_body_inside_a_json_result_is_found() {
    let json = serde_json::to_string_pretty(&serde_json::json!({
        "id": "other", "body": SECRET_BODY
    }))
    .unwrap();
    assert!(json.contains("\\n"), "fixture: the body really is escaped");
    assert_eq!(index().carried(&json), ["7f1c2a9e-secret-note"]);
}

#[test]
fn a_snippet_is_found_once_it_reaches_the_window_run() {
    let norm: Vec<char> = normalize(SECRET_BODY).chars().collect();
    let run = SHINGLE + MIN_SHINGLES - 1;
    let at = |n: usize| -> String { norm[10..10 + n].iter().collect() };
    assert!(index().carried(&format!("…{}…", at(run - 1))).is_empty());
    assert_eq!(index().carried(&format!("…{}…", at(run))).len(), 1);
    // Re-cased and re-wrapped, as a renderer might.
    assert_eq!(
        index()
            .carried(&at(80).to_uppercase().replace(' ', "\n  "))
            .len(),
        1
    );
}

#[test]
fn an_id_title_alias_or_continuation_is_found() {
    for text in [
        "see node 7F1C2A9E-SECRET-NOTE for details",
        "results: [\"Contrato del  proveedor\\n2027\"]",
        "alias RENOVACIÓN DE MARZO",
        "continuación privada que sigue al título hijo y es larga",
    ] {
        assert_eq!(index().carried(text).len(), 1, "{text}");
    }
}

#[test]
fn public_text_and_short_ids_are_not_found() {
    assert!(index().carried(PUBLIC_BODY).is_empty());
    // A phrase shorter than the window run, shared with the private note.
    assert!(index()
        .carried("el contrato se renueva en marzo")
        .is_empty());
    let short = PrivateIndex::build([NoteText {
        id: "n:a",
        title: "A",
        aliases: &[],
        texts: ["x", ""],
    }]);
    assert!(short.carried("n:a and A and x").is_empty());
}

#[test]
fn each_note_is_reported_once_and_sorted() {
    let two = PrivateIndex::build([
        NoteText {
            id: "zz-second-note",
            title: "",
            aliases: &[],
            texts: [PUBLIC_BODY, ""],
        },
        NoteText {
            id: "aa-first-note-x",
            title: "",
            aliases: &[],
            texts: [SECRET_BODY, ""],
        },
    ]);
    let text = format!("{SECRET_BODY} {SECRET_BODY} {PUBLIC_BODY} aa-first-note-x");
    assert_eq!(two.carried(&text), ["aa-first-note-x", "zz-second-note"]);
}

#[test]
fn normalizing_undoes_json_escapes_and_whitespace() {
    assert_eq!(normalize("  A\\nB\\t\\\"c\\\\  d\r\n"), "a b \"c\\ d");
}

/// A body of `len` normalized characters, letters with a space every six,
/// never at either end.
fn body_of(len: usize, seed: usize) -> String {
    (0..len)
        .map(|i| {
            if i % 6 == 5 && i + 1 != len {
                ' '
            } else {
                (b'a' + ((i * 7 + seed) % 26) as u8) as char
            }
        })
        .collect()
}

/// A body too short for the window run (under 47 characters) is matched
/// whole: from 32 to 46 characters it has 1 to 15 windows, never the 16 a
/// longer body needs, so it would otherwise never be found. The 31 and 47
/// controls stand on either side, and the body is the only thing to match.
#[test]
fn a_body_too_short_for_the_window_run_is_found_whole() {
    for (seed, len) in [31, 32, 40, 46, 47].into_iter().enumerate() {
        let body = body_of(len, seed);
        assert_eq!(normalize(&body).chars().count(), len, "fixture");
        let index = PrivateIndex::build([NoteText {
            id: "n",
            title: "",
            aliases: &[],
            texts: [&body, ""],
        }]);
        let quoted = format!("{{\"snippet\": \"before {body} after\"}}");
        assert_eq!(index.carried(&quoted), ["n"], "len {len}");
        let other = body_of(len, seed + 13);
        assert!(index.carried(&other).is_empty(), "len {len}: another body");
    }
}
