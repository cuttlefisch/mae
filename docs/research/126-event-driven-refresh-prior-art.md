# Event-driven refresh: prior art and a model for MAE

Companion to `126-agent-tool-usage-study.md` (root cause 2, "staleness", and the 332
`revert-buffer` calls). Status: research, proposal only. Marking: **[V]** verified in code
read for this document, **[I]** inferred, **[U]** not verified.

## 1. The question

Content changes from four directions: the user's own edits, another process writing a file (an
agent's file-write tool, `git checkout`/`rebase`, a formatter), another editor process, and a
remote peer. How do Emacs, org-roam and magit keep buffers, caches and derived views fresh, and
what event model should MAE have so an agent never has to send `revert-buffer` or wonder
whether the KB is current?

## 2. Mechanisms

### 2.1 Change hooks for the editor's own edits

**Emacs.** `after-change-functions` receives three integers (BEG END OLD-LEN) and runs with the
changed buffer current (`doc/lispref/text.texi`, `@defvar after-change-functions`);
`before-change-functions` gets BEG END. Hooks are split into *normal* hooks (no arguments, e.g.
`after-save-hook`, `after-revert-hook`, `find-file-hook`) and *abnormal* hooks whose
`-functions` suffix signals that arguments carry the payload. Payload is by convention, not
optional. Idle work uses `run-with-idle-timer`, and `buffer-list-update-hook` and
`window-configuration-change-hook` are payload-free "something changed, re-derive" signals.

**What goes wrong.** Per-keystroke hooks that do O(n) work; Emacs users disable them. Hence
org-roam and magit hook coarse events (save, command end) instead.

**MAE today.** `fire_hook(&mut self, hook_name: &str)` pushes `(hook_name, fn_name)` pairs onto
`pending_hook_evals` and nothing else (`crates/core/src/editor/hook_ops.rs:8-14`) **[V]**. No
payload reaches a hook, so `file-changed-on-disk` cannot tell a handler which file
(`file_ops.rs:1408`) **[V]**. `WELL_KNOWN_HOOKS` is documentation only; the namespace is open
(`crates/core/src/hooks.rs:30-60`) **[V]**. `after-insert`/`after-delete` exist in the list,
but whether they carry positions is **[U]**.

**Gap.** Hooks are the abnormal-hook shape without the arguments. Every consumer that needs to
know *what* changed must re-scan.

### 2.2 External writes to visited files

**Emacs.** `auto-revert-mode` / `global-auto-revert-mode` (`lisp/autorevert.el`):
- Backend: `auto-revert-notify-add-watch` calls `file-notify-add-watch` (inotify, kqueue,
  gfilenotify or w32notify, chosen in `file-notify--library`, `filenotify.el:36-41`) on the
  file, with `ignore-errors`; if the watch fails it sets `auto-revert-use-notify` to nil
  buffer-locally and falls back to polling (`autorevert.el:666-690`).
- Exclusions: `auto-revert-notify-exclude-dir-regexp` (mounted file systems, remote files) and
  symlinks are never watched. This is the NFS answer: those get polling.
- Polling: `auto-revert-interval` (5 s) timer runs `auto-revert-buffers`, which stops on user
  input (`auto-revert-stop-on-user-input`) and keeps `auto-revert-remaining-buffers` so no
  buffer is starved (`autorevert.el:963-990`). `auto-revert-avoid-polling` (default nil) turns
  polling off where notification works; default nil means notify plus poll, a belt-and-braces
  choice.
- Storm control: after the first notification Emacs reverts immediately, then a 2.5 s
  `auto-revert--lockout-interval` notes but defers further events (`autorevert.el:~690-708`).
  "Revert on first event, coalesce the flurry" is the design.
- Staleness test: `buffer-stale-function`, default `buffer-stale--default-function`
  (`files.el:7077`): file readable, **buffer not modified**, and `verify-visited-file-modtime`
  false. A dirty buffer is therefore never auto-reverted; the supersession check
  (`userlock.el`, `ask-user-about-supersession-threat`) fires when the user later tries to edit
  or save. Non-file buffers need a custom `buffer-stale-function` and
  `global-auto-revert-non-file-buffers`.
