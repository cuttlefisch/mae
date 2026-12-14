# Editor and agent backlog audit (read-only, 2026-12-14)

Companion to `126-agent-tool-usage-study.md` (R1-R9 are referenced, not repeated). Scope: editor UX/UI
and AI integration that was designed, half-built, regressed or left stale while effort went to
`mae-daemon`. Method: git history since 2026-09-01 (2,259 commits), ROADMAP.md, all open GitHub issues
(read only), the ADRs, and grep of the code at the worktree's HEAD. Nothing was built or run.

## 1. Effort split

Commits touching each bucket (a commit counts once per bucket it touches, so rows overlap). "Editor"
is `crates/{core,gui,renderer,ai,agent-cli,shell,scheme}`.

| Month | daemon/ | editor crates | other crates | shared/ | docs + *.md | other (CI, tools, scripts, modules) |
|---|---|---|---|---|---|---|
| 2026-09 | 20 | 16 | 3 | 19 | 18 | 16 |
| 2026-10 | 5 | 7 | 6 | 46 | 13 | 14 |
| 2026-11 | 405 | 78 | 43 | 488 | 403 | 450 |
| 2026-12 (to 12-14) | 168 | 27 | 5 | 187 | 193 | 174 |
| Total | 598 | 128 | 57 | 740 | 627 | 654 |

Per editor crate, whole period: `daemon/` 840 commits against `crates/core` 83, `crates/ai` 37,
`crates/shell` 7, `crates/gui` + `crates/renderer` 4 together, `crates/agent-cli` 2. The daemon got
about 4.7 times the commits of all editor crates combined (598 against 128, month table), and the GUI
and the embedded agent had effectively no feature work in 15 weeks. The two agent-cli commits were a
dependency bump and a test refactor; the four GUI commits were Skia and image-cache maintenance.
Of the 2026-11 editor commits, many are KB, org and mutation-tooling work rather than UI.

## 2. Backlog

Columns: item | evidence | verified-not-built | impact | cost. "Verified" means checked in code at HEAD.

### A. Event-driven refresh and live state

1. **MCP state events have no producer in the editor.** `EditorEvent` defines `buffer_edit`,
   `cursor_move`, `diagnostics`, `mode_change`, `buffer_open`, `buffer_close` (`shared/mcp/src/broadcast.rs:25-60`), and
   `notifications/subscribe` is served (`shared/mcp/src/lib.rs:984`). A grep of `crates/` and `daemon/` finds
   `.broadcast(` callers only for `SyncUpdate` (`crates/mae/src/sync_broadcast.rs:60`, daemon handlers).
   Nothing constructs the other variants outside tests, and the only subscriber is the collab bridge
   (`collab_bridge/mod.rs:5656`, sync types). CLAUDE.md lists these events as shipped. Verified: yes. High, M.
   Supports R1/R2 (an agent can be told "file X changed" instead of polling).
2. **Disk-change reload only fires on window focus, for the active buffer only.**
   `check_and_reload_buffer` has callers at `crates/mae/src/gui_app.rs:1139` (`Focused(true)`),
   `crates/mae/src/terminal_loop.rs:599` (`FocusGained`) and `window_ops.rs:151` (window switch). There is no
   file watcher for open buffers and no idle check (`idle_ops.rs` has none). An agent editing a file while the
   human stays focused leaves a stale buffer. That is the 332 `revert-buffer` calls in the study. Verified: yes.
   High, S-M. This is R2 itself, with the concrete hook points.
3. **Startup never attaches the KB `OrgDirWatcher`** (study section 3, R1). `OrgDirWatcher` is attached
   only in `crates/core/src/editor/kb_ops/registry.rs:225`. Verified: yes. High, S. Related: #835 (a second
   editor process never sees another's KB writes; open, 2026-11-01).
