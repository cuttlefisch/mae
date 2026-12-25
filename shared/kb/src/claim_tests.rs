//! ADR-127 D1/D2: the claim hash and the state hash.
//!
//! - It is what an outside implementation computes from the ADR alone
//!   (`docs/verification/fixtures/claim-hash/vectors.json`, written by one).
//! - It never moves when the store re-derives a node from unchanged text:
//!   re-ingest, a stamped `:LINK-CHECKED:`, a CRDT round trip.
//! - Every field it covers moves it; nothing it leaves out does. The todo
//!   state and a kind's `:STATE:` property move the state hash only.

use super::*;
use crate::federation::{import_org_dir_to_store, IngestMode};
use crate::store::KbStore as _;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const VECTORS: &str = include_str!("../../../docs/verification/fixtures/claim-hash/vectors.json");

fn keys<const N: usize>(k: [&str; N]) -> ClaimSpec {
    ClaimSpec::claims(k)
}

type Fields = (
    String,
    String,
    String,
    Vec<String>,
    Vec<(String, String)>,
    ClaimSpec,
    Option<String>,
);

/// The fields of a vector's `input` object.
fn input_fields(i: &serde_json::Value) -> Fields {
    let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
    let strings = |k: &str| -> Vec<String> {
        i[k].as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap().to_string())
            .collect()
    };
    let props = i["properties"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    let mut claim = ClaimSpec::claims(strings("claim_keys"));
    if let Some(st) = i["state_key"].as_str() {
        claim = claim.with_state(st);
    }
    (
        s("title"),
        s("body"),
        s("continuation"),
        strings("tags"),
        props,
        claim,
        i["todo_state"].as_str().map(str::to_string),
    )
}

fn payload_of(i: &serde_json::Value) -> Vec<u8> {
    let (title, body, continuation, tags, props, claim, _) = input_fields(i);
    claim_payload(
        &title,
        tags.iter().map(String::as_str),
        props.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        &claim,
        &body,
        &continuation,
    )
}

/// ADR-127 D1/D1a: the vectors with a `source` pin how org text becomes the
/// hashed fields (comment lines, the store form of links, `:noexport:`), and
/// `claim_input_json` (the example's `--dump-inputs`) writes exactly the
/// input that hashes to the node's claim hash.
#[test]
fn org_sources_project_to_their_vectors_inputs_and_dump_back_to_the_same_hash() {
    let doc: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
    let mut sources = 0;
    for v in doc["vectors"].as_array().unwrap() {
        let Some(org) = v["source"]["org"].as_str() else {
            continue;
        };
        sources += 1;
        let name = v["name"].as_str().unwrap();
        let id = v["source"]["node"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("v.org"), org).unwrap();
        let store = ingest(dir.path());
        let node = store.get_node(id).unwrap().expect(name);
        let c = claim_hash_in(&store, id).unwrap();
        let dumped: serde_json::Value =
            serde_json::from_str(&crate::propagation::claim_input_json(&node, &c).to_string())
                .unwrap();
        assert_eq!(dumped, v["input"], "{name}: the hashed fields");
        assert_eq!(c.hash, v["claim_hash"], "{name}");
        assert_eq!(
            claim_hash_of_payload(&payload_of(&dumped)),
            c.hash,
            "{name}"
        );
        if let Some(kind) = v["kind"].as_str() {
            assert_eq!(node.kind_str(), kind, "{name}: kind");
        }
        // Every link vector says whether it gives an edge, so ADR-127 D1a's
        // edge table is data an outside implementation can check.
        let link_vector = name.starts_with("link-") || name.starts_with("noexport");
        assert_eq!(
            v["edge_to_t"].is_boolean(),
            link_vector,
            "{name}: edge_to_t"
        );
        if let Some(want) = v["edge_to_t"].as_bool() {
            store
                .insert_node(&Node::new("t", "t", crate::NodeKind::Note, "x"))
                .unwrap();
            let q =
                crate::propagation::ImpactQuery::new("t", "over references depth 1", None).unwrap();
            let reached = q.run(&store).unwrap().reached;
            assert_eq!(reached.iter().any(|(n, _)| n == id), want, "{name}: edge");
        }
    }
    assert!(sources > 0);
}

