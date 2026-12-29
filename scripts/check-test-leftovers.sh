#!/bin/sh
# check-test-leftovers.sh — run a command and fail if it left anything behind.
#
# The command gets a fresh, empty TMPDIR. The check fails if
#   * anything is still in that TMPDIR afterwards,
#   * a new /tmp/mae* entry appeared (paths a test hardcoded, past TMPDIR), or
#   * `git status --porcelain` is not empty (so start from a clean tree).
#
# A running editor or daemon creates /tmp/mae* too: stop it first, or read the
# reported names before blaming the command.
#
# Usage:
#   scripts/check-test-leftovers.sh cargo nextest run -p mae-make
#   scripts/check-test-leftovers.sh make test
#
# Exit: the command's own status if it failed, else 1 on a leftover, else 0.

set -eu

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <command> [args...]" >&2
    exit 2
fi

list_tmp_mae() {
    find /tmp -maxdepth 1 -name 'mae*' 2>/dev/null | sort
}

# Directly under /tmp, not under the caller's TMPDIR: a Unix socket path has to
# stay under about 100 bytes.
work="$(mktemp -d /tmp/leftovers.XXXXXX)"
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM
mkdir "$work/tmp"
list_tmp_mae > "$work/before"

set +e
TMPDIR="$work/tmp" "$@"
cmd_rc=$?
set -e

list_tmp_mae > "$work/after"
in_tmpdir="$(find "$work/tmp" -mindepth 1 -maxdepth 2 | sed "s|^$work/tmp/||")"
new_tmp="$(comm -13 "$work/before" "$work/after")"
tree=""
if command -v git >/dev/null 2>&1 && git rev-parse --git-dir >/dev/null 2>&1; then
    tree="$(git status --porcelain)"
fi

left=0
report() {
    [ -n "$2" ] || return 0
    printf '\ncheck-test-leftovers: %s:\n%s\n' "$1" "$2" >&2
    left=1
}
report "left in TMPDIR" "$in_tmpdir"
report "new in /tmp" "$new_tmp"
report "git status is not clean" "$tree"

[ "$cmd_rc" -eq 0 ] || exit "$cmd_rc"
exit "$left"
