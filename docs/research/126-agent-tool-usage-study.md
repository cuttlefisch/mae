# Why AI agents reach for the shell instead of MAE: a study of real sessions

Evidence for the agent-surface work that follows (ADR-126, to be written from §6). Gathered
2026-12-14 against `main` at 62a325b4 (0.14.304), with the running editors on 0.14.296.

Two companion documents build on it:
- `126-event-driven-refresh-prior-art.md`: how Emacs, org-roam and magit keep buffers and caches
  fresh, MAE's gaps against them, and a proposed event model.
- `126-editor-and-agent-backlog-audit.md`: the editor and agent work that stalled while the daemon
  took most of the effort, ranked.

**The question.** AI agents (Claude Code, connected to MAE over the MCP shim) working on MAE-backed
projects were seen grepping for names, ids and links where MAE should answer. Is that because:
- MAE's tools are missing or give poor results;
- agents can't find or call them;
- agents are never told when to use them?

The answer is all three. The largest single cause is a fourth: **MAE cannot see most of the
data the agents are asking about.**

## 1. Method

Four independent sources. Each can contradict the others, and §5 says where they disagree.

1. **Transcript mining.** Every Claude Code transcript modified in the 14 days before the study, from
   10 sessions across 4 projects (2026-11-03 → 2026-12-14). Tool calls were counted by name. Shell
   commands were classified by regular expression, and counts only were kept; no content was extracted.
   The four projects:
   - **A**: a large private documentation KB (org notes plus project-local scripts);
   - **B**: infrastructure-as-code with an org KB;
   - **C**: the browser client;
   - **D**: MAE itself, in git worktrees.
2. **Self-report.** Each of the four live sessions was asked for concrete cases. For each case: what
   it wanted, what it ran instead, and why not MAE, given as one cause code:
   - (a) didn't know a tool existed;
   - (b) poor results;
   - (c) refused;
   - (d) MAE can't see the data;
   - (e) shell/CLI friction;
   - (f) habit or a cheaper path.
3. **Probing as an agent.** The same tasks run through the MCP tools from a fresh Claude Code
   session, with every answer compared with a grep of the same tree.
4. **Code reading,** to confirm the mechanism behind every probe result before calling it a cause.

## 2. What agents actually did

**Volume.** 121,400 tool calls in all:
- **95,744 shell commands**;
- **845 calls to MAE's MCP tools**;
- 1,707 file reads and 3,546 file edits through the client's own tools.

The client exposed no Grep or Glob tool in these sessions, so every search went through the shell.

**What the 845 MAE calls were.** 724 (86%) manage what the human sees: `execute_command`,
`switch_buffer`, `open_file`, `list_buffers`, `close_buffer`, `window_layout`, `buffer_read`.
- **332 are `revert-buffer`.** An agent edits a file on disk, then tells MAE to reload the buffer
  so the human sees the change. That single compensation is 39% of all MAE traffic.
- 12 are `goto-line`, a command that does not exist. 6 of those failed.

Agents used MAE to *show* things and almost never to *ask* it things. In 14 days:
- `kb_search`: 38 calls; `kb_get`: 32;
- `kb_links_to`, `kb_links_from`, `kb_agenda`, `kb_list`: 0 each;
- `kb_raw_query`: 4 calls, all refused.

**KB-shaped shell queries** are grep/awk/sed over org trees with no write. Per project:

| Intent | A | B | C | D | MAE's nearest tool |
|---|---|---|---|---|---|
| full-text find | 6,400 | 651 | 166 | 1,423 | `kb_search`: ranked, capped, no regex, no file:line |
| line-range read | 2,173 | 165 | 86 | 774 | none (`file_read` has no range) |
| at a git revision | 1,134 | 607 | 754 | 1,065 | none |
| in a worktree or scratch copy | 1,042 | 582 | 1,691 | 2,085 | none |
| id or title lookup | 513 | 14 | 5 | 58 | `kb_get`, `kb_list` |
| property or kind filter | 361 | 10 | 6 | 46 | `kb_agenda` (fixed filters) |
| backlinks | 306 | 9 | 4 | 2 | `kb_links_to` |
| link census | 198 | 7 | 6 | 73 | none |

The classifier is a set of regular expressions (§5), so read the rows as orders of magnitude. Two
rows, revision and worktree, are data no MAE tool can reach today. They are **19% of project A's
KB-shaped queries, 58% of B's, 90% of C's and 57% of D's.**

**Errors that pushed agents back to the shell.** 30 failed MCP calls. The ones that recur:
- `kb_search` refuses a `kb` parameter, which `kb_get` and `kb_links_to` accept;
- `kb_raw_query` is denied at the Shell ceiling;
- `goto-line` is unknown;
- `command_list` refuses a `filter` parameter;
- `kb_get` is asked for ids written in another KB's convention.

## 3. Probing: the same tasks through MAE