#[test]
fn claim_hash_matches_the_outside_reference_vectors() {
    let doc: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(doc["scheme"], CLAIM_SCHEME);
    let vectors = doc["vectors"].as_array().unwrap();
    assert!(
        vectors.len() >= 6,
        "ADR-127 D1 promises at least six vectors"
    );
    let mut seen = BTreeSet::new();
    for v in vectors {
        let name = v["name"].as_str().unwrap();
        let i = &v["input"];
        let (title, body, continuation, tags, props, claim, todo) = input_fields(i);
        let s = |k: &str| match k {
            "title" => title.clone(),
            "body" => body.clone(),
            _ => continuation.clone(),
        };
        let todo = todo.as_deref();
        let pairs = || props.iter().map(|(k, v)| (k.as_str(), v.as_str()));
        let payload = payload_of(i);
        assert_eq!(hex::encode(&payload), v["payload_hex"], "{name}: payload");
        let h = claim_hash_of_payload(&payload);
        assert_eq!(h, v["claim_hash"], "{name}: hash");
        let sp = state_payload(todo, pairs(), &claim);
        assert_eq!(
            hex::encode(&sp),
            v["state_payload_hex"],
            "{name}: state payload"
        );
        let sh = state_hash_of_payload(&sp);
        assert_eq!(sh, v["state_hash"], "{name}: state hash");
        // Through a `Node` too: the store's form (keys as written here).
        let mut node = Node::new("x", s("title"), crate::NodeKind::Note, s("body"));
        node.tags = tags.clone();
        node.todo_state = todo.map(str::to_string);
        node.properties = props.iter().cloned().collect::<HashMap<_, _>>();
        node.continuation = Some(s("continuation"));
        assert_eq!(claim_hash(&node, &claim).unwrap(), h, "{name}: via Node");
        assert_eq!(state_hash(&node, &claim), sh, "{name}: state via Node");
        seen.insert(h);
    }
    // The vectors pair equal inputs on purpose (normalisation, folding,
    // excluded properties) and distinct ones (NFC vs NFD, framing): pin both.
    let by_name: BTreeMap<&str, &str> = vectors
        .iter()
        .map(|v| {
            (
                v["name"].as_str().unwrap(),
                v["claim_hash"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        by_name["claim-properties"],
        by_name["excluded-properties-only"]
    );
    assert_eq!(by_name["continuation"], by_name["continuation-folded"]);
    assert_ne!(by_name["nfc"], by_name["nfd"]);
    assert_ne!(by_name["framing"], by_name["framing-shifted"]);
    assert_eq!(
        by_name["continuation-after-lf"],
        by_name["lone-cr-is-a-break"]
    );
    // Per kind: the same key is a claim where its kind says so.
    assert_ne!(
        by_name["claim-named-like-a-state"],
        by_name["state-property"]
    );
    // A status word moving (a task done, a question answered) moves the
    // state hash and never the claim hash.
    let state: BTreeMap<&str, &str> = vectors
        .iter()
        .map(|v| {
            (
                v["name"].as_str().unwrap(),
                v["state_hash"].as_str().unwrap(),
            )
        })
        .collect();
    for (a, b) in [
        ("tags-todo", "tags-done"),
        ("state-property", "state-property-moved"),
    ] {
        assert_eq!(by_name[a], by_name[b], "{a}/{b}: claim");
        assert_ne!(state[a], state[b], "{a}/{b}: state");
    }
}

#[test]
fn the_hash_is_the_prefix_and_128_bits_of_sha256() {
    use sha2::{Digest, Sha256};
    let p = b"anything";
    let h = claim_hash_of_payload(p);
    let full = hex::encode(Sha256::digest(p));
    assert_eq!(h, format!("c1:{}", &full[..32]));
    assert_eq!(h.len(), 3 + 32);
}

#[test]
fn a_node_whose_continuation_is_unknown_is_refused_not_hashed_as_empty() {
    let mut n = Node::new("h", "Heading", crate::NodeKind::Note, "body");
    n.continuation = None;
    assert_eq!(
        claim_hash(&n, &ClaimSpec::default()),
        Err(ClaimError::ContinuationUnknown("h".into()))
    );
}

// ------------------------------------------------------------ re-derivation

fn fixture(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/verification/fixtures/propagation")
        .join(dir)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// The fixture declares `STATUS` claim-bearing (`declaration.json`). Each
/// node as `claim state`, so a test pins both hashes.
fn hashes(store: &crate::CozoKbStore) -> BTreeMap<String, String> {
    let k = keys(["status"]);
    store
        .load_all()
        .unwrap()
        .into_iter()
        .map(|n| {
            let h = format!("{} {}", claim_hash(&n, &k).unwrap(), state_hash(&n, &k));
            (n.id, h)
        })
        .collect()
}

fn claim_of(m: &BTreeMap<String, String>, id: &str) -> String {
    m[id].split(' ').next().unwrap().to_string()
}

fn state_of(m: &BTreeMap<String, String>, id: &str) -> String {
    m[id].split(' ').nth(1).unwrap().to_string()
}

#[test]
fn a_todo_keyword_moves_the_state_hash_and_not_the_claim_hash() {
    // Through the real ingest: mae-org takes the keyword off the title.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixture("notes"), tmp.path());
    let store = ingest(tmp.path());
    let before = hashes(&store);
    let file = tmp.path().join("reference/fines.org");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace("* The fines table", "* TODO The fines table"),
    )
    .unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    let n = store.get_node("fines-table").unwrap().unwrap();
    assert_eq!(
        (n.title.as_str(), n.todo_state.as_deref()),
        ("The fines table", Some("TODO"))
    );
    let todo = hashes(&store);
    assert_eq!(
        claim_of(&todo, "fines-table"),
        claim_of(&before, "fines-table")
    );
    assert_ne!(
        state_of(&todo, "fines-table"),
        state_of(&before, "fines-table")
    );
    std::fs::write(
        &file,
        text.replace("* The fines table", "* DONE The fines table"),
    )
    .unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    let done = hashes(&store);
    assert_eq!(
        claim_of(&done, "fines-table"),
        claim_of(&before, "fines-table")
    );
    assert_ne!(
        state_of(&done, "fines-table"),
        state_of(&todo, "fines-table")
    );
}

fn ingest(dir: &Path) -> crate::CozoKbStore {
    let store = crate::CozoKbStore::open_mem().unwrap();
    import_org_dir_to_store(dir, &store, &IngestMode::Full).unwrap();
    store
}

#[test]
fn re_ingesting_unchanged_text_moves_no_claim_hash() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixture("notes"), tmp.path());
    let store = ingest(tmp.path());
    let first = hashes(&store);
    // Every file node and both heading nodes of fines.org are nodes.
    assert_eq!(
        first.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "decision-loan-period",
            "fines-exemptions",
            "fines-file",
            "fines-table",
            "history-of-the-library",
            "proc-lending-desk",
            "proc-overdue-notices"
        ]
    );
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    assert_eq!(hashes(&store), first, "a second Full ingest");
    assert_eq!(hashes(&ingest(tmp.path())), first, "a fresh store");
}

