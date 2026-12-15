//! Checks on change (ADR-121 Amendment 4, E3): after a KB write, the links
//! near it are checked, and what needs review is said.
//!
//! - A write made through an agent's tool returns, in its own result, the
//!   broken links the write introduced ([`Editor::kb_write_checked`]):
//!   compared with the same scope just before the write, so a broken link that
//!   was already there is not the write's.
//! - A change the agent did not make (a save, the file watcher) updates the
//!   review queue and raises one notification ([`Editor::kb_review_changed`]).
//!   With no "before" to compare, a node's first check reports what it holds.
//! - Every check fires `kb-check-findings` when it found something new.
//!
//! The queue is the current state, not a log: each check replaces the
//! findings of the nodes it covered, so a fixed link leaves the queue.
//!
//! @ai-caution: [permission] `kb_check_on_change` bounds what an agent's
//! writes are flagged for, so the agent cannot turn it off (principle #16;
//! it is in `NON_AI_AUTHORITY_OPTIONS`). Do not add a path that suppresses or
//! clears findings for the agent.

use std::collections::BTreeSet;

use mae_kb::check::near::{self, NearFinding};

use crate::editor::Editor;

/// The queue's key for the primary KB (`None` owner).
const PRIMARY: &str = "";

impl Editor {
    /// The KB a write of `id` lands in (`None` = the primary KB): the write
    /// path's own router for an existing node ([`Self::kb_write_owner`]); for
    /// a node not created yet, the KB named, else a registered instance named
    /// by the id's prefix, as `kb_create_node` routes it.
    fn kb_check_owner(&self, kb: Option<&str>, id: &str) -> Option<String> {
        if let Ok(owner) = self.kb_write_owner(id, kb) {
            return owner;
        }
        if let Some(name) = kb {
            return self.kb_resolve_target(name).ok().flatten();
        }
        id.split_once(':')
            .and_then(|(p, _)| self.kb.registry.find(p).map(|i| i.uuid.clone()))
    }

    fn kb_mirror(&self, owner: Option<&str>) -> Option<&mae_kb::KnowledgeBase> {
        match owner {
            None => Some(&self.kb.primary),
            Some(uuid) => self.kb.instances.get(uuid),
        }
    }

    /// The nodes a change to `ids` puts in scope in `owner`'s KB, together
    /// with `also` (a scope from before the change: a node can leave the
    /// scope through the change itself, as a linker of an anchor the change
    /// removed does), and the broken links written in them.
    fn kb_check_near(
        &self,
        owner: Option<&str>,
        ids: &[String],
        also: &BTreeSet<String>,
    ) -> (BTreeSet<String>, Vec<NearFinding>) {
        let Some(kb) = self.kb_mirror(owner) else {
            return (BTreeSet::new(), Vec::new());
        };
        let mut scope = near::scope(kb, ids);
        scope.extend(also.iter().filter(|id| kb.contains(id)).cloned());
        let found = near::link_findings(kb, &scope);
        (scope, found)
    }

    /// Run `write` (an agent's KB write touching `ids`), and return its result
    /// with the broken links it introduced. Nothing is checked when
    /// `kb_check_on_change` is off.
    pub fn kb_write_checked<R>(
        &mut self,
        kb: Option<&str>,
        ids: &[String],
        write: impl FnOnce(&mut Self) -> Result<R, String>,
    ) -> Result<(R, Vec<NearFinding>), String> {
        let Some(first) = ids.first().filter(|_| self.kb.check_on_change) else {
            return write(self).map(|r| (r, Vec::new()));
        };
        let before_owner = self.kb_check_owner(kb, first);
        let (before_scope, before) =
            self.kb_check_near(before_owner.as_deref(), ids, &BTreeSet::new());
        let out = write(self)?;
        // A create lands where the write routed it; re-resolve after. Known
        // limit: if it lands in a KB other than the one predicted, `before`
        // came from that other KB, so the write can be told of a link that
        // was already broken (it over-reports; the queue is still right).
        let owner = self.kb_check_owner(kb, first);
        // What was in scope before is checked again after, so every node
        // whose findings are replaced below was checked.
        let also = if before_owner == owner {
            before_scope
        } else {
            BTreeSet::new()
        };
        let (mut covered, after) = self.kb_check_near(owner.as_deref(), ids, &also);
        let introduced = near::introduced(&before, &after);
        // The changed ids too: a deleted node's findings leave with it.
        covered.extend(ids.iter().cloned());
        self.kb_review_store(owner.as_deref(), &covered, &after);
        if !introduced.is_empty() {
            self.fire_hook("kb-check-findings");
        }
        Ok((out, introduced))
    }