Each row was checked against a grep of the same tree.

| Task | MAE's answer | Verdict |
|---|---|---|
| Find the node for a requirement code | Right node ranked first | Good |
| Every place that code is mentioned (grep finds a few hundred files) | Top `limit` nodes, no file:line. Excerpts are each node's first line ("* Decision", "#+begin_quote"), not the match | Wrong shape |
| Who links to that node | Correct: one node more than grep's file count, since a file can hold two linking nodes | Right answer, wrong shape: bare UUIDs, so one grep beats dozens of follow-up `kb_get` calls |
| Count the nodes with Datalog | Denied: Privileged tier | By design (ADR-085), but the denial names no structured alternative |
| Find the backlinks tool from Claude Code | 3 steps: MAE's `search_tools`, then `request_tools`, then the client's own tool search | Hidden |
| Any `search_tools` query | `set_option`'s ~10 kB option list in the results | Pollutes the context |
| Is the KB current with the files on disk? | `kb_sync_status`: `watcher_enabled: true`, `watcher_attached: false` for every registered KB in every running editor | **Stale** |

The last row was confirmed in code. Live watching (`OrgDirWatcher`) is attached only by
`kb_adopt_instance`, which runs on `kb_register` and on a registry change from another process. The
startup load in `crates/mae/src/bootstrap/mod.rs` reads each registered KB from its store, or imports
its org dir, and **never attaches a watcher on either branch**. This has been true since live
watching shipped.

So after any restart, a file-backed KB is blind to edits:
- edits made after the restart reach it only through a manual `kb_reimport`;
- edits made while the editor was down are not picked up at load at all.

`kb_reimport`'s own description says the opposite: that a watching editor already picks up file
edits. Project A's report, "the store lags the working tree mid-edit", is this defect, not a
workflow habit. A neighbouring open issue is #835.

**Which copy of a node MAE serves.** The import and the watcher take every `.org` file under a KB's
registered root. In the largest KB studied, that root holds gitignored scratch copies and agents' git
worktrees, so:
- about 80% of its ids are written in more than one file;
- the node MAE stores is whichever copy the directory walk reached first;
- nothing in a `kb_get` answer says which file that was.

Counted on disk: skipping gitignored and hidden paths would leave four ids duplicated, and would drop
about 17% of ids, all of which exist only in those paths: drafts and branch-only work. The three
smaller file-backed KBs have no excluded files and no duplicates. A live watcher on such a root would
re-ingest every agent's worktree edit over the canonical node, so ingest scope has to be settled
before watching is turned on.

The watcher also loses events. `drain_kb_watchers` drains its whole queue, processes at most
`kb_max_drain_events` (default 100) inside a 50 ms budget, and discards the rest with only a counter
(`crates/core/src/editor/kb_ops/watchers.rs`). A checkout touching a thousand files would leave most
of them unimported.

**What already exists but is invisible.** Project A listed "per-property write" as blocking; it
exists as `kb_set_property`, in the Extended tier. B and C asked for backlinks, which exist as
`kb_links_to`, also Extended. A asked for a hermetic check over a directory: `mae check --kb-dir`
exists, for ADR-121 D6's declared checks.

## 4. Root causes

Ranked by how many shell commands each explains.

1. **Reach: MAE can't see the data.** MAE answers only about registered KBs as last imported.
   Agents work in:
   - git worktrees;
   - at git revisions (`origin/main:`, the staged tree a pre-commit gate checks);
   - in scratch copies and unregistered dirs;
   - in source trees no KB covers.

   This is most of the KB-shaped queries for three of the four projects. Guidance cannot fix it.

2. **Staleness: what MAE can see, it sees late.** With no watcher after a restart, an agent that has
   just edited a note and asks MAE about it gets the old answer. Grepping the working tree is the
   rational choice, and the 332 `revert-buffer` calls are the same gap seen from the display side.

3. **Result shape: grep's answer is more useful.** Agents need the answer in one call, in a form
   they can act on:
   - every exact or regex match with file:line and context;
   - backlinks with titles and files;
   - a line range.

   MAE's KB tools return ranked, capped, id-only or first-line answers, so even a correct answer
   loses to grep.

4. **Discoverability: tools exist that agents can't find.** The client already defers every MCP tool
   behind its own tool search. MAE's Core/Extended tiering (#735, #800) is a second layer that hides
   Extended tools from the client's search, so the KB read tools agents needed were invisible. In
   its replies, cause (a) was project B's most common reason, and it was C's for some of its cases.

5. **Guidance: nobody tells agents when MAE is the better tool.** The MCP `initialize.instructions`
   carry three things: the guidance KB's index (generic development practices), the tiering note
   and the list of KB names. None says which questions MAE answers better than the shell, or which
   it cannot answer. No project's agent instructions mention MAE's tools, and MAE's own CLAUDE.md
   tells agents working outside MAE to use grep.