4. **ADR-024 notification-bus migration (#79).** 985 `set_status(` call sites remain in `crates/core` and
   `crates/mae` against 31 `notify(` sites. The clobberable single status line is still the default
   channel. Verified: yes (counts above). Med, L (incremental by emitter class).
5. **Git gutter shows the file on disk, not the buffer (#983).** Unsaved edits, including agent edits, do
   not show. Verified: open issue, not re-run. Med, M.
6. **Editor-to-daemon protocol version is advisory only (#649).** An old running editor against a new
   daemon degrades silently (the study saw running editors 8 patch versions behind). Verified: issue open
   since 2026-08. Med, M.

### B. Human UX/UI

7. **Which-key floating popup (#83, second half).** `which-key-display` does not exist: no option in
   `options.rs` and an `@ai-caution` at `crates/core/src/editor/idle_ops.rs:68` says so. ROADMAP.md:511
   still lists it. Verified: yes. Med, M.
8. **Custom themes from `~/.config/mae/themes/` (#84, ROADMAP.md:507).** No theme-directory loader found
   (grep for `themes_dir`/`config/mae/themes` returns nothing). Verified: yes. Med, S-M.
9. **Window-placement discoverability (#67, `set-display-rule!`).** Open since June. Low-med, S.
10. **GUI text input and accessibility gaps: #979 (no IME), #980 (no AccessKit; `accesskit` absent from
    `crates/gui/Cargo.toml`), #981 (text drawn unshaped via `draw_str`, `crates/gui/src/lib.rs:1704`).**
    Verified: yes. Impact is high for anyone typing non-Latin text or using a screen reader, low for
    the current user. M each, L for shaping.
11. **ADR-072 KB read mode / outline pane (Proposed).** No `outline_pane` or `kb_read_mode` code beyond the
    HTML export; ROADMAP.md:518 (checkbox toggle in view mode) also open. Verified: yes. Med, L. Epic
    #542 sub-issues #546-#554 (wedge options, read-mode packaging, SSE bridge) all untouched since July.
12. **ADR-069 edge bundling, ADR-070/071 chord redesign (design only).** #501, #549, #550. Verified:
    issues open, no matching code located. Low for daily use, L.
13. **Dead and unreachable bindings.** #570 (M-<named-key> and S- not parsed, "18 shipped bindings dead").
    `parse_key_seq` now has an `M-` branch (`crates/core/src/keymap.rs:286`), so the issue may be
    partly fixed but is still open and S- is unchecked. Verified: unclear (see section 4). Med, S.
14. **Readline-style gaps in prompts (#360), multi-cursor visual ops (#368), org TODO cycle only
    TODO/DONE (#463), SCHEDULED/DEADLINE agenda (#466).** Daily editing papercuts, all open since July.
    Med, S-M each.
15. **Audit-epic residue (#592, 89 findings, #569-#611).** Most editor-area findings (LSP edits dropping
    unopened files #569, fold-unaware cursor #575, dot-repeat undo leak #576, save drops permissions
    #577, `git-commit` never commits #593, shell selection wrong when scrolled #595) are open and unchanged
    since 2026-08-01/02. Verified: not re-run; several are data-loss class. High, M in total.
16. **Agent-edit provenance on buffers (#984).** `buffer_write` edits are invisible until `:w`. No
    provenance field exists in `crates/core/src/buffer.rs`. Related ADR-088 (Proposed). Verified: yes.
    High (trust), M.

### C. AI agent integration (MCP surface, guidance, embedded agent)

17. **Write-tier tools unreachable from external MCP (#623).** Denied, not queued, and allow-lists are
    ignored; the ceiling is not configurable from the agent side. Open since 2026-08-05, last touched
    2026-09-30. The bootstrap nevertheless writes a wildcard `mcp__mae-editor` approval
    (`crates/mae/src/agents.rs:217`), so the client believes everything is allowed while the server
    refuses. Verified: issue open. High, M. Needs a decision under principle #16 (the human must be the
    one who raises it).
18. **Tool-surface size (#735, #800).** Default MCP list is 67 tools, over the 30-50 threshold; CI only
    ratchets it from growing. Tier classification is a hand-kept `match` (`categories.rs:112`) where
    `kb_links_to` is Extended and hence hidden from client-side tool search. This is R6; the item adds
    that the tier list and the registry can drift with no test tying a tool to a documented use.
    Verified: yes. High, S-M.
19. **`goto-line` does not exist.** 12 agent calls in the study; no builtin registered (only a comment in
    `buffer.rs:939`). Cheap alias or a taught refusal (R8). Verified: yes. Low-med, S.
20. **KB tool parity gaps agents hit:** `kb_create` cannot name a KB (#840), `kb_search` refuses `kb`
    (study), `kb_register` and `kb_init_project` tier mismatch (#665), `kb_auto_register` over-promises
    (#662), misleading large-KB output (#855). Verified: #840 open. High, S-M.
21. **MCP elicitation for the Ask state (#641, ADR-095).** Without it a non-interactive surface denies
    rather than asks, which is the root of #623. Open. High, M. Pair with item 17.
22. **MCP initialize guidance is generic.** `MCP_TIERED_TOOLS_NOTE` (`crates/mae/src/main.rs:242`) plus
    the guidance KB index and KB names; no "ask MAE about X, not the shell" text (R7). Verified: yes.
    High, S.
23. **Agent bootstrap writes config but no guidance.** `crates/mae/src/agents.rs` writes `.mcp.json` and
    `.claude/settings.local.json` only; it neither points the client at the instructions nor adds a
    usage section, and `AgentDef.binary` is `#[allow(dead_code)]` (detection never built). Verified:
    yes. Med, S. The bootstrap also writes into the project tree; note CLAUDE.md-in-repo is out of bounds
    for the maintainers' own rule, so any guidance must go through the MCP instructions.
24. **Config introspection for agents reports half the surface (#643)** and `ai_permissions` /
    `audit_configuration` have no provenance. Med, M.
25. **Embedded agent surface is frozen and undecided.** ADR-046 Proposed; ADR-049 made `mae-agent` the
    default; #946 asks to keep or delete the legacy chat (open since 2026-11-18); `crates/agent-cli`
    has 2 maintenance commits since September. The Ollama epic #308 (phases A-G, #309-#315) is untouched
    since July; #344 notes `model_exam` has no collab/hub coverage. Verified: yes. Med, M-L (decision
    first, S).
26. **Per-session `DrivenWindow` isolation (ADR-051).** Status says implemented (#378 closed) while
    ROADMAP.md:631 still lists "full per-MCP-session window isolation" as open. One of the two is stale.
    Verified: docs drift. Low-med, S to reconcile.
27. **Self-test coverage.** 20 categories in `crates/ai/src/executor/self_test.rs`; none exercises tool
    discovery through tiering (`search_tools` then `request_tools`), event delivery to a subscriber, or the
    refusal messages (R8). Verified: yes by category list. Med, S-M.
28. **Provenance-authorised agent effects (ADR-088, Proposed, deferred).** Ambient session tier still
    decides what an agent may do; #628 (whole-tree git mutations at Write tier) is a live instance.
    Verified: yes. Med-high (safety), L.

### D. Shell and harness

29. **Copied shell text padding (#630, #1231).** `crates/shell/src/text.rs:87` already trims blank cells
    and `terminal.rs:685` joins logical lines, with commits on 2026-11-24 and 2026-12-08, yet #1231 is open
    and says the padding persists. Either a path bypasses `logical_lines` or the issue is stale. Verified:
    unclear. Med, S once reproduced.
30. **Shell select captures only the viewport (#629)** and mouse selection wrong when scrolled back
    (#595). The 12-08 commit says the scrolled-back case is addressed; #629 not re-checked. Med, S.
31. **`process-run` blocks the editor (#1056, yielding variant).** Open since 11-28. Med, M.
32. **Headless idle behaviour (#816 watchdog ERROR logs forever, #968 e2e measures boot).** Low for UI,
    med for the long-running agent host. S.
33. **Test harness leaks into user config (#1019: `mae --test` ignores `-q`, loads the user's init.scm),
    #1094/#1095 (errors escaping `guard`, failed init.scm bleeding into the next load).** Med, S each.

## 3. Top 10 across groups

1. **Item 1+2: make editor-side events real (producers for `buffer_edit`/`buffer_open`, mtime/watch
   reload).** One mechanism closes the largest single MAE-traffic compensation (332 `revert-buffer`), gives
   agents push, and costs mostly wiring because the protocol side exists.
2. **Item 3 (R1) attach the KB watcher at startup.** A small fix to a defect that makes every file-backed KB
   stale after a restart, and that a tool description contradicts.
3. **Item 17+21 (#623, #641) a working approval path for Write-tier MCP calls.** An agent that cannot edit
   through MAE will keep editing on disk, which feeds item 2; needs a human-controlled ceiling per #16.
4. **Item 22 (R7) a short, generated "asking MAE" section in the initialize instructions.** Cheapest lever
   on cause 5, one file.
5. **Item 18 (#735, #800, R6) ratchet the tool list on use, not only on size.** Agents cannot call what the
   client's search never lists.
6. **Item 16 (#984) agent-edit provenance on buffers.** Trust and review for the human side of the peer
   model; today `:w` can write unreviewed agent edits.
7. **Item 15 audit residue, starting with data-loss class (#577, #593, #569).** Daily-use correctness the
   daemon work never touched; the issues are 4 months old.
8. **Item 20 (#840 and parity gaps).** An agent writing a note into the wrong KB is silent corruption of
   organisation, not an error.
9. **Item 25 decide the embedded agent (#946, ADR-046/049) and the Ollama epic.** The decision is free;
   leaving it open keeps two surfaces half-maintained.
10. **Item 7+8 (#83 popup, #84 themes).** Visible, long-promised UI items, both small, both documented as
    open and both silently deprioritised for months.

## 4. Suspected but not verified

- #570: `parse_key_seq` has an `M-` branch; whether S- and M-<named> are fixed needs a run of the key
  parser against the 18 listed bindings. The issue may be closable.
- #1231 vs the 12-08 shell commit: cannot tell from reading whether a remaining path pads.
- #593 (`git-commit` never commits): command is registered (`commands.rs:1115`); behaviour not traced.
- #629 (select captures viewport only): not re-read after the 12-08 change.
- Whether the editor ever emits `cursor_move`/`diagnostics` through a path other than the one grep found
  (for example a macro-generated or dynamic dispatch). A grep for the enum variants finds none, so
  treat item 1 as high-confidence but check with a live `notifications/subscribe` before building.
- ADR-051 phase state versus ROADMAP.md:631 (item 26), and ADR-073's status (#633 says it reads Proposed
  while built; ADR-119 retired the live view, so this may be moot).
- The effort-split table counts commits that touch a path, including merge-queue and bulk-format
  commits; the ratio is reliable, the absolute values are not a measure of lines or hours.
- GUI-only items (10-12) were not run; impact for the current user is inferred from open-issue age
  and the absence of any commits, not from use.
