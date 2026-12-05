# B13: the floors view at full granularity, a usability check

ADR-122 Amendment 4, B13. B11 collapses a region to a count when its targets would be too close to
click. How close is "too close" is provisional until people have used the view on an estate at full
granularity. This protocol is how that is checked and how the threshold is fixed. It is a human test
in the form of ADR-121 D13: a documented protocol whose timings never gate.

**Two values here are the owner's to decide, not this document's:** the stated success rate and the
decision rule. Both are proposed below and marked.

## What is varied

One thing: the collapse clearance, `collapseClearance` (a host option, changed per task with
`setCollapseClearance(k)`, no remount). Two targets are told apart when their centres are at least
`k × HIT + 1 px` apart on one screen axis. `HIT` is 22 px.

| Variant | k | Centres at least | Reads as |
|---|---|---|---|
| A | 0.5 | 12 px | today's rule: more is drawn, closer together |
| B | 0.75 | 17.5 px | between |
| C | 1.0 | 23 px | a whole target apart: more collapses, more zooming |

The participant is not told which variant a task runs at.

## The instrument

Everything is in `shared/site/web/floors`, built as `dist/b13.js`.

- **The estate:** `scaleEstate()`, seed 1. Four rooms of six racks, 2U servers on each rack's switch
  through the rack's patch panel, a host per server with one to five VMs, a core switch per room.
  About 245 nodes on the physical floor and 770 on the hosts floor. It is seeded with the noise a
  real estate has: a few uplinks only the switch states, and one patch position per room claimed
  twice. Every name is invented; it carries no address.
- **The tasks:** `tasks(model, {seed: 1, count: 12})`, the two kinds alternating. Each answer is read
  from the estate's rows and panels directly, not from the view, so a defect in the view shows as a
  wrong answer rather than as a task that agrees with it.

  | Kind | Question (en) | Answered by | Crosses |
  |---|---|---|---|
  | uplink | "VM 2-4-03a: on which switch port is the uplink of the server it runs on?" | the switch and its port, picked on the switch's faceplate | hosts → physical → data link |
  | panel | "Panel 1-3, position 5: which server is patched through it?" | the server, selected in the view | physical, via the faceplate |

  In D13's terms: the audience is the people who run the infrastructure; the purpose of an uplink
  task is tracing a VM to its cable, and of a panel task finding what a patch position carries; the
  target is the answer above; the source is the estate's seed and the task seed. A position two
  connections claim is never asked about, since it has no one answer.
- **The schedule:** `assign(tasks, place)`, where `place` is the participant's place in the schedule
  (0, 1, 2, …). It is a Latin square: each participant runs four tasks at each variant, and across
  three consecutive participants every task runs at every variant once. Learning over a session is
  spread across the variants the same way.
- **The log:** `createLog({participant, shape, taskSeed, startedAt})`. It holds the participant code,
  the estate's shape, the task seed, the start time, and per task its id, variant, outcome (right,
  wrong, skipped) and time in milliseconds. It holds no name and nothing the participant typed. It
  stays in the browser until the organiser downloads it as JSON.

## Participants

- **Three to five, chosen by the owner,** from the people who would use the map. Three is the least
  that covers the Latin square once.
- **Each gets a code the owner assigns,** letters, digits and hyphens, at most eight (`P1`, `P2`, …).
  The page refuses anything else. Which person holds which code is kept by the owner only, never in
  the log, the repository or an issue.
- Each is told what the session is for, that the view is being tested and not them, that they can
  stop at any time, and that only the code and the timings are kept.

## A session

1. **Where.** Real sessions run in mae-web's app, on its test-only session route, which loads
   `scaleEstate()` and draws the task strip. Rehearsals run on the dry-run page:
   `npm run dry-run` in `shared/site/web/floors` builds one HTML file that opens from `file://`.
2. **Setup.** A display at least 1366 × 768, a mouse, the light theme (the dry-run page pins it, so
   the stimulus does not vary by machine), the participant's language (`?lang=es` on the dry-run page).
   The organiser enters the code, the place in the schedule, task seed 1, 12 tasks and the three
   clearances in order (`0.5, 0.75, 1`, the default). A single clearance runs every task at it.
3. **Practice, not kept.** Two tasks on the dry-run page with task seed 99 at clearance `0.5`, with the
   organiser answering questions: how to orbit and zoom, double-click or Shift+Enter to open a
   faceplate, picking a cell, selecting a node, Answer and Skip.
4. **The tasks.** Twelve, about 20 minutes. The organiser does not help. A participant may skip at
   any time; the organiser suggests it after three minutes on one task. A skip counts as a failure.
5. **After.** The page shows a per-variant summary; the organiser downloads the log, and asks two
   open questions (what was hard; where did you look first), noted without names.

## Measures

Per variant, pooled over participants:

- **Success:** right answers over tasks run. A wrong answer and a skip both fail.
- **Skips**, separately, since a skip says the participant could not find a way, and a wrong answer
  that they found the wrong thing.
- **Median time of the right answers.** Descriptive only; never a pass mark (D13: timings never gate).

With three to five participants each variant has 12 to 20 tasks. That is enough to see whether a
variant works or fails badly, not to measure a rate closely: 13 right of 16 (81%) is consistent
with a true rate from about 57% to 93% (Wilson interval, 95%). The check is that the design is
usable; it is not a precise measurement.

## The stated success rate (owner's decision)

**Proposed: 80% per variant, pooled.** A variant below it is not usable at full granularity as
built.

## The decision rule (owner's decision)

**Proposed:**

1. Of the variants that meet the success rate, fix the one with the lowest median time.
2. If two are within 10% of each other in median time, fix the smaller clearance, which draws more
   before it collapses.
3. If none meets the rate, nothing is fixed: the clearance stays at 0.5 (provisional), and the result
   is recorded as evidence against drawing this many nodes per floor at once. The prior art Amendment
   4 cites points next to per-device and per-group maps instead of one global map.
4. **Held out (D13):** the rule is applied to task seed 1's results. Before the value is recorded as
   fixed, one more session with the chosen clearance alone, on task seed 2, must meet the success
   rate. It
   judges the choice and never re-tunes it.

## Reporting

The result goes in ADR-122, under Amendment 4's as-built notes: per variant the tasks, right, wrong,
skipped and median time, the participant count, the decision and the held-out result. Counts only:
no code, no log and no quote goes in the repository. The logs stay with the owner.