6. **Scattered tooling.** Projects keep their own generic org mechanics as scripts: link and anchor
   checks of a tree, title and property probes, pre-export lint, the parse of an org file. Each is a
   private org parser, the drift ADR-112 exists to prevent. Two projects independently asked for the
   same tool: a link check of an org tree by path, at any worktree or revision, with no
   registration.

**What is not a cause.** The binding between sessions and editors is correct. Each agent runs in a
terminal of its own editor instance; MAE exports `MAE_MCP_SOCKET` into that terminal, and each shim
is connected to its parent editor (checked with `ss -xp`). Agents are not talking to the wrong MAE.

## 5. Limits of this evidence

- **The classifier is regex over command text.** Some commands match several intents, some match
  none, and editing scripts that merely mention a KB path can be miscounted as queries. It was spot-
  checked by reading random samples in each bucket. The large buckets survive the spot check; rows
  under ~20 are noise.
- **Self-reports are rationalizations after the fact.** Where they could be checked they mostly held,
  and the (a) cases split two ways:
  - the backlinks cases named tools that exist in the Extended tier;
  - two cases were about `kb_search`, which is Core: one agent didn't think of it, and one didn't
    know what it matches. That is cause 5, not cause 4.

  One report was false: "MAE has no per-property write". The tool exists, so this is a
  discoverability failure reported as a missing feature.
- **One user, one team, four projects, 14 days.** Habits learnt when MAE was weaker are in the data,
  and this study cannot separate them from current causes. A re-measurement after the fixes can (§7).
- **Some shell work is correct and should stay there:** JSON and CSV data, secrets, remote hosts,
  build orchestration under resource caps, and daemon administration (principle #16 keeps it off the
  agent surface). The study does not count these against MAE.

## 6. Design requirements

Each traces to a cause in §4.

- **R1 (cause 2).** A registered file-backed KB is watched from startup, and catches up at load on
  changes made while the editor was down. Test: edit a file under a registered KB after a restart; a
  read sees the edit with no re-import. That test fails on today's code.
- **R1b (cause 2).** The watcher never drops an event: what a tick cannot process waits for the next
  one, coalesced by path, and an overflow forces a rescan. Test: rewrite 1,000 files in one burst;
  every one is imported.
- **R1c (cause 2).** Ingest and watching share one scope rule, which skips gitignored and hidden
  paths by default and can be overridden per KB, and `kb_get` names each node's source file. This is
  a stored-data change, so it is measured on copies of real KBs (counts only) before release.
- **R2 (cause 2).** A clean buffer whose file changes on disk reloads by itself, and a dirty one is
  flagged (Emacs's `global-auto-revert-mode`), so agents stop sending `revert-buffer`.
- **R3 (cause 1).** The KB reads take any org tree by path, or a tree at a git revision, hermetically
  and with no registration, through mae-org (ADR-112). They are offered as a shell CLI with JSONL
  output and as MCP tools: search, get, backlinks, a link check and a probe.
- **R4 (cause 3).** KB search has an exhaustive mode:
  - exact or regex matching;
  - every match with file:line and context;
  - excerpts centred on the match.
- **R5 (cause 3).** Backlinks and forward links return title, kind, instance and source file with
  each id. `file_read` takes a line range.
- **R6 (cause 4).** Clients that defer tools themselves get the full set of hand-authored tools
  listed. The read tools agents need are in the default set either way, and `search_tools` results
  carry short descriptions.
- **R7 (cause 5).** The MCP instructions carry a short "asking MAE" section, generated from the tool
  registry so it cannot name a tool that doesn't exist. It covers:
  - which question goes to which tool;
  - what MAE cannot see, and for which questions the shell is right.
- **R8 (causes 3–5).** Refusals teach. An unknown parameter names the closest valid one, and the
  `kb_raw_query` denial names the structured reads that cover the request.
- **R9 (cause 6).** The generic org checks agents keep as scripts become MAE's, behind the one
  parser: link and anchor checks, probes, and pre-export lint. Each project's own rules stay in
  that project.

`kb_raw_query` stays Privileged. ADR-085 raised it because arbitrary Datalog bypasses every
per-tool result filter, AI residency among them, and principle #16 says a control the agent can
reach is not a control. The fix is structured reads that make it unnecessary, not a lower tier.

## 7. How we will know it worked

Re-run the same transcript measurement 14 days after the fixes ship (`kb_*` calls, KB-shaped shell
queries by intent, `revert-buffer` count) and send the same question to the same sessions. The
predictions, stated now so they can fail:
- KB-shaped shell queries on registered KBs fall by more than half;
- `revert-buffer` falls to near zero;
- `kb_links_to` and the exhaustive search are each called more than `kb_search` was in this window.

Queries at a revision or in a worktree move to the path-addressed reads only if R3 ships. If it
doesn't, they stay in the shell, and that row tells us so.
