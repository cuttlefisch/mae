//! Every path that writes a document's state reaches the store's private-note
//! refusal: counted from the source, not from a list of callers.
//!
//! The choke point, from the bottom:
//! 1. Two SQL statements write a document's bytes: the WAL insert and the
//!    snapshot insert. No other statement in the daemon's sources does.
//! 2. `wal_append` is called only by `DocStore::apply_locked` and
//!    `DocStore::replace_doc`, and `storage.compact` only by
//!    `DocStore::compact_doc`, which stores the document already in memory.
//! 3. Both writers call `refuse_private_edit` before they append, and
//!    `apply_locked` calls `refuse_held_into_private` too.
//! 4. A document in memory is changed only by `apply_in_memory` (called by
//!    `apply_locked` alone), the replay of its own WAL on load, and
//!    `replace_doc`. Every other `apply_update` in the store's modules is on
//!    a scratch copy, named here with its function.
//!
//! So every writer (a handler, the owner's re-share, a mesh apply, a
//! rollback, a relay, the held-back queue, a seed) goes through one of the
//! two writers; a new path that writes any other way fails here.

use std::path::{Path, PathBuf};

/// The daemon's non-test sources, with their inline test modules cut off.
/// Only an inline `mod tests {` is cut: a `mod tests;` declaration sits near
/// the top of `main.rs` and several `mod.rs` files, and cutting there hid
/// everything after it.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "tests" {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") && !name.contains("test") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let text = match text.find("#[cfg(test)]\nmod tests {") {
                Some(i) => text[..i].to_string(),
                None => text,
            };
            let rel = p.strip_prefix(&root).unwrap().to_string_lossy().to_string();
            (rel, text)
        })
        .collect()
}

/// The function each line of `text` is in (the nearest `fn` above it).
fn enclosing(text: &str) -> Vec<String> {
    let mut current = String::new();
    text.lines()
        .map(|line| {
            let t = line.trim_start();
            let t = t.strip_prefix("pub(super) ").unwrap_or(t);
            let t = t.strip_prefix("pub(crate) ").unwrap_or(t);
            let t = t.strip_prefix("pub ").unwrap_or(t);
            let t = t.strip_prefix("async ").unwrap_or(t);
            if let Some(rest) = t.strip_prefix("fn ") {
                current = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
            }
            current.clone()
        })
        .collect()
}

/// Every `(file, function)` holding `needle`, once each, outside comments.
fn sites(needle: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (file, text) in sources() {
        let fns = enclosing(&text);
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            if code.contains(needle) {
                let site = (file.clone(), fns[i].clone());
                if !out.contains(&site) {
                    out.push(site);
                }
            }
        }
    }
    out
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(f, n)| (f.to_string(), n.to_string()))
        .collect()
}

#[test]
fn only_two_statements_write_a_documents_bytes() {
    let mut found = Vec::new();
    for needle in [
        "INTO wal ",
        "INTO wal(",
        "INTO snapshots",
        "UPDATE wal",
        "UPDATE snapshots",
    ] {
        found.extend(sites(needle));
    }
    found.sort();
    found.dedup();
    assert_eq!(
        found,
        pairs(&[
            ("storage.rs", "compact"),
            ("storage_editor_record.rs", "insert_wal_row")
        ]),
    );
}

#[test]
fn only_the_two_writers_append_and_only_compaction_snapshots() {
    let mut appends = sites(".wal_append(");
    appends.sort();
    assert_eq!(
        appends,
        pairs(&[
            ("doc_store.rs", "apply_locked"),
            ("doc_store.rs", "replace_doc")
        ]),
    );
    assert_eq!(
        sites("storage.compact("),
        pairs(&[("doc_store.rs", "compact_doc")])
    );
}

