#!/usr/bin/env bash
# Attach the macOS assets to a release that is already published, and add their digests to its
# SHA256SUMS. Run by release.yml's `attach-macos` job once `build-macos-arm` succeeds, so a release
# never waits on a macOS runner.
#
#   scripts/release-attach-macos.sh TAG REPO DIR
#
# DIR holds the two macOS assets. Needs `gh` (authenticated through GH_TOKEN) and `sha256sum`.
# Safe to re-run: earlier macOS lines are replaced, and every other published line is kept
# byte for byte, which is checked before anything is uploaded.
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 TAG REPO DIR" >&2
  exit 2
fi
tag=$1 repo=$2 dir=$3
assets=(MAE-macos-aarch64.zip mae-macos-aarch64.tar.gz)
# A line naming one of the assets, as sha256sum writes it: 64 hex digits, two spaces, the name.
mac_line='^[0-9a-f]{64}  (MAE-macos-aarch64\.zip|mae-macos-aarch64\.tar\.gz)$'

cd "$dir"
for f in "${assets[@]}"; do
  [ -s "$f" ] || { echo "missing or empty: $f" >&2; exit 1; }
done

gh release download "$tag" --repo "$repo" --pattern SHA256SUMS --output SHA256SUMS.published --clobber
[ -s SHA256SUMS.published ] || { echo "the release has an empty SHA256SUMS" >&2; exit 1; }

for f in "${assets[@]}"; do
  sha256sum "$f" | tee "$f.sha256"
done

# Every published line that is not a macOS line, then the macOS lines.
{ grep -v -E "$mac_line" SHA256SUMS.published || true; cat "${assets[@]/%/.sha256}"; } > SHA256SUMS

# The published lines must survive unchanged, and the new manifest must verify what is here.
diff <(grep -v -E "$mac_line" SHA256SUMS.published || true) <(grep -v -E "$mac_line" SHA256SUMS)
[ "$(grep -c -E "$mac_line" SHA256SUMS)" -eq "${#assets[@]}" ]
sha256sum -c --ignore-missing SHA256SUMS

# The assets first, then the manifest that lists them.
gh release upload "$tag" --repo "$repo" --clobber "${assets[@]}" "${assets[@]/%/.sha256}"
gh release upload "$tag" --repo "$repo" --clobber SHA256SUMS

# Read it back: the published manifest is the one written here.
gh release download "$tag" --repo "$repo" --pattern SHA256SUMS --output SHA256SUMS.readback --clobber
cmp SHA256SUMS SHA256SUMS.readback
echo "attached ${assets[*]} to $tag; SHA256SUMS has $(grep -c . SHA256SUMS) lines"