#[test]
fn stamping_link_checked_moves_no_claim_hash() {
    let before = hashes(&ingest(&fixture("notes")));
    let stamped = ingest(&fixture("notes-after-baseline"));
    // Not vacuous: the stamps are there, in a file node's drawer and in a
    // heading node's.
    for id in [
        "proc-lending-desk",
        "proc-overdue-notices",
        "fines-exemptions",
    ] {
        let n = stamped.get_node(id).unwrap().unwrap();
        assert!(
            n.properties.contains_key("link-checked"),
            "{id} carries its stamp: {:?}",
            n.properties
        );
    }
    assert_eq!(hashes(&stamped), before);
}

#[test]
fn a_volatile_property_in_the_fixture_moves_nothing_and_a_claim_does() {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixture("notes"), tmp.path());
    let store = ingest(tmp.path());
    let before = hashes(&store);
    let file = tmp.path().join("decisions/loan-period.org");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("2026-01-01", "2026-12-24")).unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    assert_eq!(hashes(&store), before, "last-accessed is not a claim");
    // A property the type does not declare is not one either, even when it is
    // no engine-written key.
    std::fs::write(
        &file,
        text.replace(":STATUS: decided", ":STATUS: decided\n:REVIEWER: the desk"),
    )
    .unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    let n = store.get_node("decision-loan-period").unwrap().unwrap();
    assert!(n.properties.contains_key("reviewer"), "{:?}", n.properties);
    assert_eq!(
        hashes(&store),
        before,
        "an undeclared property is not a claim"
    );
    std::fs::write(
        &file,
        text.replace(":STATUS: decided", ":STATUS: superseded"),
    )
    .unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    let after = hashes(&store);
    assert_ne!(
        after["decision-loan-period"],
        before["decision-loan-period"]
    );
    let others = |m: &BTreeMap<String, String>| {
        m.iter()
            .filter(|(k, _)| *k != "decision-loan-period")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(others(&after), others(&before), "only that node moved");
}

