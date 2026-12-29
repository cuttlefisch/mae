#!/bin/sh
# prune-build-artifacts.sh — remove superseded cargo build artifacts.
#
#   scripts/prune-build-artifacts.sh [-n] [-d DAYS] [-q]
#
#     -n  dry run — report what would be removed, delete nothing
#     -d  minimum age in days (default 7)
#     -q  quiet — totals only
#
# Cargo never garbage-collects. A version bump (every MAE release), a toolchain,
# feature or profile change gives each affected crate a NEW hash-suffixed set of
# files and leaves the previous one behind.
#
# HOW IT DECIDES. A "unit" is every file in deps/ (or a directory in build/)
# carrying one hash. Units are grouped by crate name, artifact type (rlib, rmeta,
# proc-macro, binary; build script or its output) and, for a registry crate, its
# version. A unit is removed only if BOTH:
#   1. a newer unit exists in the same group (the newest is always kept), and
#   2. every file in it is older than DAYS.
# Its .fingerprint/ entry goes with it, so cargo never believes a removed unit is
# still built. incremental/ is a pure cache and goes by age alone.
#
# It runs while holding cargo's own locks on the profile directory, and skips a
# directory where one is taken, so it is safe beside a running build. Cargo
# 1.98 holds .cargo-lock shared and .cargo-build-lock and .cargo-artifact-lock
# exclusive; earlier releases hold only .cargo-lock. All three are taken.
#
# WHAT IT CANNOT KNOW. Cargo does not record when a unit was last used. Two
# current variants of one crate (two feature sets, say `-p x` and `--workspace`)
# look like old and new; the older one, once past DAYS, is removed and cargo
# rebuilds it the next time it is asked for. That costs time, never correctness.
#
# Only directories under a target dir that carries cargo's CACHEDIR.TAG are
# touched; symlinks are not followed. POSIX sh plus perl (for flock, which macOS
# has no command for): CLAUDE.md principle #13.

set -eu

DAYS=7
DRY=0
QUIET=0
PROFILE=

usage() {
    sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

while [ $# -gt 0 ]; do
    case "$1" in
        -n) DRY=1; shift ;;
        -q) QUIET=1; shift ;;
        -d) [ $# -ge 2 ] || usage; DAYS="$2"; shift 2 ;;
        --locked) [ $# -ge 2 ] || usage; PROFILE="$2"; shift 2 ;; # internal
        -h|--help) usage ;;
        *) echo "unknown argument: $1" >&2; usage ;;
    esac
done

case "$DAYS" in
    ''|*[!0-9]*) echo "error: -d expects a whole number of days, got '$DAYS'" >&2; exit 2 ;;
esac

size_kb() {
    # reads one path per line
    tr '\n' '\0' | xargs -0 du -sk 2>/dev/null | awk '{s+=$1} END {printf "%d", s+0}'
}

# deps/: prints the files of every removable unit.
stale_deps() {
    dir=$1
    {
        # O: files past the age threshold. V: a .d file's registry version.
        # F: every entry, newest first.
        find "$dir" -mindepth 1 -maxdepth 1 -mtime "+$DAYS" | sed 's|.*/|O |'
        find "$dir" -mindepth 1 -maxdepth 1 -name '*.d' -exec awk '
            FNR == 1 { done = 0 }
            !done && match($0, /registry\/src\/[^\/]+\/[^\/]+\//) {
                v = substr($0, RSTART, RLENGTH - 1); sub(/.*\//, "", v)
                f = FILENAME; sub(/.*\//, "", f); print "V " f " " v; done = 1
            }' {} +
        # shellcheck disable=SC2012 # only ls orders by age portably; cargo names have no spaces
        ls -1At "$dir" | sed 's/^/F /'
    } | awk '
        function hash_of(name,   base) {
            base = name; sub(/\..*/, "", base)
            if (!match(base, /-[0-9a-f]+$/) || RLENGTH != 17) return ""
            return substr(base, RSTART + 1)
        }
        $1 == "O" { old[$2] = 1; next }
        $1 == "V" { h = hash_of($2); if (h != "") version[h] = $3; next }
        {
            name = $2; h = hash_of(name); if (h == "") next
            if (!(h in stem)) {
                order[++n] = h
                s = name; sub(/\..*/, "", s); sub(/-[0-9a-f]+$/, "", s); sub(/^lib/, "", s)
                stem[h] = s
            }
            ext = name; if (!sub(/^[^.]*\./, "", ext)) ext = ""
            rank = 0
            if (ext == "rlib") rank = 5
            else if (ext == "so" || ext == "dylib" || ext == "dll") rank = 4
            else if (ext == "rmeta") rank = 3
            else if (ext == "" || ext == "exe" || ext == "wasm") rank = 2
            if (rank > type[h]) type[h] = rank
            files[h] = files[h] name "\n"
            if (!(name in old)) young[h] = 1
        }
        END {
            for (i = 1; i <= n; i++) {
                h = order[i]
                group = stem[h] SUBSEP type[h] SUBSEP version[h]
                if (group in newest) { if (!young[h]) printf "%s", files[h] }
                else newest[group] = h
            }
        }' | sed "s|^|$dir/|"
}

# build/: prints every removable unit directory.
stale_build() {
    dir=$1
    seen=" "
    # shellcheck disable=SC2045 # newest first, as above
    for name in $(ls -1At "$dir"); do
        unit="$dir/$name"
        if [ ! -d "$unit" ] || [ -L "$unit" ]; then continue; fi
        stem=${name%-*}
        if [ -e "$unit/out" ] || [ -e "$unit/output" ]; then group="run:$stem"; else group="script:$stem"; fi
        case "$seen" in
            *" $group "*)
                [ -n "$(find "$unit" ! -mtime "+$DAYS" | head -n 1)" ] || echo "$unit" ;;
            *) seen="$seen$group " ;;
        esac
    done
}

