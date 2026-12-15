//! The upgrade check: what a user's KB store goes through when a new build
//! first starts on it, and when files under the KB are then deleted, judged on
//! a synthetic KB shaped like real ones. One rule decides: no id that a file
//! in the KB declares may be missing from the store.
//!
//! - [`fixture`] writes the KB: notes; copies of them that share their ids
//!   under hidden directories (agent worktrees) and under a gitignored
//!   `scratch/`; ids only copies declare; private notes; nesting; links.
//! - [`seed`] imports it as the base build would, and checks that the store has
//!   the shape that matters: ids that notes declare, recorded against copies.
//! - [`check`] runs the head build's first pass ([`pass_mode`]`(true)`), applies
//!   an [`Event`], runs a later pass (`pass_mode(false)`), and counts.
//!
//! The passes are the daemon's watcher (`Full` first in a process, then `Sync`)
//! and the editor's adoption of a KB registered at runtime (`Full`). An
//! editor's startup loads a registered KB's store and runs no pass.
//!
//! Declared ids are read with the ingest's own listing ([`org_listing`]) and
//! parser, so a scope change is judged by the head build's rules.
//!
//! @ai-caution: [kb-truth] The check exercises what goes through `pass_mode`
//! and `import_org_dir_to_store`. A startup or watcher path that picks its own
//! mode, or removes nodes some other way (the editor watcher's
//! `OrgChange::Removed`, #1277), is not covered by it.
//!
//! Written after a KB scope change merged whose first start deleted most of a
//! real KB's nodes: the measurement taken before merging ran at a moved path,
//! so the code path that lost them never ran. Hence `fast_path_ran`.

use crate::federation::{
    import_org_dir_to_store, org_listing, pass_mode, ImportReport, IngestMode,
};
use crate::store::KbStore as _;
use std::collections::HashSet;
use std::path::Path;

/// The file event between the head build's first pass and its next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// An agent's worktrees under the KB are cleaned up.
    DeleteHidden,
    /// A gitignored scratch export is removed.
    DeleteScratch,
}

impl Event {
    pub const ALL: [Event; 3] = [Event::None, Event::DeleteHidden, Event::DeleteScratch];

    pub fn name(self) -> &'static str {
        match self {
            Event::None => "none",
            Event::DeleteHidden => "delete-hidden",
            Event::DeleteScratch => "delete-scratch",
        }
    }
}

impl std::str::FromStr for Event {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Event::ALL
            .into_iter()
            .find(|e| e.name() == s)
            .ok_or_else(|| format!("unknown event {s:?}"))
    }
}

/// Notes in the fixture; the copies and extra ids scale from it.
pub const NOTES: usize = 60;
const HIDDEN: &str = ".agent-worktrees";
const SCRATCH: &str = "scratch";

fn org(id: &str, title: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\n\n{body}\n")
}

fn note_rel(i: usize) -> String {
    let depth: Vec<String> = (0..i % 4).map(|d| format!("d{d}")).collect();
    let mut p = format!("notes/area-{}", i % 6);
    for d in depth {
        p.push('/');
        p.push_str(&d);
    }
    format!("{p}/note-{i:04}.org")
}

fn note_text(i: usize, draft: bool) -> String {
    let id = format!("fx-{i:04}");
    let next = format!("fx-{:04}", (i + 1) % NOTES);
    let body = if draft {
        "A draft of this note."
    } else {
        "Text of this note."
    };
    let mut text = org(
        &id,
        &format!("Note {i}"),
        &format!("{body} See [[id:{next}]]."),
    );
    if i.is_multiple_of(5) {
        text.push_str(&format!(
            "\n* A section\n:PROPERTIES:\n:ID: {id}-h\n:END:\nSection text.\n"
        ));
    }
    text
}

fn write(root: &Path, rel: &str, text: &str) -> std::io::Result<()> {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("a file path"))?;
    std::fs::write(p, text)
}