#[test]
fn a_heading_node_edit_moves_its_own_hash_not_its_file_nodes() {
    // ADR-127 D1: a node's claim is its own text; a nested node is its own node.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixture("notes"), tmp.path());
    let store = ingest(tmp.path());
    let before = hashes(&store);
    let file = tmp.path().join("reference/fines.org");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("One coin a day", "Two coins a day")).unwrap();
    import_org_dir_to_store(tmp.path(), &store, &IngestMode::Full).unwrap();
    let after = hashes(&store);
    assert_ne!(after["fines-table"], before["fines-table"]);
    assert_eq!(after["fines-file"], before["fines-file"]);
    assert_eq!(after["fines-exemptions"], before["fines-exemptions"]);
}

#[cfg(feature = "crdt")]
#[test]
fn a_crdt_round_trip_through_the_store_moves_no_claim_hash() {
    let store = ingest(&fixture("notes-after-baseline"));
    let before = hashes(&store);
    for id in before.keys() {
        let n = store.get_node(id).unwrap().unwrap();
        let doc = n.to_crdt_doc().unwrap();
        let m = Node::from_crdt_doc(&doc, crate::NodeKind::Note, crate::NodeSource::Federation);
        // The document carries no continuation: hashing it here is refused.
        assert!(matches!(
            claim_hash(&m, &keys(["status"])),
            Err(ClaimError::ContinuationUnknown(_))
        ));
        store.update_node(&m).unwrap();
    }
    assert_eq!(hashes(&store), before);
}

// ---------------------------------------------------------------- property

mod props {
    use super::*;
    use proptest::prelude::*;

    fn line() -> impl Strategy<Value = String> {
        "[a-zA-Z0-9 é,:\\t]{0,12}"
    }

    fn node() -> impl Strategy<Value = Node> {
        (
            "[A-Za-z][A-Za-z0-9 ]{0,10}",
            proptest::option::of("TODO|DONE|WAIT"),
            proptest::collection::vec("[a-z]{1,5}", 0..4),
            proptest::collection::vec(line(), 0..6),
            "[a-z0-9-]{1,8}",
        )
            .prop_map(|(title, todo, tags, lines, status)| {
                let mut n = Node::new("n", title, crate::NodeKind::Note, lines.join("\n"));
                n.todo_state = todo;
                n.tags = tags;
                n.properties.insert("status".into(), status);
                n.properties.insert("owner".into(), "desk".into());
                n.properties.insert("phase".into(), "open".into());
                n.continuation = Some(String::new());
                n
            })
    }

    /// `status` is a claim, `phase` the kind's state.
    fn spec() -> ClaimSpec {
        keys(["status", "phase"]).with_state("phase")
    }

    fn h(n: &Node) -> String {
        claim_hash(n, &spec()).unwrap()
    }

    fn s(n: &Node) -> String {
        state_hash(n, &spec())
    }

