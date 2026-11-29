#!/bin/sh
# Fail if any curve25519-dalek build in the given target directories selected
# its AVX-512 backend (RUSTSEC-2026-0620).
#
# Why this exists: deny.toml ignores RUSTSEC-2026-0620 for curve25519-dalek
# 4.1.3, which has no fixed 4.x release. That ignore is only true while no
# build of ours compiles the affected backend. The advisory's conditions:
#   - 4.0-4.1.3: built on a NIGHTLY rustc, which makes the crate's build
#     script emit `cfg(nightly)` next to the default `simd` backend, and then
#     selected at run time on a CPU with avx512ifma + avx512vl;
#   - 4.2.0-5.0.0-rc.1: `--cfg curve25519_dalek_backend="unstable_avx512"`;
#   - 5.0.0: backend `avx512`, picked from compile-time target features or set
#     by `--cfg`.
# Each build script writes the cfgs it chose into its `output` file, so this
# reads what the compiler was actually told, not what the flags look like.
#
# Allowed: `serial`, `fiat`, and `simd` (AVX2) without `cfg(nightly)`. A build
# whose output names no backend at all is a failure too, since it cannot be
# shown to be safe.
#
# Usage: scripts/check-dalek-backend.sh TARGET_DIR...
#   e.g. scripts/check-dalek-backend.sh target daemon/target
# Exit 0: every build found is on an allowed backend. Exit 1: one is not, or
# no curve25519-dalek build was found at all (a check over nothing proves
# nothing). Exit 2: usage.
set -u

if [ "$#" -eq 0 ]; then
    echo "usage: $0 TARGET_DIR..." >&2
    exit 2
fi

found=0
bad=0
list=$(mktemp "${TMPDIR:-/tmp}/dalek-outputs.XXXXXX") || exit 2
trap 'rm -f "$list"' EXIT

for dir in "$@"; do
    if [ ! -d "$dir" ]; then
        echo "check-dalek-backend: no such directory: $dir" >&2
        bad=1
        continue
    fi
    # <target>/<profile>/build/... and <target>/<triple>/<profile>/build/...
    find -H "$dir" -path '*/build/curve25519-dalek-*/output' -type f >>"$list"
done

while IFS= read -r out; do
    found=$((found + 1))
    backends=$(sed -n 's/^cargo:rustc-cfg=curve25519_dalek_backend="\([^"]*\)"$/\1/p' "$out" | sort -u | tr '\n' ' ')
    nightly=no
    if grep -qx 'cargo:rustc-cfg=nightly' "$out"; then
        nightly=yes
    fi
    verdict=ok
    if [ -z "$backends" ]; then
        verdict="no backend recorded"
    fi
    for b in $backends; do
        case "$b" in
            serial | fiat) ;;
            simd)
                if [ "$nightly" = yes ]; then
                    verdict="simd with cfg(nightly): the AVX-512 code of 4.x is compiled"
                fi
                ;;
            *) verdict="backend $b" ;;
        esac
    done
    if [ "$verdict" = ok ]; then
        echo "ok   ${backends}nightly=$nightly  $out"
    else
        echo "FAIL $verdict  $out" >&2
        bad=1
    fi
done <"$list"

if [ "$found" -eq 0 ]; then
    echo "check-dalek-backend: no curve25519-dalek build found under: $*" >&2
    exit 1
fi
if [ "$bad" -ne 0 ]; then
    echo "check-dalek-backend: FAILED, see above (RUSTSEC-2026-0620)" >&2
    exit 1
fi
echo "check-dalek-backend: $found build(s), none on an AVX-512 backend"
