//! ADR-127 D2: a property schema's `claim` column says which drawer
//! properties enter a node's claim hash. Only `yes` counts; a key the engine
//! writes can never be one, so stamping a review cannot move the hash.

use crate::*;

fn note(rows: &str) -> String {
    format!(
        ":PROPERTIES:\n:ID: type:claims\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n\
         #+title: Claims\n\n* Kind decision\n:PROPERTIES:\n:DECL: kind\n:NAME: decision\n:END:\n\
         | property | required | value | claim |\n|----------+----------+-------+-------|\n{rows}"
    )
}

fn rows(text: &str) -> (Vec<(String, bool)>, Vec<DeclErrorKind>) {
    let r = read(&note(text));
    let props =
        r.ty.kinds
            .iter()
            .flat_map(|k| k.properties.iter().map(|p| (p.key.clone(), p.claim)))
            .collect();
    (props, r.errors.iter().map(|e| e.kind).collect())
}

#[test]
fn only_yes_makes_a_property_claim_bearing() {
    let (props, errors) = rows(
        "| status | yes | string | yes |\n| owner | no | string | no |\n| note | no | string | |\n",
    );
    assert_eq!(errors, Vec::new());
    assert_eq!(
        props,
        [
            ("status".to_string(), true),
            ("owner".to_string(), false),
            ("note".to_string(), false)
        ]
    );
}

#[test]
fn a_schema_without_the_column_has_no_claim_bearing_property() {
    let text = ":PROPERTIES:\n:ID: type:old\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n\
                * Kind decision\n:PROPERTIES:\n:DECL: kind\n:NAME: decision\n:END:\n\
                | property | required | value |\n|----------+----------+-------|\n\
                | status | yes | string |\n";
    let r = read(text);
    assert_eq!(r.errors, Vec::new());
    assert!(r.ty.kinds[0].properties.iter().all(|p| !p.claim));
}

#[test]
fn an_engine_written_key_is_never_a_claim() {
    for key in [
        "LINK-CHECKED",
        "link-checked",
        "ID",
        "Last-Accessed",
        "hash",
    ] {
        let (props, errors) = rows(&format!("| {key} | no | string | yes |\n"));
        assert_eq!(errors, [DeclErrorKind::ReservedClaim], "{key}");
        assert!(props.is_empty(), "{key}: the row is refused, not read");
    }
    // Declared but not claim-bearing is no error: a kind may describe the stamp.
    let (_, errors) = rows("| link-checked | no | string | no |\n");
    assert_eq!(errors, Vec::new());
}

#[test]
fn a_claim_cell_that_is_not_yes_or_no_is_refused() {
    for bad in ["true", "si", "1", "y"] {
        let (props, errors) = rows(&format!("| status | yes | string | {bad} |\n"));
        assert_eq!(errors, [DeclErrorKind::BadClaim], "{bad}");
        assert!(props.is_empty());
    }
}

#[test]
fn a_table_field_cannot_be_a_claim() {
    let text = note("").replace(
        "| property | required | value | claim |\n|----------+----------+-------+-------|\n",
        "| property | required | value | location | claim |\n\
         |----------+----------+-------+----------+-------|\n\
         | port | no | int | table:ports | yes |\n| status | no | string | drawer | yes |\n",
    );
    let r = read(&text);
    assert_eq!(
        r.errors.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [DeclErrorKind::BadClaim]
    );
    let keys: Vec<_> = r.ty.kinds[0]
        .properties
        .iter()
        .map(|p| (p.key.as_str(), p.claim))
        .collect();
    assert_eq!(keys, [("status", true)]);
}

#[test]
fn a_kind_names_its_state_property_and_it_cannot_also_be_a_claim() {
    let with_state =
        |rows: &str| note(rows).replace(":NAME: decision\n", ":NAME: decision\n:STATE: status\n");
    let r = read(&with_state(
        "| status | yes | string | |\n| owner | no | string | yes |\n",
    ));
    assert_eq!(r.errors, Vec::new());
    assert_eq!(r.ty.kinds[0].state.as_deref(), Some("status"));
    let r = read(&with_state("| STATUS | yes | string | yes |\n"));
    assert_eq!(
        r.errors.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [DeclErrorKind::BadClaim]
    );
    // Without `:STATE:`, there is none.
    assert_eq!(
        read(&note("| status | yes | string | yes |\n")).ty.kinds[0].state,
        None
    );
}

/// A map type note (ADR-121 D16) with the given kinds, each
/// `(name, includes, state, claim rows)`.
fn map(kinds: &[(&str, &str, &str, &[&str])]) -> String {
    let mut text = String::from(
        ":PROPERTIES:\n:ID: type:claims\n:KIND: kb-type\n:TYPE_VERSION: 1\n\
         :MAP: in\n:MAP_FACET: layer\n:END:\n#+title: Claims\n\n\
         * Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n\
         :VOCABULARY: closed\n:FACET: ordered\n:END:\n\
         ** Desk\n:PROPERTIES:\n:ID: layer:desk\n:ORDER: 1\n:END:\n\n",
    );
    for (name, includes, state, claims) in kinds {
        text.push_str(&format!(
            "* Kind {name}\n:PROPERTIES:\n:DECL: kind\n:NAME: {name}\n"
        ));
        for (key, value) in [("INCLUDES", includes), ("STATE", state)] {
            if !value.is_empty() {
                text.push_str(&format!(":{key}: {value}\n"));
            }
        }
        text.push_str(
            ":END:\n| property | required | value | claim |\n\
             |----------+----------+-------+-------|\n",
        );
        for key in *claims {
            text.push_str(&format!("| {key} | no | string | yes |\n"));
        }
        text.push('\n');
    }
    text
}

fn composed(kinds: &[(&str, &str, &str, &[&str])]) -> Vec<DeclErrorKind> {
    let r = read(&map(kinds));
    compose(&[r], &[], NATIVE_CATALOG)
        .errors
        .iter()
        .map(|e| e.error.kind)
        .collect()
}

#[test]
fn a_claim_on_an_inherited_state_key_is_bad_claim_not_dropped() {
    const NONE: &[&str] = &[];
    // The row is here, the state is included, at any depth.
    assert_eq!(
        composed(&[
            ("a", "b", "", &["Status"]),
            ("b", "c", "", NONE),
            ("c", "", "status", NONE),
        ]),
        [DeclErrorKind::BadClaim]
    );
    // The state is here, the row is included.
    assert_eq!(
        composed(&[("a", "b", "status", NONE), ("b", "", "", &["STATUS"])]),
        [DeclErrorKind::BadClaim]
    );
    // A shadowed state is not in force: `b`'s closer one is, so `y` is a claim.
    assert_eq!(
        composed(&[
            ("a", "b", "", &["y"]),
            ("b", "c", "x", NONE),
            ("c", "", "y", NONE),
        ]),
        Vec::new()
    );
    // Two states disagree (refused when hashed), and an unrelated key is fine.
    assert_eq!(composed(&[("a", "", "status", &["owner"])]), Vec::new());
    // A cycle ends.
    assert_eq!(
        composed(&[("a", "b", "", &["owner"]), ("b", "a", "", NONE)]),
        Vec::new()
    );
}