- Hooks: `revert-buffer` runs `before-revert-hook`/`after-revert-hook` (`files.el:7266`);
  `auto-revert-check-vc-info` (default nil) additionally refreshes VC state.
- Tail: `auto-revert-tail-mode` appends only new bytes.

**What goes wrong.** inotify descriptor/instance limits (Emacs handles via fallback to polling
on failure), watching a directory and filtering by file name (so events for siblings wake every
handler), NFS/remote misses, and polling cost scaling with buffer count.

**MAE today.** `Buffer::check_disk_changed` compares `disk_mtime > stored` only
(`crates/core/src/buffer.rs:787-801`); `check_disk_changed_by_hash` exists but is used only at
save (`file_ops.rs:200`) **[V]**. `check_and_reload_buffer` is called from
`switch_to_buffer` (`window_ops.rs:151`) and GUI `Focused(true)` (`gui_app.rs:1139`) only
**[V]**. For a dirty buffer it raises a notification and fires `file-changed-on-disk`
(`file_ops.rs:1394-1408`); for a **clean** buffer it opens a y/n reload dialog, it does not
reload (`file_ops.rs:1409-1416`) **[V]**. So the report's wording is slightly off: the hook
fires only on the dirty branch, and a clean buffer asks a question, which an agent cannot
answer. No watcher exists on visited files; the only watchers are the KB `.org` directory
watcher and the store-file watcher **[V]**. No auto-revert/reload option exists in
`options.rs` (grep for `revert|reload|auto` finds only module-reload comments) **[V]**.

**Gap.** There is no event when a visited file changes while the buffer is not being
switched to. TUI has no focus event at all **[I]**. This is the direct cause of the 332
`revert-buffer` calls.

### 2.3 Derived caches: org-roam

`org-roam-db-autosync-mode` (`org-roam-db.el:633-664`) adds `find-file-hook`, which for an
org-roam file adds a buffer-local `after-save-hook` (`org-roam-db-autosync--setup-update-on-save-h`,
`:702-709`), advises `rename-file`, `delete-file` and `vc-delete-file`, and runs
`org-roam-db-sync` once at enable. Update is per file via `org-roam-db-update-file`, skipped
when the SHA-1 contents hash equals the stored `files.hash` (`org-roam-db--file-hash`, `:551`;
comparison `:568-572`).

Consequences **[V from code]**: writes by *other processes* are **not** seen while Emacs runs;
there is no notify watcher. They are caught only at the next `org-roam-db-sync` (startup, or
manual), which walks all files and compares hashes (`:599-620`), then removes rows for files
no longer present. Sync is a *catch-up by content hash*, which is what makes crash and
offline edits safe. mtimes are not trusted. Known pain: a slow full walk on big trees (users
set `org-roam-db-gc-threshold`), and stale links after `git pull` until a manual sync.

**MAE today.** The same architecture minus the catch-up: `kb_adopt_instance` is the only place
an `OrgDirWatcher` attaches (`registry.rs:223-233`), gated on `kb.watcher_enabled`; the
startup loop over `registry.instances` loads from the durable store via `load_all`
(`bootstrap/mod.rs:2711-2725`) and contains no `OrgDirWatcher` **[V]**. A grep of
`bootstrap/mod.rs` for `watcher` finds only `StoreWatcher` (store-file, cross-process mirror
reload, `:2601`) and the registry watcher (`:2778`) **[V]**. So after a restart: `watcher_enabled:
true`, `watcher_attached: false`, and files edited while down or since are never imported until
`kb_reimport`. This matches the study's finding.

### 2.4 Bursts and magit