/// Writes the fixture KB into `root`, which must be empty or absent. Content
/// is invented; the shape follows real KBs: copies that share their notes' ids
/// (some edited), ids that only copies declare, ignore files, nesting.
pub fn fixture(root: &Path) -> std::io::Result<()> {
    for i in 0..NOTES {
        write(root, &note_rel(i), &note_text(i, false))?;
        if !i.is_multiple_of(3) {
            let copy = format!("{HIDDEN}/w{}/{}", i % 2, note_rel(i));
            write(root, &copy, &note_text(i, i.is_multiple_of(7)))?;
        }
        if i.is_multiple_of(4) {
            write(
                root,
                &format!("{SCRATCH}/export-1/{}", note_rel(i)),
                &note_text(i, false),
            )?;
        }
    }
    for j in 0..10 {
        let id = format!("fx-wip-{j}");
        write(
            root,
            &format!("{HIDDEN}/w0/notes/wip-{j}.org"),
            &org(&id, "Work in progress", "x"),
        )?;
        let id = format!("fx-scratch-{j}");
        write(
            root,
            &format!("{SCRATCH}/only-{j}.org"),
            &org(&id, "Scratch only", "y"),
        )?;
    }
    for j in 0..8 {
        let id = format!("fx-private-{j}");
        write(
            root,
            &format!("notes/private/p-{j}.private.org"),
            &org(&id, "Private", "z"),
        )?;
    }
    write(root, ".gitignore", &format!("{SCRATCH}/\n*.private.org\n"))?;
    write(root, ".maeignore", "!*.private.org\n")
}

/// The ids the fixture's notes declare. Every one must survive every event.
///
/// The head build's own listing cannot judge a scope change that wrongly drops
/// a directory, because "declared" shrinks with it. This list is fixed; a
/// change that means to drop some of these ids changes it, in the diff a
/// reviewer reads.
pub fn must_survive() -> HashSet<String> {
    let mut ids = HashSet::new();
    for i in 0..NOTES {
        ids.insert(format!("fx-{i:04}"));
        if i.is_multiple_of(5) {
            ids.insert(format!("fx-{i:04}-h"));
        }
    }
    ids.extend((0..8).map(|j| format!("fx-private-{j}")));
    ids
}

fn is_copy(path: &str) -> bool {
    path.contains(&format!("/{HIDDEN}/")) || path.contains(&format!("/{SCRATCH}/"))
}

/// Every id a file the ingest lists under `root` declares.
pub fn declared(root: &Path) -> HashSet<String> {
    org_listing(root)
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .flat_map(|t| crate::org_ingest::parse_nodes(&t).into_iter().map(|n| n.id))
        .collect()
}

fn stored(store: &crate::CozoKbStore) -> Result<HashSet<String>, String> {
    Ok(store
        .load_all()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|n| n.id)
        .collect())
}

/// Declared ids absent from the store, sorted.
pub fn missing(root: &Path, store: &crate::CozoKbStore) -> Result<Vec<String>, String> {
    let have = stored(store)?;
    let mut out: Vec<String> = declared(root)
        .into_iter()
        .filter(|i| !have.contains(i))
        .collect();
    out.sort();
    Ok(out)
}

#[derive(Debug, serde::Serialize)]
pub struct SeedReport {
    pub nodes: usize,
    /// Ids a note declares whose record is held by a copy: the shape that a
    /// copy's deletion or exclusion must not turn into a lost node.
    pub note_ids_recorded_on_copies: usize,
}

