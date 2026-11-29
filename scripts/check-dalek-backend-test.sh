#!/bin/sh
# Fixture tests for scripts/check-dalek-backend.sh: each case writes the
# build-script `output` file a curve25519-dalek build would leave, then checks
# the verdict. Includes the case no local build can produce on a stable rustc:
# 4.x built on nightly (`cfg(nightly)` with the `simd` backend).
#
# Usage: scripts/check-dalek-backend-test.sh   (exit 0 = all cases pass)
set -u

here=$(cd "$(dirname "$0")" && pwd)
check="$here/check-dalek-backend.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/dalek-test.XXXXXX") || exit 2
trap 'rm -rf "$work"' EXIT

failures=0
n=0

# fixture NAME SUBPATH LINE... : one build output under $work/NAME/SUBPATH
fixture() {
    name=$1
    sub=$2
    shift 2
    d="$work/$name/$sub"
    mkdir -p "$d"
    : >"$d/output"
    for line in "$@"; do
        printf '%s\n' "$line" >>"$d/output"
    done
}

# expect WANT NAME : WANT is pass or fail
expect() {
    want=$1
    name=$2
    n=$((n + 1))
    if "$check" "$work/$name" >/dev/null 2>&1; then got=pass; else got=fail; fi
    if [ "$got" = "$want" ]; then
        echo "ok $n - $name: $want"
    else
        echo "not ok $n - $name: wanted $want, got $got"
        failures=$((failures + 1))
    fi
}

bits='cargo:rustc-cfg=curve25519_dalek_bits="64"'
simd='cargo:rustc-cfg=curve25519_dalek_backend="simd"'
dir='debug/build/curve25519-dalek-0123456789abcdef'

fixture simd-stable "$dir" "$bits" "$simd"
expect pass simd-stable

fixture serial-nightly "$dir" "$bits" 'cargo:rustc-cfg=nightly' 'cargo:rustc-cfg=curve25519_dalek_backend="serial"'
expect pass serial-nightly

fixture fiat "$dir" "$bits" 'cargo:rustc-cfg=curve25519_dalek_backend="fiat"'
expect pass fiat

# 4.0-4.1.3 on a nightly rustc: the AVX-512 code is compiled and picked at run time.
fixture simd-nightly "$dir" "$bits" 'cargo:rustc-cfg=nightly' "$simd"
expect fail simd-nightly

# 5.0.0: what its build script writes when it selects AVX-512.
fixture avx512 "$dir" "$bits" "$simd" 'cargo:rustc-cfg=curve25519_dalek_backend="avx512"'
expect fail avx512

fixture unstable-avx512 "$dir" "$bits" 'cargo:rustc-cfg=curve25519_dalek_backend="unstable_avx512"'
expect fail unstable-avx512

fixture no-backend "$dir" "$bits"
expect fail no-backend

mkdir -p "$work/empty"
expect fail empty

# One good build does not hide a bad one, and a target-triple layout is found.
fixture mixed "$dir" "$bits" "$simd"
fixture mixed 'x86_64-unknown-linux-musl/release/build/curve25519-dalek-fedcba9876543210' "$bits" 'cargo:rustc-cfg=nightly' "$simd"
expect fail mixed

fixture triple-ok 'x86_64-unknown-linux-musl/release/build/curve25519-dalek-fedcba9876543210' "$bits" "$simd"
expect pass triple-ok

echo "1..$n"
if [ "$failures" -ne 0 ]; then
    echo "check-dalek-backend-test: $failures of $n case(s) failed" >&2
    exit 1
fi
