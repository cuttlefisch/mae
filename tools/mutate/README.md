# mae-mutate

Declared, re-runnable mutation checks. A test that guards a mechanism must be
shown to fail without that mechanism; the mutants that show it are committed
next to the code, in `mutants/<area>.toml`, and this tool applies them one at a
time and judges each.

It does not invent mutants (cargo-mutants does that, and cannot express "this
exact guard, negated, must fail this exact test"). Every mutant is written by
the author of the guard it breaks.

## Format

Runners are defined once, in `mutants/runners.toml`:

```toml
[runner.daemon]
workspace = "daemon"                     # cwd, relative to the repository root
build = ["cargo", "nextest", "run", "--no-run", "{targets}", "-E", "{filter}"]
test  = ["cargo", "nextest", "run", "{targets}", "-E", "{filter}"]
targets = []                             # default; a mutant may override
caught = ["FAIL [", "TIMEOUT ["]         # any of these in the output: caught
count = ["{n} tests run", "{n} test run"]  # summed; the control needs > 0
queue_class = "rust-enlace"              # optional, default "rust"
# optional: unviable (compile-error markers), rebuilt (default "Compiling "),
# retry_on_kill (default 1)
```

`{targets}` is replaced by zero or more arguments; `{filter}` is substituted
wherever it appears, and `test` must use it.

**Scheme tests** have their own runner, `scheme`: it builds the `mae` binary
and runs `mae --test FILE --clean --test-timeout 300 --test-filter NAME`. Hermetic (no user
config, init.scm, data or daemon), so a verdict depends on the tree alone;
`targets` is the one `.scm` test file, `filter` a substring of the test's
`group > step` name, and a TAP `not ok` or `Bail out!` line is a catch. Its stale-build check
is off, because `scheme/lib` is read at run time: a mutant of a module embedded
in the binary needs a runner with `rebuilt` set. Example:
`mutants/scheme-assertions.toml`.

Every marker (`caught`, `count`, `unviable`, `rebuilt`) is matched against the
command's output with ANSI escape sequences removed, so `CARGO_TERM_COLOR=always`
(set in CI) does not hide them. The log keeps the output as written.

Each area file holds its mutants:

```toml
[[mutant]]
id = "ws-outbound/no-base64-factor"      # unique and stable: the --only key
runner = "daemon"
filter = "test(outbound)"                # the tests that must fail
targets = ["--lib"]                      # optional
ref = "ADR-099 A2"                       # optional
equivalent = ""                          # non-empty = why it cannot be caught; listed, not run
[[mutant.edit]]                          # one or more, in order; several files allowed
file = "daemon/src/ws/mod.rs"
find = '''let base64 = max_document_bytes.div_ceil(3).saturating_mul(4);'''
replace = '''let base64 = max_document_bytes;'''
```

Each `find` must occur exactly once in the file, as the mutant's earlier edits
leave it. Name a mutant for what the mutation does, neutrally.

## Commands

```sh
make mutate-check                         # anchors, ids, runners, filters; runs no cargo
make mutate ARGS="--since origin/main"    # the mutants touched by this branch
make mutate ARGS="--area hub-verify"      # one area
make mutate ARGS="--only a/x,a/y"         # these ids, always re-run
make mutate ARGS="--shard 2/4"            # a deterministic quarter, by id
make mutate ARGS="--only a/x --no-schemata"  # build each mutant alone
```

`mae-mutate list [selection]` prints the selected ids without running anything.
`--since REF` selects the mutants whose edited files changed in
`REF...HEAD` or in the working tree, and every mutant of a changed list file
(all of them, if `runners.toml` changed).

`make mutate-require` (`mae-mutate require --base REF`, default
`origin/main`) checks that a branch changing a **guarded** source file adds or
changes a mutant in it. The guarded paths are prefixes listed in
`mutants/guarded.toml`: KB ingest, and the rows the daemon's stores hold. A
changed non-test `.rs` file under one of them needs a `[[mutant]]` that is new
or changed since the merge-base (in what it edits, runs or must catch; a new
`ref` alone does not count), is not marked equivalent, and has an edit in one
of those files. A change that needs no mutant (a read-only query, a doc comment) instead adds
an `[[exemption]]` to `mutants/exemptions.toml` for each changed guarded file:
the file, and a reason of 40 or more characters saying what the change does and
why no stored data can go wrong. An exemption, like a mutant, counts only when
it is new in the branch, so an old one never excuses a later change.
Otherwise the command exits 1 and names the files. CI runs it
on every pull request. It came from the #1262 review: a stored-data PR claimed
eleven declared mutants and committed none. It does not run the mutant; that
is `make mutate ARGS="--only <id>"`, or the `mutation` label.

A run:

1. restores any file a killed run left mutated (from the journal);
2. refuses to start if a file a mutant edits has uncommitted changes;
3. runs each distinct (runner, targets, filter) on the healthy code: it must
   pass and run at least one test, or the run stops;
4. judges every mutant that wraps from one build per cargo runner (mutant
   schemata, below);
5. for each other mutant, journals the originals, applies the edits, builds
   (timed), then tests (timed), and restores. A build that recompiled nothing
   is rebuilt once after its files' mtimes are bumped, and never judged on a
   stale binary;
6. prints and records each verdict as it is known.

Verdicts: `caught`, `SURVIVED`, `unviable` (did not compile), `no-result`
(killed with no marker, after one retry). The summary is
`N of N caught; survivors: [...]`, then the other classes, the build and test
time totals, and the slowest mutants. The exit code is non-zero on any
survivor, unviable, no-result or failed control.

State lives in the git directory (`mae-mutate/`: journal, lock, results,
logs), never in the tree. A rerun skips ids already recorded on the same code
(HEAD, working-tree diff and untracked files outside `mutants/`, plus the
mutant's and runner's own definitions); a verdict recorded on other code runs
again. `--fresh` forgets every result; `--only` always re-runs what it names.

## Mutant schemata

Building each mutant alone recompiles its crate once per mutant: a daemon PR's
15 mutants took 16.9 minutes of building (#1247). Instead, for each cargo
runner (`rebuilt` set), every mutant that can be wrapped is applied at once,
each behind a runtime switch, and built once per target set. The switch is a
file in the state directory (`schemata-active`) naming the one mutant on; each
wrapper holds its path, so a child process started with a cleared environment
still sees it. Then:

- with every switch off, each (targets, filter) must pass and run a test, or
  nothing is judged from that build and its mutants build alone;
- each mutant is judged by its tests alone, with its switch on. The build time
  is shared across them in the results.

A wrapper replaces the smallest syntax node enclosing the mutant's change (the
part of the anchor its replacement does not share), chosen so that switched
off it is the original node and switched on the file reads, and groups,
exactly as the mutant applied alone would. `src/schemata.rs` states the rules
and the one inherent difference (a temporary inside a wrapped node is dropped
at the end of the wrapper). A mutant builds alone when its change is outside
every wrappable node, when its wrapper does not compile (found from the
compiler's error locations; the rest are rebuilt without it), or when its file
would not parse. `make mutate-check` reports how many wrap and why the rest
do not. `--no-schemata` builds every mutant alone.

## The queue

Every build and test runs under a prefix. By default it is
`trabajo <queue_class> mae:mutants:<area> --` when `trabajo` is on `PATH`, and
nothing otherwise. `MUTATE_QUEUE=off` disables it (CI does); `MUTATE_PREFIX`
replaces it, with `{class}` and `{area}` filled in, e.g.
`MUTATE_PREFIX="systemd-run --user --scope -q -p MemoryMax=6G env CARGO_BUILD_JOBS=2"`.

Do not run the tool itself inside a queued job. `trabajo` asks Slurm for a job
step, and inside a job that step is placed in the enclosing job, whose CPUs and
memory the tool already holds, so it waits until the job's time limit with no
output. A `run` inside a Slurm job (`SLURM_JOB_ID` set) with the default prefix
is refused before anything runs; run the tool outside the queue (it queues its
own steps), or set `MUTATE_QUEUE=off` to run every step in the enclosing job.

## Hung tests

A mutant can make a guarding test hang rather than fail. Every nextest
runner's test command passes `--profile mutate`, defined in each workspace's
`.config/nextest.toml` with `slow-timeout = { period = "60s", terminate-after =
5 }`: nextest counts from when the test starts (time waiting in the queue does
not count), kills the test's process group after five minutes, and reports
`TIMEOUT [`, which the runners read as caught. The `scheme` runner passes
`mae --test` a `--test-timeout` instead: a watchdog thread ends the run as TAP
`Bail out!` (exit 1) even when a test loops in the VM without yielding, and
`Bail out!` reads as caught. `tests/checks.rs` holds every runner to one of
the two. A control run that times out is a failed control.

## Cadence

- Each change that adds a guard adds its mutants to the area's list, in the
  same change.
- Between review rounds: `--since` the base branch.
- Once before merge: the full list, locally, or by adding the `mutation`
  label to the pull request.
- CI: `--check` on every pull request; every list, sharded, nightly
  (`.github/workflows/mutation.yml`).

The tool's own guards are in `mutants/tools-mutate.toml`, caught by its tests
(`make mutate-test`).
