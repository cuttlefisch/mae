use super::*;
use serde_json::Value;

/// The source of truth: every case of the search fixture, run through the
/// rules exactly as the daemon runs them (parse, match, rank, cut, first
/// match).
#[test]
fn every_case_of_the_search_fixture() {
    let d: Value = serde_json::from_str(include_str!(
        "../../../docs/verification/fixtures/search/search.json"
    ))
    .unwrap();
    let pages: Vec<Page> = d["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap();
            Page::new(s("id"), s("title"), s("body"), &[])
        })
        .collect();
    let default_limit = d["default_limit"].as_u64().unwrap() as usize;
    let mut failed = Vec::new();
    let cases = d["cases"].as_array().unwrap();
    for c in cases {
        let q = Query::parse(c["query"].as_str().unwrap());
        let limit = c["limit"].as_u64().map_or(default_limit, |l| l as usize);
        let got: Vec<&str> = rank(&pages, &q)
            .into_iter()
            .take(limit)
            .map(|p| p.id.as_str())
            .collect();
        let want: Vec<&str> = c["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if got != want {
            failed.push(format!("{}: got {got:?}, want {want:?}", c["case"]));
            continue;
        }
        let Some(first) = want.first() else { continue };
        let page = pages.iter().find(|p| p.id == *first).unwrap();
        let got = page
            .first_match(&q)
            .map(|(s, e)| page.body.original_of(s, e));
        let want = c["first_match"].as_str().map(str::to_string);
        if got != want {
            failed.push(format!(
                "{} first_match: got {got:?}, want {want:?}",
                c["case"]
            ));
        }
    }
    assert!(cases.len() >= 48, "the fixture lost cases");
    assert!(
        failed.is_empty(),
        "{} failing:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn folding_drops_case_accents_and_the_tilde() {
    for (a, b) in [
        ("Árbol", "arbol"),
        ("a\u{301}rbol", "arbol"),
        ("NIÑO", "nino"),
        ("Pingüino", "pinguino"),
        ("Straße", "strasse"),
        ("a \t\n b", "a b"),
    ] {
        assert_eq!(fold(a), b, "{a:?}");
    }
}

#[test]
fn a_match_maps_back_to_the_text_it_came_from() {
    let f = Folded::of("Un  ÁRBOL\tgrande");
    let at = f.text.find("arbol grande").unwrap();
    assert_eq!(
        f.original_of(at, at + "arbol grande".len()),
        "ÁRBOL\tgrande"
    );
}

#[test]
fn a_hash_word_is_a_tag_term() {
    let q = Query::parse("#Auditoría camino");
    assert_eq!(
        q.terms,
        vec![Term::Tag("auditoria".into()), Term::Text("camino".into())]
    );
    let tagged = Page::new("a", "Camino", "", &["auditoría".into()]);
    let untagged = Page::new("b", "Camino", "auditoria", &[]);
    assert!(tagged.matches(&q));
    // The word in the body is not the tag.
    assert!(!untagged.matches(&q));
    // A bare `#` is no term.
    assert!(Query::parse("#").terms.is_empty());
}

#[test]
fn a_page_that_matched_only_by_tag_has_no_first_match() {
    let q = Query::parse("#ruta");
    let p = Page::new("a", "Camino", "Sin la palabra.", &["ruta".into()]);
    assert!(p.matches(&q));
    assert_eq!(p.first_match(&q), None);
    assert_eq!(p.tier(&q), 4);
}

#[test]
fn the_excerpt_is_around_the_match_in_the_original_text() {
    let body = format!(
        "{} la AUDITORÍA anual {}",
        "relleno ".repeat(40),
        "cola ".repeat(40)
    );
    let p = Page::new("a", "t", &body, &[]);
    let q = Query::parse("auditoria");
    let m = p.first_match(&q).unwrap();
    let [before, hit, after] = excerpt(&p.body, m, 30);
    assert_eq!(hit, "AUDITORÍA");
    assert!(
        before.starts_with('…') && before.ends_with("la "),
        "{before:?}"
    );
    assert!(
        after.starts_with(" anual") && after.ends_with('…'),
        "{after:?}"
    );
    assert!(before.chars().count() <= 32 && after.chars().count() <= 32);
}

#[test]
fn the_lead_cuts_at_a_space() {
    let p = Page::new("a", "t", "uno dos tres cuatro", &[]);
    assert_eq!(lead(&p.body, 10), "uno dos…");
    assert_eq!(lead(&p.body, 100), "uno dos tres cuatro");
}
