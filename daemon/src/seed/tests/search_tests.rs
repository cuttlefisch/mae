//! `kb/query.search` against a real seeded KB, and the fixture a browser
//! client builds against: `docs/verification/fixtures/kb-search/query_search.json`,
//! every case an answer this daemon gave (written with `MAE_BLESS_FIXTURES`
//! set), compared whole.

use std::path::Path;

use mae_mcp::identity::Identity;
use serde_json::{json, Value};

use super::apply_tests::{fixture_repo, seeded, KB};
use crate::kb_query::{self, KbQueryLimits};

const ACCENT: &str = "0c000000-0000-4000-8000-000000000001";
const NFD: &str = "0c000000-0000-4000-8000-000000000002";
const SHARP_S: &str = "0c000000-0000-4000-8000-000000000003";
const PLAIN: &str = "0c000000-0000-4000-8000-000000000004";
/// The highest id: a scan capped at two nodes never reaches it.
const LONG: &str = "0c000000-0000-4000-8000-000000000005";

fn page(id: &str, title: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\n{body}")
}

fn corpus() -> Vec<(&'static str, String)> {
    let filler = "Relleno. ".repeat(30); // 270 characters before the match
    vec![
        (
            "a.org",
            page(ACCENT, "Árbol de decisiones", "Raíz y ramas.\n"),
        ),
        // `a` + U+0301: the decomposed spelling macOS writes.
        (
            "b.org",
            page(NFD, "Notas", "Un a\u{301}rbol genealógico.\n"),
        ),
        ("c.org", page(SHARP_S, "Straße", "Ein Weg.\n")),
        (
            "d.org",
            page(
                PLAIN,
                "Plain",
                "#+filetags: :ruta:\nUn *arbol* sin tilde.\n",
            ),
        ),
        (
            "e.org",
            page(LONG, "Long", &format!("{filler}needle-word al final.\n")),
        ),
    ]
}

/// A `kb/query.search` call by `who`, as `{result}` or `{error: {kind}}`.
async fn search(
    store: &crate::doc_store::DocStore,
    who: &str,
    params: Value,
    limits: KbQueryLimits,
) -> Value {
    match kb_query::dispatch(
        "kb/query.search",
        &params,
        store,
        crate::collab_handler::Caller::keyed(Some(who)),
        limits,
    )
    .await
    {
        Ok(result) => json!({ "result": result }),
        Err(e) => {
            let data = e.data.as_deref().cloned().unwrap_or(Value::Null);
            json!({ "error": { "kind": data["kind"] } })
        }
    }
}