    proptest! {
        #[test]
        fn excluded_fields_never_move_it(n in node(), v in "[a-z0-9=: ]{1,20}") {
            let base = h(&n);
            for key in ["link-checked", "owner", "last-accessed", "hash", "id", "created"] {
                let mut m = n.clone();
                m.properties.insert(key.into(), v.clone());
                prop_assert_eq!(h(&m), base.clone(), "{}", key);
                let mut m = n.clone();
                m.properties.remove(key);
                prop_assert_eq!(h(&m), base.clone(), "removing {}", key);
            }
            let mut m = n.clone();
            m.priority = Some('A');
            m.aliases = vec!["other".into()];
            m.kind_written = Some("decision".into());
            m.source_version = Some(9);
            prop_assert_eq!(h(&m), base.clone(), "priority, aliases, kind, source");
            let mut m = n.clone();
            m.body = format!("\n{}  \n\n", m.body.replace('\n', "\r\n"));
            prop_assert_eq!(h(&m), base.clone(), "line ends and edge blanks");
            // The item's state: the todo state and the kind's :STATE:.
            let mut m = n.clone();
            m.todo_state = Some(format!("{}{v}", m.todo_state.clone().unwrap_or_default()));
            prop_assert_eq!(h(&m), base.clone(), "todo state");
            let mut m = n.clone();
            m.properties.insert("phase".into(), format!("{v}-moved"));
            prop_assert_eq!(h(&m), base, "state property");
        }

        #[test]
        fn the_state_hash_moves_with_the_state_and_nothing_else(n in node(), x in "[a-z]{1,6}") {
            let base = s(&n);
            let mut m = n.clone();
            m.todo_state = Some(format!("{}{x}", m.todo_state.clone().unwrap_or_default()));
            prop_assert_ne!(s(&m), base.clone(), "todo state");
            let mut m = n.clone();
            m.properties.insert("phase".into(), format!("{x}-moved"));
            prop_assert_ne!(s(&m), base.clone(), "state property");
            let mut m = n.clone();
            m.title = format!("{} {x}", m.title);
            m.body = format!("{}\n{x}", m.body);
            m.tags.push(format!("t{x}"));
            m.properties.insert("status".into(), format!("{x}-changed"));
            m.properties.insert("link-checked".into(), format!("a=c1:{x}"));
            prop_assert_eq!(s(&m), base, "content and stamps leave the state hash alone");
        }

        #[test]
        fn every_included_field_moves_it(n in node(), x in "[a-z]{1,6}") {
            let base = h(&n);
            let mut m = n.clone();
            m.title = format!("{} {x}", m.title);
            prop_assert_ne!(h(&m), base.clone(), "title");
            let mut m = n.clone();
            m.body = format!("{}\n{x}", m.body);
            prop_assert_ne!(h(&m), base.clone(), "body");
            let mut m = n.clone();
            m.continuation = Some(format!("{x}\n"));
            prop_assert_ne!(h(&m), base.clone(), "continuation");
            let mut m = n.clone();
            m.tags.push(format!("t{x}"));
            prop_assert_ne!(h(&m), base.clone(), "tags");
            let mut m = n.clone();
            m.properties.insert("status".into(), format!("{x}-changed"));
            prop_assert_ne!(h(&m), base.clone(), "claim property changed");
            let mut m = n.clone();
            m.properties.remove("status");
            prop_assert_ne!(h(&m), base, "claim property removed");
        }
    }
}

// ------------------------------------------------------- keys from types

/// A type in a map (ADR-121 D16 requires one): a kind that includes another,
/// and a kind with a `:STATE:`.
const TYPE_NOTE: &str = ":PROPERTIES:\n:ID: type:library\n:KIND: kb-type\n:TYPE_VERSION: 1\n\
:MAP: in\n:MAP_FACET: layer\n:END:\n#+title: Library\n\n\
* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:FACET: ordered\n:END:\n\
** Desk\n:PROPERTIES:\n:ID: layer:desk\n:ORDER: 1\n:END:\n\n\
* Kind decision\n:PROPERTIES:\n:DECL: kind\n:NAME: decision\n:INCLUDES: dated\n:END:\n\
| property | required | value | claim |\n|----------+----------+-------+-------|\n\
| STATUS | yes | string | yes |\n| owner | no | string | |\n\n\
* Kind dated\n:PROPERTIES:\n:DECL: kind\n:NAME: dated\n:END:\n\
| property | required | value | claim |\n|----------+----------+-------+-------|\n\
| effective | no | date | yes |\n\n\
* Kind question\n:PROPERTIES:\n:DECL: kind\n:NAME: question\n:INCLUDES: dated\n:STATE: answer-status\n:END:\n\
| property | required | value | claim |\n|----------+----------+-------+-------|\n\
| topic | no | string | yes |\n| answer-status | no | string | |\n\n\
* Kind ticket\n:PROPERTIES:\n:DECL: kind\n:NAME: ticket\n:END:\n\
| property | required | value | claim |\n|----------+----------+-------+-------|\n\
| answer-status | no | string | yes |\n";

