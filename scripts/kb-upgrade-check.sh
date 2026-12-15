#!/bin/sh
# The upgrade check: the BASE build's store, then the HEAD build's first start
# and next pass, over the synthetic KB of mae_kb::upgrade_probe, once per event.
#
#   scripts/kb-upgrade-check.sh BASE_PROBE HEAD_PROBE
#
# Prints exactly one JSON line on stdout ({"ok":..,"events":[..]}); everything
# else goes to stderr. Exit 0 ok, 1 a check failed, 2 a step could not run.
# Every step of one event uses the same directory: a store's records are keyed
# by absolute path, and a check at a moved path never reaches the fast path.
set -u
base=$1 head=$2
work=$(mktemp -d "${TMPDIR:-/tmp}/kb-upgrade.XXXXXX") || exit 2
trap 'rm -rf "$work"' EXIT
ok=true out=""
for ev in none delete-hidden delete-scratch; do
  dir="$work/$ev/kb" store="$work/$ev/kb.sqlite"
  mkdir -p "$work/$ev"
  "$head" fixture --dir "$dir" >&2 || exit 2
  "$base" seed --dir "$dir" --store "$store" >&2 || exit 2
  line=$("$head" check --dir "$dir" --store "$store" --event "$ev")
  rc=$?
  # 0 ok, 1 the check failed; anything else (a usage error, a panic, a
  # crash) or no JSON line means the check could not run.
  case $rc in 0|1) ;; *) exit 2 ;; esac
  [ -n "$line" ] || exit 2
  [ $rc -eq 0 ] || ok=false
  out="$out${out:+,}$line"
done
printf '{"ok":%s,"events":[%s]}\n' "$ok" "$out"
[ "$ok" = true ]