fn ids(answer: &Value) -> Vec<&str> {
    answer["result"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect()
}

/// One case: its name, its params, the limits it ran under, its answer.
type Case = (&'static str, Value, KbQueryLimits, Value);

/// Every fixture case, run against the seeded KB as its owner.
async fn run_cases(store: &crate::doc_store::DocStore, me: &str) -> Vec<Case> {
    let d = KbQueryLimits::default;
    let capped = KbQueryLimits {
        search_max_nodes: 2,
        ..d()
    };
    let q = |query: &str| json!({ "kb_id": KB, "query": query });
    let paged =
        |offset: u64| json!({ "kb_id": KB, "query": "árbol", "limit": 1, "offset": offset });
    let mut cases: Vec<Case> = Vec::new();
    for (name, params, limits) in [
        ("accents and case fold, ranked", q("árbol"), d()),
        ("case folds", q("ÁRBOL"), d()),
        ("a query without its accent", q("arbol"), d()),
        ("full case folding", q("STRASSE"), d()),
        ("the excerpt is around the match", q("needle-word"), d()),
        ("a page of one", paged(0), d()),
        ("the next page", paged(1), d()),
        ("the last page", paged(2), d()),
        ("a phrase", q("\"arbol genealogico\""), d()),
        ("words in any field", q("genealogico notas"), d()),
        ("a tag", q("#ruta"), d()),
        ("scan cap reached", q("needle-word"), capped),
        ("an empty query finds nothing", q("  "), d()),
        ("missing query", json!({ "kb_id": KB }), d()),
        (
            "an offset that is not a count",
            json!({ "kb_id": KB, "query": "árbol", "offset": -1 }),
            d(),
        ),
    ] {
        let answer = search(store, me, params.clone(), limits).await;
        cases.push((name, params, limits, answer));
    }

    cases
}

/// The rules, asserted on the answers before they become the fixture.
fn assert_rules(cases: &[Case]) {
    let at = |i: usize| &cases[i].3;
    let r = |i: usize| &at(i)["result"];
    // Title start first, then the body matches by title: Notas, Plain.
    assert_eq!(ids(at(0)), [ACCENT, NFD, PLAIN], "folded and ranked");
    assert_eq!(r(1), r(0), "case-insensitive");
    assert_eq!(r(2), r(0), "accent-insensitive");
    assert_eq!(ids(at(3)), [SHARP_S], "ß folds to ss");
    let long = &r(4)["results"][0];
    assert_eq!(long["id"], LONG);
    assert_eq!(long["highlight"]["match"], "needle-word");
    let excerpt = long["excerpt"].as_str().unwrap();
    assert!(excerpt.starts_with('…') && excerpt.contains("needle-word al final."));
    // The decomposed body's match comes back as written, in NFC.
    assert_eq!(r(0)["results"][1]["highlight"]["match"], "árbol");
    // Markup is not text: `*arbol*` reads as `arbol`.
    assert_eq!(r(0)["results"][2]["excerpt"], "Un arbol sin tilde.");
    // A title-only match has no highlight.
    assert_eq!(r(0)["results"][0]["highlight"], Value::Null);
    // Paging walks the ranking, and says where the next page starts.
    for (i, id, next) in [
        (5, ACCENT, json!(1)),
        (6, NFD, json!(2)),
        (7, PLAIN, Value::Null),
    ] {
        assert_eq!(ids(at(i)), [id], "page {i}");
        assert_eq!(r(i)["next_offset"], next, "page {i}");
        assert_eq!(r(i)["matched"], 3, "page {i}");
        assert_eq!(r(i)["truncated"], false, "page {i}");
    }
    assert_eq!(ids(at(8)), [NFD], "a phrase");
    assert_eq!(ids(at(9)), [NFD], "one word in the title, one in the body");
    assert_eq!(ids(at(10)), [PLAIN], "a tag");
    assert_eq!(r(10)["results"][0]["highlight"], Value::Null);
    let cap = r(11);
    assert_eq!(ids(at(11)), Vec::<&str>::new());
    assert_eq!(
        (cap["scanned"].as_u64(), cap["total"].as_u64()),
        (Some(2), Some(5))
    );
    assert_eq!(cap["truncated"], true, "the cap ended the scan");
    assert_eq!(ids(at(12)), Vec::<&str>::new());
    assert_eq!(
        (r(12)["scanned"].as_u64(), &r(12)["truncated"]),
        (Some(0), &json!(false))
    );
    assert_eq!(at(13)["error"]["kind"], "invalid_params");
    assert_eq!(at(14)["error"]["kind"], "invalid_params");
}

/// The fixture: the rules in words, every case, and the non-member's refusal.
fn fixture(cases: &[Case], refused: &Value) -> Value {
    let d = KbQueryLimits::default;
    json!({
        "method": "kb/query.search",
        "rules": [
            "Which pages match, and in what order, follows docs/verification/fixtures/search/search.json: words and quoted phrases, every one in the title or in the body's rendered text (no markup, link targets, drawers, keywords or comments); case, accents and ñ fold away (arbol = árbol, nino = niño); a word written #name matches a page tagged name.",
            "Ranked over every node examined: the title equal to the query, then starting with it, then holding every word, then the rest; within each, by folded title, then id.",
            "excerpt is plain text around the first match in the body, cut at spaces, with … where it is cut. highlight splits it as {before, match, after}; null when the page matched by its title or a tag only, and the excerpt is then the body's start.",
            "limit is one page: it defaults to and is clamped to the operator's max_search_results, and to at least 1. offset (default 0) is where the page starts in the ranking; next_offset is the next page's, null on the last. matched counts every hit among the nodes examined.",
            "The scan examines at most search_max_nodes nodes (the operator's kb_query_search_max_nodes, default 10,000), in node-id order. truncated is true when that cap ended the scan with nodes unexamined; scanned and total say how far it got. A query with no terms examines nothing and finds nothing.",
            "An E2E-encrypted KB is refused with kind e2e_unsupported before any node is read.",
            "A caller who cannot read the KB is refused, and the refusal names no node.",
        ],
        "cases": cases.iter().map(|(name, params, limits, answer)| {
            let mut c = json!({ "name": name, "params": params });
            if limits.search_max_nodes != d().search_max_nodes {
                c["search_max_nodes"] = json!(limits.search_max_nodes);
            }
            c.as_object_mut().unwrap().extend(answer.as_object().unwrap().clone());
            c
        }).collect::<Vec<_>>(),
        "refused_non_member": refused,
    })
}

#[tokio::test]
async fn search_matches_by_canonical_caseless_key_and_the_fixture_holds() {
    let (store, owner, _plan) = seeded(&fixture_repo(&corpus())).await;
    let me = owner.fingerprint();
    let d = KbQueryLimits::default;
    let q = |query: &str| json!({ "kb_id": KB, "query": query });
    let cases = run_cases(&store, &me).await;
    // The decomposed page is stored decomposed, or its case tests nothing.
    let stored = super::apply_tests::get(&store, &owner, NFD).await;
    assert!(
        stored["body"].as_str().unwrap().contains("a\u{301}"),
        "{stored}"
    );

    assert_rules(&cases);
    let at = |i: usize| &cases[i].3;

    // The same search answers the same, request after request.
    for _ in 0..5 {
        assert_eq!(&search(&store, &me, q("árbol"), d()).await, at(0));
    }

    // A non-member learns nothing: a refusal naming no node of the KB.
    let stranger = Identity::generate("stranger").fingerprint();
    let refused = search(&store, &stranger, q("árbol"), d()).await;
    let text = refused.to_string();
    for id in [ACCENT, NFD, SHARP_S, PLAIN, LONG] {
        assert!(!text.contains(id), "{text}");
    }
    assert!(refused.get("error").is_some(), "{refused}");

    check_fixture(&fixture(&cases, &refused));
}

fn check_fixture(got: &Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../docs/verification/fixtures/kb-search/query_search.json");
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(got).unwrap() + "\n").unwrap();
    }
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        &fixture,
        got,
        "regenerate {} with MAE_BLESS_FIXTURES=1",
        path.display()
    );
}
