#!/bin/sh
# A check in CI or in a script must be able to fail. Two shapes cannot, under
# `set -e` (and GitHub's default `bash -e` for every `run:` block):
#
#   ! test -f "$F"        # set -e ignores a command negated with `!`
#   test -f "$F" && echo "OK: present"   # nor a failure before the last `&&`
#
# Both carried on past a planted failure (2026-12: 28 install/uninstall checks
# in ci.yml). Write `test ! -f "$F"` and `test -f "$F"; echo "OK: …"`, or keep
# `&& echo PASS || { …; fail=1; }`, which does fail.
#
# usage: check-checks-can-fail.sh [--self-test] [FILE...]
#   no FILE: the workflows, scripts/*.sh and assets/install.sh.
set -eu

scan() {
  found=0
  hits=$(mktemp)
  for f in "$@"; do
    # A negated command starting a line, unless the line continues a list or
    # an `if`/`while` condition from the line above (`if ! a ||` / `! b; then`).
    if awk -v f="$f" '
      /^[[:space:]]*#/ { next }
      /^[[:space:]]*![[:space:]]/ && last !~ /(\|\||&&|\|)[[:space:]]*$/ {
        print f ":" NR ": " $0 "   <- set -e ignores a command negated with !; use test ! … or if …; then exit 1; fi"
        bad = 1
      }
      { last = $0 }
      END { exit bad ? 1 : 0 }
    ' "$f" >"$hits"; then :; else cat "$hits"; found=1; fi
    # `check && echo OK` with no `||` on the line, or on the next (a `\` line).
    if awk -v f="$f" '
      /^[[:space:]]*#/ { next }
      prev != "" { if ($0 !~ /^[[:space:]]*\|\|/) { print prev; bad=1 } ; prev="" }
      /&&[[:space:]]*echo[[:space:]]+"?(OK|PASS)/ && !/\|\|/ {
        line = f ":" NR ": " $0 "   <- a failure before the last && does not stop set -e; use ; echo"
        if ($0 ~ /\\[[:space:]]*$/) { prev = line } else { print line; bad=1 }
      }
      END { if (prev != "") { print prev; bad=1 } ; exit bad ? 1 : 0 }
    ' "$f"; then :; else found=1; fi
  done
  rm -f "$hits"
  return "$found"
}

self_test() {
  d=$(mktemp -d)
  trap 'rm -rf "$d"' EXIT
  printf '%s\n' 'set -e' '! test -f "$F"' >"$d/negated.sh"
  printf '%s\n' 'test -f "$F" && echo "OK: present"' >"$d/and-echo.sh"
  printf '%s\n' 'test -f "$F" \' '  && echo "PASS: present"' 'echo next' >"$d/and-echo-continued.sh"
  printf '%s\n' 'test ! -f "$F"; echo "OK: removed"' 'if ! grep -q x "$F"; then exit 1; fi' \
    'grep -q x "$F" && echo "PASS: x" || { echo FAIL; fail=1; }' \
    'grep -q x "$F" \' '  && echo "PASS: x" \' '  || { echo FAIL; fail=1; }' \
    'if ! grep -q x "$F" ||' '   ! grep -q y "$F"; then exit 1; fi' >"$d/good.sh"
  for bad in negated and-echo and-echo-continued; do
    if scan "$d/$bad.sh" >/dev/null; then
      echo "self-test: the check passed a planted '$bad'"; exit 1
    fi
  done
  if ! scan "$d/good.sh"; then echo "self-test: the check refused checks that can fail"; exit 1; fi
  echo "self-test: refuses all 3 planted shapes, passes the 5 sound ones"
}

if [ "${1:-}" = --self-test ]; then
  self_test
  exit 0
fi
if [ "$#" -eq 0 ]; then
  # Not this script: its self-test plants both shapes on purpose.
  set --
  for f in .github/workflows/*.yml scripts/*.sh assets/install.sh; do
    [ "$f" = scripts/check-checks-can-fail.sh ] || set -- "$@" "$f"
  done
fi
if scan "$@"; then
  echo "check-checks-can-fail: every check can fail"
else
  echo "check-checks-can-fail: fix the lines above"; exit 1
fi
