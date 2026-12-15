#!/bin/sh
# Refuse a release whose binaries were built from a modified tree.
#
# Each binary given reports its build in `--version` as `<version> (<sha>)`,
# and its build script appends `-dirty` when a TRACKED file differed from the
# commit at build time (crates/mae/build.rs, daemon/build.rs). A release
# build must come from exactly the tagged tree, so `-dirty` fails it, and so
# does `unknown` (no git at build time: nothing says which tree it was).
#
# Every Linux release from at least v0.14.122 to v0.14.285 shipped a `-dirty`
# mae-daemon (#839, #1015, #1117): the ADR KB build rewrote the tracked
# assets/mae-adr.cozo.sha256 (its store is not byte-reproducible) between the
# editor's build and the daemon's. That file is gone: the repository now pins
# the store's content digest (ADR-059 Amendment 1).
#
# Usage: scripts/check-clean-stamp.sh BINARY...
# Runs each with `--version` under an empty, throwaway HOME, so no binary can
# read or write the runner's configuration while it answers.
set -eu

if [ "$#" -eq 0 ]; then
    echo "usage: $0 BINARY..." >&2
    exit 2
fi

home=$(mktemp -d 2>/dev/null || mktemp -d -t stamp)
trap 'rm -rf "$home"' EXIT INT TERM

failed=0
for bin in "$@"; do
    if [ ! -x "$bin" ]; then
        echo "::error::$bin: not an executable file"
        failed=1
        continue
    fi
    out=$(HOME="$home" XDG_CONFIG_HOME="$home/config" XDG_DATA_HOME="$home/data" \
        XDG_CACHE_HOME="$home/cache" XDG_RUNTIME_DIR="$home/run" \
        "$bin" --version 2>&1 | head -n 1) || true
    case "$out" in
        *-dirty\)*)
            echo "::error::$bin was built from a modified tree: $out"
            failed=1
            ;;
        *"(unknown)"*)
            echo "::error::$bin does not say which tree it was built from: $out"
            failed=1
            ;;
        *"("[0-9a-f]*")"*)
            echo "clean: $bin: $out"
            ;;
        *)
            echo "::error::$bin: no build stamp in its --version: $out"
            failed=1
            ;;
    esac
done
exit "$failed"
