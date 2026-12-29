#!/bin/sh
# Every `uses:` in a workflow or composite action names a full commit SHA:
#
#   uses: owner/repo@<40 lowercase hex> # v1.2.3
#
# A tag or branch can be moved to other code; a commit SHA cannot. Local
# actions (`uses: ./…`) are part of this repository and need no pin.
#
# usage: check-workflow-pins.sh [FILE...]
#   no FILE: .github/workflows/ and .github/actions/.
# Exit status: 0 all pinned, 1 something is not, 2 nothing to check.
#
# POSIX sh and POSIX awk (no interval expressions).
set -eu

if [ $# -eq 0 ]; then
  cd "$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
  for f in .github/workflows/*.yml .github/workflows/*.yaml \
    .github/actions/*/action.yml .github/actions/*/action.yaml; do
    if [ -f "$f" ]; then set -- "$@" "$f"; fi
  done
fi
if [ $# -eq 0 ]; then
  echo "check-workflow-pins: no files to check" >&2
  exit 2
fi
for f in "$@"; do
  if [ ! -r "$f" ]; then
    echo "check-workflow-pins: cannot read $f" >&2
    exit 2
  fi
done

if ! awk '
  /^[[:space:]]*#/ { next }
  {
    line = $0
    sub(/[[:space:]]#.*$/, "", line)
    # `uses:` as a key: block style, or inside a `{ … }` mapping.
    if (!match(line, /(^[[:space:]]*(-[[:space:]]+)?|[{,][[:space:]]*)["\047]?uses["\047]?[[:space:]]*:/)) next
    value = substr(line, RSTART + RLENGTH)
    sub(/^[[:space:]]+/, "", value)
    sub(/[[:space:],}].*$/, "", value)
    gsub(/["\047]/, "", value)
    if (value ~ /^\.\//) next
    n = split(value, part, "@")
    if (n == 2 && part[1] ~ /\// && length(part[2]) == 40 && part[2] !~ /[^0-9a-f]/) next
    print FILENAME ":" FNR ": not pinned to a commit SHA: " $0
    bad = 1
  }
  END { exit bad ? 1 : 0 }
' "$@"; then
  exit 1
fi
echo "check-workflow-pins: $# file(s), every action pinned to a commit SHA."