**magit.** After its own git process ends, `magit-process-sentinel` calls `magit-refresh`
(`magit-process.el:468`), which honours `magit-inhibit-refresh` (`magit-mode.el:1035-1046`)
so multi-step operations suppress intermediate refreshes, runs pre/post refresh hooks, and
shares a `magit--refresh-cache` across all buffers in one refresh so git is not re-invoked per
buffer. Refresh is *caused by magit's own operation completing*, never by watching `.git`.
For visited files, `magit-auto-revert-mode` (`magit-autorevert.el`) reverts after magit runs
git (`magit-auto-revert-immediately`, default t; `magit-auto-revert-buffers` `:219`),
restricted to buffers in the repository (`magit-auto-revert-repository-buffer-p`, `:239`) and
tracked files (`magit-auto-revert-tracked-only`, default t). `magit-after-save-refresh-status`
defers the status refresh to `post-command-hook` and dedupes buffers
(`magit-mode.el:1225-1253`). Lesson: **the actor that knows an operation ended is the best
trigger; batch at that boundary; scope by repository.**

**What goes wrong (all three systems).** A `git checkout` touching 1,000 files produces 1,000
events; per-file revert/import is O(n) work on the UI thread. Emacs's lockout is per buffer,
not per repo, so N buffers means N reverts. Rename-over-write editors replace the inode and
make a file watch go stale (Emacs's `stopped` event path re-adds or falls back to polling,
`autorevert.el:~725-738`).

**MAE today.** `OrgDirWatcher` uses one process-wide `notify` watcher shared by all
registrations to save inotify instances (`shared/kb/src/watch.rs:105-171`) **[V]**. `pump`
moves all delivered events into per-registration `VecDeque`s with no cap (`:230-262`) **[V]**,
so memory is unbounded under a storm. `drain` collapses per path, `Create|Modify` become
`Upserted`, `Remove` becomes `Removed(ids)`, non-`.org` ignored, and a rename's two paths are
handled by event kind only, not paired (`:416-462`) **[V]**. `drain_kb_watchers`
(`watchers.rs:289`) debounces per KB by `kb_watcher_debounce_ms` (500), processes at most
`kb_max_drain_events` (100) and stops at a 50 ms deadline (`:296-343`). **Defect [V]:**
`w.drain()` already consumed *all* events (`:316`), then `take(max_events)` (`:338`) and the
`deadline` break (`:340`) discard the remainder. `suppressed_timebox` counts them, but nothing
re-queues. A 1,000-file checkout therefore leaves ~900 files permanently unimported until the
next save of each. This is a correctness bug, not just a missing feature. `write_guard`
suppresses MAE's own writes (`:349`), the right idea (compare magit's own-operation
knowledge).

### 2.5 Other editor processes and remote peers

`StoreWatcher` watches the sqlite store file and `drain_changed` coalesces to a bool
(`watch.rs:465-535`), triggering a mirror reload for another daemon-less process; skipped when
the daemon hosts the primary (`bootstrap/mod.rs:2598-2607`) **[V]**. Emacs has no equivalent:
`desktop` and `savehist` simply last-writer-win. MCP state notifications declare
`buffer_edit {buffer_idx, version}` and `save_committed` and friends
(`shared/mcp/src/broadcast.rs:27-28,82-83,147-157`) **[V]**. I found no non-test emitter of
`EditorEvent::BufferEdited` or `SaveCommitted` outside collab (`collab_bridge` has its own
`SendSaveCommitted` command) **[U: a glob import could hide one]**. Events identify buffers
by index, not path or origin.

### 2.6 Idle

`on_idle_tick(idle_ms)` drains a recorded KB read error, which-key and KB preview popups
(`idle_ops.rs:27-45`) **[V]**. It is the right place for deferred catch-up work but does none
today. An `idle` hook is in `WELL_KNOWN_HOOKS`; its firing was not checked **[U]**.

## 3. Proposed MAE event model

Principles: #8 one derivation in `mae-core`; #10 events are bounded and slow subscribers are
dropped; #16 nothing here widens what an agent may do; #7 every number is an option; #17 the
payload change to hooks is an amendment of the open-hook convention and is recorded in the
PR that lands it.

### 3.1 Event kinds (one enum in `mae-core`, one broadcast)