    /// A change the agent did not make (the watcher applied `ids` to
    /// `owner`'s KB): check near it, update the queue, and say so once when
    /// something new needs review.
    pub fn kb_review_changed(&mut self, owner: Option<&str>, ids: &[String]) {
        if !self.kb.check_on_change || ids.is_empty() {
            return;
        }
        let (mut scope, after) = self.kb_check_near(owner, ids, &BTreeSet::new());
        // A removed node is out of scope (it no longer exists), but its
        // findings must leave the queue with it.
        scope.extend(ids.iter().cloned());
        let key = owner.unwrap_or(PRIMARY).to_string();
        let before: Vec<NearFinding> = self
            .kb
            .review
            .get(&key)
            .map(|q| {
                q.iter()
                    .filter(|f| scope.contains(&f.node_id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let new = near::introduced(&before, &after);
        self.kb_review_store(owner, &scope, &after);
        if new.is_empty() {
            return;
        }
        let name = owner
            .and_then(|u| self.kb.registry.find_by_uuid(u))
            .map_or_else(|| "primary".to_string(), |i| i.name.clone());
        // The notification names the KB and a count, never a node: an agent
        // can read notifications, and a residency-restricted KB's node ids
        // reach it only through `kb_review_queue`'s filter.
        self.notify(
            crate::notifications::Notification::warning(
                "kb",
                format!("KB '{name}': {} broken link(s) need review", new.len()),
            )
            .key(format!("kb-review:{key}"))
            .body("Open :kb-review-queue (or the kb_review_queue tool) for each link's file and line."),
        );
        self.fire_hook("kb-check-findings");
    }

    /// Replace the queue's findings for the nodes of `scope` with `found`.
    fn kb_review_store(
        &mut self,
        owner: Option<&str>,
        scope: &BTreeSet<String>,
        found: &[NearFinding],
    ) {
        let q = self
            .kb
            .review
            .entry(owner.unwrap_or(PRIMARY).to_string())
            .or_default();
        q.retain(|f| !scope.contains(&f.node_id));
        q.extend(found.iter().cloned());
        q.sort();
        q.dedup();
    }

    /// The queue as JSON, for every surface (principle #8: one builder): the
    /// `kb_review_queue` tool, `(kb-review-queue)` and the `*KB Review*`
    /// buffer. `only` keeps one KB (its name, or `primary`).
    pub fn kb_review_queue_json(&self, only: Option<&str>) -> serde_json::Value {
        self.review_queue_json(self.kb_review_queue(), only)
    }

    /// The queue as an AI requester may see it: a `local_models_only` KB's
    /// findings are left out unless `requester_provider` is a local model
    /// (ADR-048; the tool is `UnscopedFederatedContentFilterable`).
    pub fn kb_review_queue_json_for_ai(
        &self,
        only: Option<&str>,
        requester_provider: Option<&str>,
    ) -> serde_json::Value {
        // Keyed by the owner's uuid, never its display name: a registered KB
        // may itself be named "primary".
        let q = crate::ai_residency::filter_residency_exempt_by(
            self,
            requester_provider,
            self.kb_review_entries(),
            |(owner, _, _)| (owner != PRIMARY).then_some(owner.as_str()),
            |_| false,
        );
        let q = q.into_iter().map(|(_, name, f)| (name, f)).collect();
        self.review_queue_json(q, only)
    }

    fn review_queue_json(
        &self,
        queue: Vec<(String, NearFinding)>,
        only: Option<&str>,
    ) -> serde_json::Value {
        let items: Vec<serde_json::Value> = queue
            .into_iter()
            .filter(|(kb, _)| only.is_none_or(|k| k == kb))
            .map(|(kb, f)| {
                serde_json::json!({
                    "kb": kb,
                    "node_id": f.node_id,
                    "target": f.target,
                    "class": f.class,
                    "file": f.file.map(|p| p.display().to_string()),
                    "line": f.line,
                    "holders": f.holders,
                })
            })
            .collect();
        serde_json::json!({
            "check_on_change": self.kb.check_on_change,
            "count": items.len(),
            "items": items,
        })
    }

    /// `:kb-review-queue`: the queue in a read-only `*KB Review*` buffer,
    /// one `file:line: class node -> target` line per finding (the shape
    /// compilation-mode style navigation reads), reusing the buffer.
    pub fn show_kb_review_queue(&mut self) {
        let mut lines = vec![
            "KB Review: broken links found near changes".to_string(),
            String::new(),
        ];
        let q = self.kb_review_queue();
        if q.is_empty() {
            lines.push("Nothing to review.".to_string());
        }
        for (kb, f) in &q {
            let place = match (&f.file, f.line) {
                (Some(p), Some(l)) => format!("{}:{l}", p.display()),
                (Some(p), None) => p.display().to_string(),
                _ => format!("[{kb}]"),
            };
            lines.push(format!(
                "{place}: {} {} -> {}",
                f.class, f.node_id, f.target
            ));
        }
        if !self.kb.check_on_change {
            lines.push(String::new());
            lines.push("(kb_check_on_change is off: changes are not being checked)".to_string());
        }
        let content = lines.join("\n");
        let idx = match self.buffers.iter().position(|b| b.name == "*KB Review*") {
            Some(i) => i,
            None => {
                let mut buf = crate::buffer::Buffer::new();
                buf.name = "*KB Review*".to_string();
                self.buffers.push(buf);
                self.buffers.len() - 1
            }
        };
        let buf = &mut self.buffers[idx];
        buf.read_only = false;
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;
        self.display_buffer(idx);
    }

    /// The review queue: every broken link found near a change and not yet
    /// fixed, per KB (`""` = the primary KB), sorted.
    pub fn kb_review_queue(&self) -> Vec<(String, NearFinding)> {
        self.kb_review_entries()
            .into_iter()
            .map(|(_, name, f)| (name, f))
            .collect()
    }

    /// The queue as `(owner key, KB name, finding)`: the key is the owner's
    /// uuid, or [`PRIMARY`].
    fn kb_review_entries(&self) -> Vec<(String, String, NearFinding)> {
        let mut out = Vec::new();
        for (owner, q) in &self.kb.review {
            let name = self
                .kb
                .registry
                .find_by_uuid(owner)
                .map_or_else(|| "primary".to_string(), |i| i.name.clone());
            out.extend(q.iter().map(|f| (owner.clone(), name.clone(), f.clone())));
        }
        out
    }
}