#[test]
fn a_kind_s_spec_comes_from_its_schema_what_it_includes_and_its_state() {
    let r = mae_kbtypes::read(TYPE_NOTE);
    assert_eq!(r.errors, Vec::new());
    let one = std::slice::from_ref(&r);
    assert_eq!(
        claim_spec(one, "Decision").unwrap(),
        keys(["effective", "status"])
    );
    assert_eq!(claim_spec(one, "dated").unwrap(), keys(["effective"]));
    assert_eq!(
        claim_spec(one, "question").unwrap(),
        keys(["effective", "topic"]).with_state("answer-status")
    );
    // The rule is per kind: `answer-status` is question's state and ticket's claim.
    assert_eq!(claim_spec(one, "ticket").unwrap(), keys(["answer-status"]));
    assert_eq!(claim_spec(one, "procedure").unwrap(), ClaimSpec::default());
    assert_eq!(claim_spec(&[], "decision").unwrap(), ClaimSpec::default());
}

#[test]
fn a_kb_whose_types_do_not_compose_gives_no_claim_hash() {
    let broken = TYPE_NOTE.replace(
        "| STATUS | yes | string | yes |",
        "| STATUS | yes | string | maybe |",
    );
    let r = mae_kbtypes::read(&broken);
    assert!(matches!(
        claim_spec(&[r], "decision"),
        Err(ClaimError::TypeRefused { .. })
    ));
}

#[test]
fn claim_hash_in_reads_the_kind_s_spec_from_the_store_s_type_notes() {
    let store = crate::CozoKbStore::open_mem().unwrap();
    for n in crate::org_ingest::parse_nodes(TYPE_NOTE) {
        store.insert_node(&n).unwrap();
    }
    let mut d = Node::new("d", "Loan period", crate::NodeKind::Note, "21 days.");
    d.set_kind_written("decision");
    d.properties.insert("status".into(), "decided".into());
    d.properties.insert("owner".into(), "desk".into());
    store.insert_node(&d).unwrap();
    let c = claim_hash_in(&store, "d").unwrap();
    assert_eq!(c.kind, "decision");
    assert_eq!(c.claim_keys, ["effective", "status"]);
    assert_eq!(c.state_key, None);
    let spec = keys(["status", "effective"]);
    let stored = store.get_node("d").unwrap().unwrap();
    assert_eq!(c.hash, claim_hash(&stored, &spec).unwrap());
    assert_eq!(c.state_hash, state_hash(&stored, &spec));
    // The undeclared `owner` does not count; the declared `status` does.
    d.properties.insert("owner".into(), "another desk".into());
    store.update_node(&d).unwrap();
    assert_eq!(claim_hash_in(&store, "d").unwrap().hash, c.hash);
    d.properties.insert("status".into(), "superseded".into());
    store.update_node(&d).unwrap();
    assert_ne!(claim_hash_in(&store, "d").unwrap().hash, c.hash);
    assert_eq!(
        claim_hash_in(&store, "nope"),
        Err(ClaimError::NotFound("nope".into()))
    );
}