| Kind | Payload |
|---|---|
| `FileChanged` | `path`, `change` (created/modified/removed/renamed-to), `origin`, `visited_buffer: Option<id>` |
| `BufferChanged` | `buffer` (stable id, not index), `path?`, `range`+`old_len` (Emacs BEG END LEN), `version`, `origin` |
| `BufferReverted` | `buffer`, `path`, `reason`, `origin` |
| `KbNodeChanged` | `kb`, `node_id`, `change`, `origin` |
| `KbBatch` | `kb`, `files`, `count`, `origin` (storm summary) |
| `GitOperation` | `repo`, `phase` (begin/end), `kind` |
| `CatchUp` | `kb`/`root`, `changed`, `removed`, `unchanged` |

`origin` is one of `human | agent | other-process | remote-peer | mae-self`. MAE's own writes
are tagged at the write site (extending `write_guard`), so they are `mae-self` and are
suppressed or labelled, never inferred from timing. Agent writes through MAE's tools carry
`agent` and cause an immediate, synchronous refresh of that buffer (no event round trip),
which removes the main reason for `revert-buffer`.

Hooks gain an arguments channel: abnormal-hook naming (`file-changed-on-disk-functions`) gets
the payload as a Scheme alist; existing payload-free hooks keep working (additive).

### 3.2 Sources

1. Filesystem notify via the existing process-wide watcher: registered KB trees **and** visited
   files' parent directories (one registration per directory, filtered by name in core; avoid
   one watch per file).
2. MAE's own writes (tool and command paths), tagged.
3. CRDT remote updates (`sync-update`), tagged `remote-peer`.
4. Daemon feed (ADR-074 Amendment 1 change feed, once built), tagged `remote-peer`.
5. Store-file watcher for sibling processes (exists).
6. Focus-in / buffer switch: kept only as a cheap *verification* path, not the primary trigger.

### 3.3 Consumers

Buffers (auto-revert per policy below), KB store reimport, derived views (graph, agenda,
backlinks, `*KB Sharing*`) which subscribe by `KbNodeChanged`/`KbBatch` and rebuild once per
batch, and MCP subscribers, which get `file_changed`, `buffer_reverted`, `kb_changed` with
path/id payloads (path-keyed so two clients agree; the index remains for compatibility).

### 3.4 Storm control

- Per-path coalescing (exists in `drain`), plus a **per-root quiet window**: events accumulate
  until `refresh_quiet_ms` passes with no new event, then one batch is emitted. Emacs reverts
  on the first event and locks out; for MAE the first-event path is used only for visited,
  clean buffers (cheap), while KB trees use quiet-window batching.
