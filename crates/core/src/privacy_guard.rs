//! The editor's guard on MCP tool results: a result that carries a private
//! note's text is withheld from a client that is not known to run a local
//! model (`mae_kb::privacy`). The MCP servers reach it through
//! `mae_mcp::ToolResultGuard`, implemented beside them in the `mae` crate.
//!
//! It sits where every tool result leaves for an external client, so it
//! covers every tool, including ones written after it: `kb_get`, a search, a
//! raw query, a file read, a shell command that prints a private file. It
//! does not trust a tool to have filtered.
//!
//! What it knows as private: every private node in the KB stores the editor
//! hands it (`set_stores`, before each MCP request), and, for an attached KB
//! whose store is not yet stamped (design gap 1), every private node its
//! files declare, read from the files themselves. The index is rebuilt when
//! a store this process writes changes, and at least every [`MAX_AGE`],
//! because another process (the daemon) may write the same file.
//!
//! @ai-caution: [security] A client counts as local only when it proved who
//! it is (`psk_authenticated`) and declared a local provider. Anything else,
//! including every Claude Code session through `mae-mcp-shim`, is remote. If
//! the index cannot be built, every result is withheld: never send what
//! could not be checked.

#[cfg(test)]
#[path = "privacy_guard_tests.rs"]
mod tests;

use mae_kb::privacy_index::{NoteText, PrivateIndex};
use mae_kb::{CozoKbStore, PrivateText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// The longest the index is trusted without a rebuild, since another
/// process's writes to a store are not seen by its generation.
pub const MAX_AGE: Duration = Duration::from_secs(30);

/// One KB store the guard reads.
#[derive(Clone)]
pub struct GuardedStore {
    pub name: String,
    pub store: Arc<CozoKbStore>,
    /// The KB's org directory when it is attached to one, else `None`.
    pub org_dir: Option<PathBuf>,
}

#[derive(Default)]
pub struct PrivacyGuard {
    stores: RwLock<Vec<GuardedStore>>,
    cache: Mutex<Option<Cache>>,
}

struct Cache {
    /// Each store's identity and generation when the index was built.
    built_from: Vec<(usize, u64)>,
    at: Instant,
    index: PrivateIndex,
}

impl PrivacyGuard {
    /// The stores to read. Called on the editor's thread before each MCP
    /// request, so a store registered since the last one is read.
    pub fn set_stores(&self, stores: Vec<GuardedStore>) {
        *self.stores.write().unwrap_or_else(|e| e.into_inner()) = stores;
    }

    /// The ids of the private notes `output` carries, or an error when the
    /// index could not be built.
    pub fn carried(&self, output: &str) -> Result<Vec<String>, String> {
        let stores = self
            .stores
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let now: Vec<(usize, u64)> = stores
            .iter()
            .map(|s| (Arc::as_ptr(&s.store) as usize, s.store.generation()))
            .collect();
        let fresh = cache
            .as_ref()
            .is_some_and(|c| c.built_from == now && c.at.elapsed() < MAX_AGE);
        if !fresh {
            let texts = stores
                .iter()
                .map(private_texts_of)
                .collect::<Result<Vec<_>, _>>()?;
            let notes = texts.iter().flatten().map(|t| NoteText {
                id: &t.id,
                title: &t.title,
                aliases: &t.aliases,
                texts: [&t.body, &t.continuation],
            });
            *cache = Some(Cache {
                built_from: now,
                at: Instant::now(),
                index: PrivateIndex::build(notes),
            });
        }
        Ok(cache
            .as_ref()
            .map(|c| c.index.carried(output))
            .unwrap_or_default())
    }
}

impl PrivacyGuard {
    /// The ids of every private note the stores hold, or an error when one
    /// could not be read (a caller offering notes then offers none).
    pub fn private_ids(&self) -> Result<std::collections::BTreeSet<String>, String> {
        let stores = self
            .stores
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut ids = std::collections::BTreeSet::new();
        for s in &stores {
            ids.extend(private_texts_of(s)?.into_iter().map(|t| t.id));
        }
        Ok(ids)
    }
}

/// Whether a client's model runs on this machine: it proved who it is
/// (`psk_authenticated`) and declared a local provider.
pub fn client_is_local(psk_authenticated: bool, declared_provider: Option<&str>) -> bool {
    psk_authenticated && declared_provider.is_some_and(mae_kb::federation::is_local_provider)
}

/// The text sent instead of a withheld result.
pub fn withheld_notice(notes: usize) -> String {
    format!(
        "MAE withheld this result: it carries text from {notes} private KB note(s) \
         (marked mae_visibility). Private notes are not sent to a model outside this \
         machine. Narrow the request to leave them out, or ask the person to read them \
         in MAE."
    )
}

impl PrivacyGuard {
    /// `None` to send `output`; `Some(notice)` to send the notice instead.
    pub fn withhold(&self, client_local: bool, output: &str) -> Option<String> {
        if client_local {
            return None;
        }
        match self.carried(output) {
            Ok(ids) if ids.is_empty() => None,
            Ok(ids) => {
                tracing::info!(notes = ids.len(), "privacy: withheld a tool result");
                Some(withheld_notice(ids.len()))
            }
            Err(e) => {
                tracing::warn!(error = %e, "privacy: index unavailable; withheld a tool result");
                Some(format!(
                    "MAE withheld this result: it could not check it for private notes ({e})."
                ))
            }
        }
    }
}

/// Every private note `s` holds: its store's marked rows, and, while an
/// attached KB's store is not stamped, the private notes its files declare.
pub fn private_texts_of(s: &GuardedStore) -> Result<Vec<PrivateText>, String> {
    let mut out = s
        .store
        .private_texts()
        .map_err(|e| format!("KB '{}': {e}", s.name))?;
    let Some(dir) = &s.org_dir else {
        return Ok(out);
    };
    if mae_kb::privacy::is_stamped(&s.store).map_err(|e| format!("KB '{}': {e}", s.name))? {
        return Ok(out);
    }
    for path in mae_kb::federation::org_listing(dir) {
        // An unreadable file may be private; its rows in the store are what
        // is known of it.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !mae_kb::privacy::may_be_private(&path, &text) {
            continue;
        }
        for mut n in mae_kb::org_ingest::parse_nodes(&text) {
            mae_kb::privacy::from_file(&mut n, &path);
            if mae_kb::privacy::is_private(&n) {
                out.push(PrivateText {
                    id: n.id,
                    title: n.title,
                    aliases: n.aliases,
                    body: n.body,
                    continuation: n.continuation.unwrap_or_default(),
                });
            }
        }
    }
    Ok(out)
}