/// Each writer refuses a private note's write before it appends.
#[test]
fn each_writer_refuses_before_it_appends() {
    let text = &sources()
        .into_iter()
        .find(|(f, _)| f == "doc_store.rs")
        .unwrap()
        .1;
    // The writer's code, its comments taken out: a guard named in a comment
    // is not a call.
    let body = |name: &str| {
        let start = text.find(&format!("async fn {name}(")).unwrap();
        let end = start + text[start..].find("\n    }\n").unwrap();
        text[start..end]
            .lines()
            .map(|l| l.split("//").next().unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (writer, guards) in [
        (
            "apply_locked",
            &["refuse_private_edit(", "refuse_held_into_private("][..],
        ),
        ("replace_doc", &["refuse_private_edit("][..]),
    ] {
        let b = body(writer);
        let append = b
            .find(".wal_append(")
            .unwrap_or_else(|| panic!("{writer} appends"));
        for g in guards {
            let at = b.find(g).unwrap_or_else(|| panic!("{writer} calls {g}"));
            assert!(at < append, "{writer}: {g} before the append");
        }
    }
}

/// A document in memory changes only through the writers or its own replay;
/// every other `apply_update` in the store is on a scratch copy.
#[test]
fn a_document_in_memory_changes_only_through_the_writers() {
    let store = |f: &str| f.starts_with("doc_store");
    let mut applies: Vec<_> = sites(".apply_update(")
        .into_iter()
        .filter(|(f, _)| store(f))
        .collect();
    applies.sort();
    assert_eq!(
        applies,
        pairs(&[
            // The update, in memory, under the document's lock.
            ("doc_store.rs", "apply_in_memory"),
            // A document rebuilt from its own snapshot and WAL.
            ("doc_store.rs", "load_from_storage"),
            // The replacement, and its probe.
            ("doc_store.rs", "replace_doc"),
            // A fresh `TextSync::empty_relay()` holding the document as it
            // was before a replace, for a guard to compare against.
            ("doc_store_bin.rs", "replacing_bin_change"),
            ("doc_store_delete_guard.rs", "refuse_replacing_removal"),
            ("doc_store_node_list_guard.rs", "refuse_replacing_list"),
        ]),
    );
    assert_eq!(
        sites("apply_in_memory("),
        pairs(&[
            ("doc_store.rs", "apply_in_memory"),
            ("doc_store.rs", "apply_locked")
        ])
    );
}

/// Every place the daemon opens a connection out, with what it may carry.
/// A new client, socket dial or HTTP call turns this red until it is
/// classed here, and the one that carries node content is held to the
/// private-note filter.
#[test]
fn every_outbound_sender_is_classed() {
    let mut found = Vec::new();
    for needle in [
        "reqwest::",
        "UnixStream::connect(",
        "TcpStream::connect(",
        "MAE_ALPN",
        "Endpoint::",
        "ureq::",
        "hyper::client",
    ] {
        found.extend(sites(needle));
    }
    found.sort();
    found.dedup();
    let classed: &[(&str, &str, &str)] = &[
        // Node content, to the configured embedding service: only what
        // `without_private` keeps (checked below).
        ("enrichment.rs", "embed", "content"),
        ("enrichment.rs", "new", "content"),
        // The IdP's signing keys, fetched: no KB content.
        ("oauth.rs", "from", "keys"),
        ("oauth.rs", "get", "keys"),
        ("oauth.rs", "new", "keys"),
        // The mesh: the same collab dispatcher and dialer gates as any peer.
        ("dialer.rs", "", "mesh"),
        ("dialer.rs", "connect_verify_anchor", "mesh"),
        ("p2p.rs", "", "mesh"),
        ("p2p.rs", "bind_endpoint", "mesh"),
        // A probe or request to the daemon's own local sockets.
        ("backup/install.rs", "run_install", "local"),
        ("main.rs", "main", "local"),
        ("operator_socket.rs", "bind", "local"),
        ("operator_socket.rs", "request_waiting", "local"),
        ("seed_apply_cli.rs", "open_exclusive", "local"),
    ];
    let mut want: Vec<(String, String)> = classed
        .iter()
        .map(|(f, n, _)| (f.to_string(), n.to_string()))
        .collect();
    want.sort();
    assert_eq!(found, want, "a new outbound sender: class it here");

    // The content sender sends only what the private filter keeps.
    let text = &sources()
        .into_iter()
        .find(|(f, _)| f == "enrichment.rs")
        .unwrap()
        .1;
    let sweep = &text[text.find("pub async fn run_enrichment_sweep(").unwrap()..];
    let filter = sweep.find("without_private(").expect("the sweep filters");
    let send = sweep.find("backend.embed(").expect("the sweep sends");
    assert!(filter < send, "the filter runs before the send");
    assert_eq!(text.matches("backend.embed(").count(), 1, "one send");

    // No library brings its own client: mae-kb's HTTP feature stays off.
    let manifest = include_str!("../Cargo.toml");
    let kb_dep = manifest.lines().find(|l| l.starts_with("mae-kb ")).unwrap();
    assert!(!kb_dep.contains("remote-hub"), "{kb_dep}");
    for client in ["ureq", "isahc", "surf", "attohttpc", "curl", "lettre"] {
        assert!(
            !manifest
                .lines()
                .any(|l| l.starts_with(&format!("{client} "))),
            "{client}: a new client library"
        );
    }
}