# One profile directory, with cargo's locks held by our parent.
if [ -n "$PROFILE" ]; then
    list=$(mktemp "${TMPDIR:-/tmp}/mae-prune.XXXXXX")
    trap 'rm -f "$list"' EXIT
    [ ! -d "$PROFILE/deps" ] || stale_deps "$PROFILE/deps" >>"$list"
    [ ! -d "$PROFILE/build" ] || stale_build "$PROFILE/build" >>"$list"
    if [ -d "$PROFILE/incremental" ]; then
        find "$PROFILE/incremental" -mindepth 1 -maxdepth 1 -mtime "+$DAYS" >>"$list"
    fi
    n=$(wc -l <"$list" | tr -d ' ')
    kb=0
    if [ "$n" -gt 0 ]; then
        kb=$(size_kb <"$list")
        if [ "$DRY" -eq 0 ]; then
            sed -n 's/.*-\([0-9a-f]\{16\}\)\(\.[^/]*\)\{0,1\}$/\1/p' "$list" | sort -u |
                while read -r h; do rm -rf "$PROFILE"/.fingerprint/*-"$h"; done
            tr '\n' '\0' <"$list" | xargs -0 rm -rf
        fi
    fi
    echo "$n $kb"
    exit 0
fi

command -v perl >/dev/null 2>&1 || {
    echo "error: perl is required to take cargo's build lock; nothing removed" >&2
    exit 1
}

SELF="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)/$(basename -- "$0")"
cd "$(dirname -- "$SELF")/.."

human() {
    awk -v k="$1" 'BEGIN {
        if (k > 1048576) printf "%.1f GB", k/1048576;
        else if (k > 1024) printf "%.1f MB", k/1024;
        else printf "%d KB", k;
    }'
}

total_kb=0
total_n=0
flags="-d $DAYS"
[ "$DRY" -eq 0 ] || flags="$flags -n"

for tag in $(find . -name CACHEDIR.TAG -type f 2>/dev/null | sort); do
    tdir="$(dirname "$tag")"
    # target/<profile> and target/<triple>/<profile>.
    for fp in $(find "$tdir" -mindepth 2 -maxdepth 3 -type d -name .fingerprint | sort); do
        pdir="$(dirname "$fp")"
        rc=0
        # shellcheck disable=SC2086 # $flags is two or three plain words
        out=$(perl -MFcntl=:flock -e '
            my $dir = shift;
            my @held;
            for my $lock (map { "$dir/$_" } qw(.cargo-lock .cargo-build-lock .cargo-artifact-lock)) {
                open(my $f, ">>", $lock) or die "cannot open $lock: $!\n";
                flock($f, LOCK_EX | LOCK_NB) or exit 75;
                push @held, $f;
            }
            exit(system(@ARGV) == 0 ? 0 : 1);
        ' "$pdir" sh "$SELF" $flags --locked "$pdir") || rc=$?
        if [ "$rc" -eq 75 ]; then
            echo "Skipped ${pdir#./}: a cargo build holds its lock." >&2
            continue
        fi
        [ "$rc" -eq 0 ] || { echo "error: pruning ${pdir#./} failed" >&2; exit 1; }
        n=${out% *}
        kb=${out#* }
        [ "$n" -gt 0 ] || continue
        total_n=$((total_n + n))
        total_kb=$((total_kb + kb))
        [ "$QUIET" -eq 1 ] || printf '  %-46s %5s items  %s\n' "${pdir#./}" "$n" "$(human "$kb")"
    done
done

if [ "$total_n" -eq 0 ]; then
    echo "No superseded build artifacts older than ${DAYS}d."
elif [ "$DRY" -eq 1 ]; then
    echo "Would reclaim $(human "$total_kb") across $total_n superseded items older than ${DAYS}d (dry run)."
else
    echo "Reclaimed $(human "$total_kb") across $total_n superseded items older than ${DAYS}d."
fi