#[test]
fn a_question_answered_moves_its_state_hash_only() {
    let store = crate::CozoKbStore::open_mem().unwrap();
    for n in crate::org_ingest::parse_nodes(TYPE_NOTE) {
        store.insert_node(&n).unwrap();
    }
    let mut q = Node::new(
        "q",
        "Is one renewal enough?",
        crate::NodeKind::Note,
        "Asked at the desk.",
    );
    q.set_kind_written("question");
    q.properties.insert("answer-status".into(), "asked".into());
    q.properties.insert("topic".into(), "renewals".into());
    store.insert_node(&q).unwrap();
    let before = claim_hash_in(&store, "q").unwrap();
    assert_eq!(before.state_key.as_deref(), Some("answer-status"));
    q.properties
        .insert("answer-status".into(), "answered".into());
    store.update_node(&q).unwrap();
    let answered = claim_hash_in(&store, "q").unwrap();
    assert_eq!(answered.hash, before.hash);
    assert_ne!(answered.state_hash, before.state_hash);
    q.todo_state = Some("DONE".into());
    store.update_node(&q).unwrap();
    let done = claim_hash_in(&store, "q").unwrap();
    assert_eq!(done.hash, before.hash);
    assert_ne!(done.state_hash, answered.state_hash);
    q.body = "Asked at the desk; one renewal is enough.".into();
    store.update_node(&q).unwrap();
    assert_ne!(claim_hash_in(&store, "q").unwrap().hash, before.hash);
}

#[test]
fn the_closest_state_declaration_wins_along_includes() {
    let kind = |name: &str, extra: &str| {
        format!("* Kind {name}\n:PROPERTIES:\n:DECL: kind\n:NAME: {name}\n{extra}:END:\n\n")
    };
    let head = &TYPE_NOTE[..TYPE_NOTE.find("* Kind decision").unwrap()];
    let note = [
        head.to_string(),
        kind("task", ":INCLUDES: tracked\n"),
        kind("tracked", ":INCLUDES: dated\n:STATE: progress\n"),
        kind("dated", ":STATE: age\n"),
        kind("mixed", ":INCLUDES: tracked dated\n"),
        kind("loop-a", ":INCLUDES: loop-b\n"),
        kind("loop-b", ":INCLUDES: loop-a\n:STATE: progress\n"),
    ]
    .concat();
    let r = mae_kbtypes::read(&note);
    let one = std::slice::from_ref(&r);
    let state = |k: &str| claim_spec(one, k).map(|s| s.state_key);
    assert_eq!(state("task").unwrap().as_deref(), Some("progress"));
    assert_eq!(state("tracked").unwrap().as_deref(), Some("progress"));
    assert_eq!(state("dated").unwrap().as_deref(), Some("age"));
    // `dated` is also included directly here, so its state is as close.
    assert_eq!(
        state("mixed"),
        Err(ClaimError::AmbiguousState("mixed".into()))
    );
    assert_eq!(state("loop-a").unwrap().as_deref(), Some("progress"));
}

/// ADR-127 D1 with ADR-112 D2: a `:noexport:` subtree is the enclosing node's
/// text, so it is hashed (and searched), but its links are no edges and are
/// stored as written.
#[test]
fn a_noexport_subtree_is_text_that_is_hashed_and_carries_no_edge() {
    let dir = tempfile::tempdir().unwrap();
    let write = |evidence: &str| {
        std::fs::write(
            dir.path().join("a.org"),
            format!(
                ":PROPERTIES:\n:ID: a\n:END:\n#+title: A\n\nSee [[id:b]].\n\
                 * Evidence :noexport:\n- {evidence}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("c.org"),
            ":PROPERTIES:\n:ID: b\n:END:\n#+title: B\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("d.org"),
            ":PROPERTIES:\n:ID: c\n:END:\n#+title: C\n",
        )
        .unwrap();
        ingest(dir.path())
    };
    let s = write("rests on [[id:c]]");
    let a = s.get_node("a").unwrap().unwrap();
    assert_eq!(
        a.body,
        "See [[b]].\n* Evidence :noexport:\n- rests on [[id:c]]\n"
    );
    let edges_into = |id: &str| {
        let q = crate::propagation::ImpactQuery::new(id, "over references depth 1", None).unwrap();
        q.run(&s).unwrap().reached.len()
    };
    assert_eq!(edges_into("b"), 1);
    assert_eq!(
        edges_into("c"),
        0,
        "ADR-112 D2: no edge from a noexport subtree"
    );
    let before = claim_hash_in(&s, "a").unwrap().hash;
    let s = write("rests on [[id:c]], and says more");
    assert_ne!(claim_hash_in(&s, "a").unwrap().hash, before);
}
