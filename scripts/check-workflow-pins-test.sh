#!/bin/sh
# check-workflow-pins.sh refuses every unpinned shape in the fixture, line by
# line, and accepts the pinned ones.
set -eu
cd "$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"

check=./scripts/check-workflow-pins.sh
fixtures=tests/fixtures/workflow-pins
fail=0

rc=0
out=$("$check" "$fixtures/unpinned.yml") || rc=$?
if [ "$rc" -ne 1 ]; then
  echo "FAIL: the unpinned fixture exited $rc, expected 1"
  fail=1
fi
want=$(grep -n 'BAD' "$fixtures/unpinned.yml" | grep -E '^[0-9]+: +(- |uses:)' | cut -d: -f1)
got=$(printf '%s\n' "$out" | cut -d: -f2)
if [ "$want" != "$got" ]; then
  echo "FAIL: refused lines differ from the lines marked BAD"
  printf 'marked:\n%s\nrefused:\n%s\n' "$want" "$got"
  fail=1
fi

if ! "$check" "$fixtures/pinned.yml"; then
  echo "FAIL: the pinned fixture was refused"
  fail=1
fi

rc=0
"$check" "$fixtures/no-such-file.yml" 2>/dev/null || rc=$?
if [ "$rc" -ne 2 ]; then
  echo "FAIL: a missing file exited $rc, expected 2"
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "PASS: check-workflow-pins"