/// Puts the store in the state a `Full` pass leaves when its walk reaches a
/// note's copies before the note: each id a note shares with a copy is
/// recorded against the copy, not the note. Returns how many ids notes declare
/// are then recorded only on copies.
///
/// Which file a walk reaches first is readdir order (a hash on ext4, creation
/// order on tmpfs, sorted on APFS), so a store left to it has this shape on
/// one machine and not on the next, and a check over a store without it is
/// vacuous. No node changes, which is asserted.
///
/// @ai-caution: [kb-truth] `seed` runs this with the BASE build, so it uses only
/// `KbStore::list_source_files`, `get_source_file_node_ids` and
/// `record_source_file`. Changing one of those changes the upgrade check too.
pub fn record_on_copies(
    root: &Path,
    store: &crate::CozoKbStore,
    prefer: Option<&str>,
) -> Result<usize, String> {
    let err = |e: crate::store::KbStoreError| e.to_string();
    let before = stored(store)?;
    let mut copy_of: std::collections::BTreeMap<String, String> = Default::default();
    let mut notes_declare = HashSet::new();
    let mut listing = org_listing(root);
    listing.sort();
    let preferred = |k: &str| prefer.is_some_and(|d| k.contains(&format!("/{d}/")));
    for p in listing {
        let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        let key = p.to_string_lossy().into_owned();
        for n in crate::org_ingest::parse_nodes(&text) {
            if is_copy(&key) {
                // The first copy in path order, unless a copy under the
                // directory the event deletes declares it too.
                let held = copy_of.entry(n.id).or_insert_with(|| key.clone());
                if preferred(&key) && !preferred(held) {
                    *held = key.clone();
                }
            } else {
                notes_declare.insert(n.id);
            }
        }
    }
    let meta: std::collections::HashMap<String, (String, i64)> = store
        .list_source_files()
        .map_err(err)?
        .into_iter()
        .map(|(p, h, m)| (p, (h, m)))
        .collect();
    for (note, (hash, mtime)) in meta.iter().filter(|(p, _)| !is_copy(p)) {
        let ids = store.get_source_file_node_ids(note).map_err(err)?;
        let (to_copies, kept): (Vec<String>, Vec<String>) =
            ids.into_iter().partition(|i| copy_of.contains_key(i));
        for id in &to_copies {
            let copy = &copy_of[id];
            let (ch, cm) = meta.get(copy).ok_or(format!("untracked copy {copy}"))?;
            let mut held = store.get_source_file_node_ids(copy).map_err(err)?;
            if !held.contains(id) {
                held.push(id.clone());
                store
                    .record_source_file(copy, ch, *cm, &held)
                    .map_err(err)?;
            }
        }
        if !to_copies.is_empty() {
            store
                .record_source_file(note, hash, *mtime, &kept)
                .map_err(err)?;
        }
    }
    if stored(store)? != before {
        return Err("moving records changed the store's nodes".into());
    }
    let mut on_copies = HashSet::new();
    for (path, _) in meta.iter().filter(|(p, _)| is_copy(p)) {
        on_copies.extend(store.get_source_file_node_ids(path).map_err(err)?);
    }
    Ok(notes_declare.intersection(&on_copies).count())
}

/// Imports the fixture as an existing user store (`Full`) in the worst shape a
/// base build can leave ([`record_on_copies`]). Refuses a store without it.
pub fn seed(root: &Path, store: &crate::CozoKbStore) -> Result<SeedReport, String> {
    import_org_dir_to_store(root, store, &IngestMode::Full).map_err(|e| e.to_string())?;
    let report = SeedReport {
        note_ids_recorded_on_copies: record_on_copies(root, store, None)?,
        nodes: stored(store)?.len(),
    };
    if report.note_ids_recorded_on_copies == 0 {
        return Err(format!(
            "the seeded store lacks the fixture's shape: {report:?}"
        ));
    }
    Ok(report)
}

fn apply(root: &Path, event: Event) -> std::io::Result<()> {
    match event {
        Event::None => Ok(()),
        Event::DeleteHidden => std::fs::remove_dir_all(root.join(HIDDEN)),
        Event::DeleteScratch => std::fs::remove_dir_all(root.join(SCRATCH)),
    }
}

