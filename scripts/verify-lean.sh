#!/bin/sh
# mae-verify's Lean twin (ADR-123): build it and its proofs, check the proofs
# rest on Lean's standard axioms only, and hold the Rust kernel to the twin's
# accept set.
#
#   scripts/verify-lean.sh build    lake build: the twin, its proofs, the checker
#   scripts/verify-lean.sh axioms   refuse sorry and any non-standard axiom
#   scripts/verify-lean.sh diff     Rust kernel vs Lean twin on the same cases
#
# Needs `lake` on PATH (Lean 4.36.0, the version lean-toolchain pins).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
LEAN_DIR="$ROOT/shared/verify/lean"
CARGO=${CARGO:-cargo}

build() {
  (cd "$LEAN_DIR" && lake build && lake build maeverify-check)
}

axioms() {
  out=$(cd "$LEAN_DIR" && lake env lean Axioms.lean)
  printf '%s\n' "$out"
  n=$(printf '%s\n' "$out" | grep -c -e 'depends on axioms' -e 'does not depend on any axioms' || true)
  if [ "$n" -lt 5 ]; then
    echo "verify-lean: expected an axiom report for each of the 5 theorems, got $n" >&2
    exit 1
  fi
  bad=$(printf '%s\n' "$out" \
    | sed -n 's/.*depends on axioms: \[\(.*\)\].*/\1/p' \
    | tr ',' '\n' | sed 's/^ *//; s/ *$//' \
    | grep -v -x -e propext -e Classical.choice -e Quot.sound || true)
  if [ -n "$bad" ]; then
    echo "verify-lean: the proofs rest on non-standard axioms: $(printf '%s' "$bad" | tr '\n' ' ')" >&2
    exit 1
  fi
  echo "verify-lean: standard axioms only"
}

diff_test() {
  exe="$LEAN_DIR/.lake/build/bin/maeverify-check"
  if [ ! -x "$exe" ]; then
    echo "verify-lean: $exe is missing; run '$0 build' first" >&2
    exit 1
  fi
  (cd "$ROOT" && MAE_VERIFY_LEAN="$exe" "$CARGO" test -p mae-verify lean_twin -- --ignored --nocapture)
}

case "${1:-}" in
  build) build ;;
  axioms) axioms ;;
  diff) diff_test ;;
  *) echo "usage: $0 build|axioms|diff" >&2; exit 2 ;;
esac
