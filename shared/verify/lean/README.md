# mae-verify's Lean twin (ADR-123 D5, D6)

The kernel of `shared/verify/src/kernel.rs`, restated in Lean 4 and proved sound. No Mathlib; the
toolchain is pinned in `lean-toolchain`.

```sh
make verify-lean        # build the twin, its proofs and the checker; refuse sorry and odd axioms
make verify-lean-diff   # the Rust kernel and the twin must accept exactly the same certificates
```

Both need `lake` (Lean 4.36.0) on `PATH`. CI runs them when `shared/verify/**` changes.

## What is proved

| File | |
|---|---|
| `Syntax.lean` | values, terms, formulas, selectors and certificates, as `formula.rs` and `cert.rs` |
| `Kernel.lean` | snapshots and the checker `check`: every rule of `kernel.rs` |
| `Semantics.lean` | complete models, a two-valued evaluator written independently of the kernel, and what a *completion* of a snapshot is |
| `Reach.lean` | the evaluator's reachability for `no-path` runs long enough (pigeonhole) |
| `Soundness.lean` | **T1** `check_sound`: if `check` accepts value `b`, the formula has value `b` in every completion |
| `Corollaries.lean` | every snapshot has a completion (so T1 is not vacuous); **consistency**: no snapshot admits certificates for both values; **monotonicity**: a verdict holds in every completion of any refining snapshot |
| `Load.lean`, `Main.lean` | the executable `maeverify-check`: reads the Rust test's JSON cases and answers `accept` or `reject` |

T1 assumes two things of the snapshot, and nothing else:

- **`Completes S M`** is the definition of a completion. It keeps every snapshot object's id, kind,
  ends, known values and known absences. It fills each unknown attribute with any value of any type,
  or with absent. It may add objects only of kinds whose closure claim is not accepted.
- **`S.Wf`**: every edge's ends are objects of the snapshot. The Rust loader guarantees it (it
  resolves ends by id), and the executable checks it (`wfB`, proved to imply `Wf`).
  `Corollaries.lean` shows why it is needed: a dangling end could be filled by an added source.

`closedOk` (whether a closure claim is accepted under the policy) is a parameter of T1. Its
correctness is the evidence's job, not the kernel's.

`Axioms.lean` prints the axioms each theorem rests on. `make verify-lean` fails on anything beyond
`propext`, `Classical.choice` and `Quot.sound`, which is how a `sorry` is caught: `lake build`
passes with only a warning.

## How the two kernels are held together

`shared/verify/src/lean_twin_tests.rs` builds seeded cases from random snapshots and random typed
formulas. The certificates are the prover's, their mutants and the forger's. Each is tried for both
claims, under closure policies and claims chosen to reach every branch of `closure_ok`. Rust's
`check` decides every case, and the twin decides the same case from JSON. Any disagreement fails the
test.

On the commit that added it: 13,686 cases, about 2,800 accepted and 10,900 refused, with no
disagreements. A twin without at-least's distinctness check disagrees on 24 cases. A Rust kernel
whose closure age test is `<` instead of `<=` disagrees on 58. One that accepts an empty closure
basis disagrees on 32.

Golden fixtures (`shared/verify/fixtures/golden/`, ADR-123 D6) are fixed cases with known answers. Each
is a snapshot, a policy and a formula, the verdict ADR-123's semantics give it, and certificates
marked accepted or not. The verdicts and marks were stated from the ADR rather than read off either
kernel. They cover the ADR's adversarial tests and the closure age's inclusive bound.
`golden_tests.rs` holds the prover and the Rust kernel to them, and `lean_twin_meets_every_golden_fixture`
holds the twin to the same marks. Each refusal must be a plain `reject`, never an `error: …`.

## What is not proved

- The Rust kernel itself. It is covered only through the differential test: agreement on sampled
  cases, not a proof.
- The snapshot loader, the JSON and S-expression parsers, the type checker (the Lean checker skips
  it, and the differential test uses well-typed formulas only), and the prover.
- `closure_ok`'s policy, and whether the evidence behind a closure claim is true.
- Whether a requirement's formula says what the framework's text means (ADR-123 D7).
- That a report was gated by this build. `mae-verify run|oscal --lean EXE` sends every pass and fail
  to the checker and keeps only what it accepts (ADR-123 D1, D9); the report records the
  executable's SHA-256, which a reader compares with a build of this tree. The daemon's periodic
  checks run it on every report too (D11), and can pin the build they accept by its SHA-256. The
  editor's surfaces (`kb_verify`, `verify_run`, `(mae verify)`) do not run it, and their reports say
  `rust` alone.