#[derive(Debug, serde::Serialize)]
pub struct PassCounts {
    pub mode: String,
    pub removed: usize,
    pub unchanged: usize,
    pub errors: usize,
    pub declared: usize,
    pub stored: usize,
    pub missing: usize,
    /// The first missing ids, for a reader of a failure.
    pub missing_sample: Vec<String>,
    /// [`must_survive`] ids absent from the store, whatever the listing says.
    pub lost_notes: usize,
    /// Stored nodes whose text no listed file declaring their id has: a
    /// survivor holding a deleted copy's text.
    pub stale_content: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct CheckReport {
    pub event: &'static str,
    pub first: PassCounts,
    /// Ids notes declare that were recorded only on copies when the event came.
    pub shape_before_event: usize,
    pub after_event: PassCounts,
    /// A `Sync` pass that parsed every file never reached the code that lost
    /// nodes on 12-15, so its "nothing missing" would be vacuous.
    pub fast_path_ran: bool,
    pub ok: bool,
}

/// Stored nodes of declared ids whose body is no listed file's body for them.
pub fn stale_content(root: &Path, store: &crate::CozoKbStore) -> Result<usize, String> {
    let mut bodies: std::collections::HashMap<String, HashSet<String>> = Default::default();
    for p in org_listing(root) {
        if let Ok(text) = std::fs::read_to_string(&p) {
            for n in crate::org_ingest::parse_nodes(&text) {
                bodies.entry(n.id).or_default().insert(n.body);
            }
        }
    }
    let nodes = store.load_all().map_err(|e| e.to_string())?;
    Ok(nodes
        .iter()
        .filter(|n| bodies.get(&n.id).is_some_and(|b| !b.contains(&n.body)))
        .count())
}

fn pass(root: &Path, store: &crate::CozoKbStore, mode: IngestMode) -> Result<PassCounts, String> {
    let (_, r): (_, ImportReport) =
        import_org_dir_to_store(root, store, &mode).map_err(|e| e.to_string())?;
    let (declared, have) = (declared(root), stored(store)?);
    let lost_notes = must_survive().difference(&have).count();
    let stale_content = stale_content(root, store)?;
    let mut missing: Vec<String> = declared
        .iter()
        .filter(|i| !have.contains(*i))
        .cloned()
        .collect();
    missing.sort();
    Ok(PassCounts {
        mode: format!("{mode:?}"),
        removed: r.nodes_removed,
        unchanged: r.nodes_unchanged,
        errors: r.errors.len(),
        declared: declared.len(),
        stored: have.len(),
        missing: missing.len(),
        missing_sample: missing.into_iter().take(5).collect(),
        lost_notes,
        stale_content,
    })
}

/// Whether two passes pass: nothing declared missing and no fixture note lost
/// after either, no survivor with a deleted copy's text, no errors, and the
/// fast path reached. Each condition is one way a check went wrong.
pub fn verdict(first: &PassCounts, after_event: &PassCounts, fast_path_ran: bool) -> bool {
    [first, after_event]
        .iter()
        .all(|p| p.missing == 0 && p.errors == 0 && p.lost_notes == 0 && p.stale_content == 0)
        && fast_path_ran
}

/// The head build's first start on a seeded store, then `event`, then its next
/// pass. `ok` when nothing declared is missing after either pass, no pass
/// reported an error, and a `Sync` after the event took the fast path.
pub fn check(root: &Path, store: &crate::CozoKbStore, event: Event) -> Result<CheckReport, String> {
    let first = pass(root, store, pass_mode(true))?;
    // The head's first pass re-recorded ids in readdir order; the event meets
    // the worst shape the last pass could have left, never a lucky one.
    let prefer = match event {
        Event::None => None,
        Event::DeleteHidden => Some(HIDDEN),
        Event::DeleteScratch => Some(SCRATCH),
    };
    let shape_before_event = record_on_copies(root, store, prefer)?;
    if event != Event::None && shape_before_event == 0 {
        return Err("no note's id is recorded on a copy before the event".into());
    }
    apply(root, event).map_err(|e| format!("applying {}: {e}", event.name()))?;
    let later = pass_mode(false);
    let is_sync = matches!(later, IngestMode::Sync);
    let after_event = pass(root, store, later)?;
    let fast_path_ran = !is_sync || after_event.unchanged > 0;
    let ok = verdict(&first, &after_event, fast_path_ran);
    Ok(CheckReport {
        event: event.name(),
        first,
        shape_before_event,
        after_event,
        fast_path_ran,
        ok,
    })
}