- Batch boundary from a known actor: `git` run via MAE's shell/git tools emits
  `GitOperation{end}`, triggering one scoped refresh (magit's model); events during the
  operation are held, not applied one by one. `.git/index.lock` presence is a heuristic for
  external git **[I]**.
- **Never drop; spill instead.** Replace `take(max_events)` truncation with: process up to the
  time box, keep the remainder in the queue (or a `dirty_paths` set), resume next tick. Above
  `refresh_overflow_threshold` events, discard the per-file list and mark the root
  `needs_rescan`, then run the catch-up scan (3.5). This is the inotify-overflow answer
  (kernel `IN_Q_OVERFLOW`) and is also the cap on the unbounded `pump` queue.
- Rebuild of derived views runs off the UI thread and is superseded by newer batches.

### 3.5 Startup catch-up

At startup, for each enabled KB with an `org_dir`, **attach the watcher first, then scan**
(the other order loses edits made between scan and attach), comparing a per-file
`(size, mtime, sha256)` manifest stored in the KB store against disk: new, changed (hash
differs), removed. This is org-roam's `org-roam-db-sync` with the hash check `mtime` cannot
replace; use mtime/size only as a skip fast-path, hashing when either differs. The scan runs
in the background, emits `CatchUp` and `KbBatch`, and `kb_sync_status` reports
`catch_up: running|done`, `watcher_attached`. The same scan serves overflow rescans and a
manual `kb_reimport`. Detached/native KBs (ADR-110) are excluded: the store is truth there.

### 3.6 Dirty-buffer policy (option `buffer_external_change_policy`)

- Clean + changed: `revert` (default, as Emacs auto-revert), `prompt` (today's behaviour),
  `notify`.
- Dirty + changed: never overwrite. Notification with path (durable, as today), set a
  `superseded` flag so save refuses without `:w!` (exists via hash check), and expose a
  three-way `buffer_diff_disk` command **[I]**. Emacs agrees: dirty buffers are never auto
  reverted.
- Agent-origin writes to a path whose buffer is dirty: surfaced as a conflict to *both*
  actors, never silently merged (#10).
- Undo: a revert is one undoable change where the rope allows it, with `after-revert`
  carrying the diff range so cursor and folds survive.

### 3.7 Options (principle #7; all via OptionRegistry with `config_key`)

`buffer_auto_revert` (bool, default true), `buffer_external_change_policy`,
`file_watch_enabled`, `file_watch_visited` (bool), `file_watch_poll_interval_ms` (fallback
where notify fails or is excluded; 0 = off), `file_watch_exclude_regex` (mounts, `target/`,
`.git/`), `refresh_quiet_ms`, `refresh_max_batch`, `refresh_overflow_threshold`,
`refresh_time_box_ms` (replaces the hardcoded 50 ms at `watchers.rs:298`),
`refresh_git_batching`, `kb_startup_catch_up` (`off|background|blocking`),
`kb_catch_up_hash_all` (skip the mtime fast-path), `mcp_notify_file_changes`. Existing
`kb_watcher_enabled`, `kb_watcher_debounce_ms`, `kb_max_drain_events` stay and map onto these.
Each default needs a test pinning *why* (e.g. quiet window shorter than a typical `git
checkout` would emit multiple batches). None of these are agent-tier controls under #16;
`buffer_auto_revert` only *reduces* an agent's need to act.

## 4. Falsifying tests (principle #14)

1. **Checkout storm.** Create 1,000 `.org` files, attach the watcher, rewrite all (including 50
   deletes and 50 renames) in one burst. Assert every final file state is in the store within
   N seconds, and the max time on the UI thread per tick is under the time box. *Fails today*
   (§2.4 truncation). Mutant: restore `take(max_events)`.
2. **Overflow.** Feed more than `refresh_overflow_threshold` synthetic events; assert
   `needs_rescan` and that the rescan converges to disk state.
3. **Dirty buffer.** Dirty buffer, external rewrite, then switch away and back, then save:
   edits never lost, no silent revert, conflict notification carries the path, save refused.
   Repeat with an agent-origin write.
4. **Clean visited file, no focus event.** Edit externally in TUI mode with no switch; buffer
   reverts within `refresh_quiet_ms` plus epsilon. *Fails today.*
5. **Restart with edits made while down.** Import KB, stop, add, modify (same size and mtime,
   different bytes) and delete files, restart, assert catch-up converges and `watcher_attached`
   is true. The same-mtime case is what kills an mtime-only implementation. Also: edit between
   scan and attach (attach-first ordering).
6. **Two MAE processes** on one sqlite store plus one org tree: A edits, B's mirror and derived
   views converge; neither re-import echoes back (`mae-self` suppression must not hide B's
   genuine edit to the same path within the guard window).
7. **Inode replacement.** Rename-over-write (the write pattern of most formatters) and
   atomic-save editors: the watch survives, the event arrives.
8. **Watch failure.** Exhaust inotify instances (`inotify_instance_count` exists, `watch.rs`
   ~590): the system falls back to polling and reports it in `kb_sync_status`.
9. **Hook payload.** A Scheme handler registered on `file-changed-on-disk-functions` receives
   the right path across a shuffled sequence of 3+ files; legacy payload-free hooks still run.
10. **Git batching.** A scripted `git checkout` through MAE's git tool yields exactly one
    `KbBatch` and one derived-view rebuild; a rebase of 1,000 commits does not rebuild 1,000
    times.

## 5. Not verified

Whether `after-insert`/`after-delete` carry positions; any emitter of `BufferEdited`; whether
`idle` fires; GUI-versus-TUI focus handling beyond the one `Focused(true)` site; inotify
overflow behaviour of the `notify` crate (inferred from kernel semantics).
