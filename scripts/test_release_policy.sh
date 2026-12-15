#!/usr/bin/env bash
# AT-CONTRIB-003: verification detects modified artifacts; unsigned releases are rejected.
set -euo pipefail
cd "$(dirname "$0")/.."
tag="m00-selftest"; tmp=""
git tag -f "$tag" >/dev/null
trap 'git tag -d "$tag" >/dev/null; rm -rf "dist/$tag" ${tmp:+"$tmp"}' EXIT
JARVIS_SELFTEST=1 scripts/release.sh "$tag"
scripts/verify_release.sh "dist/$tag"
tmp="$(mktemp -d)"
cp -R "dist/$tag" "$tmp/mod"; echo x >>"$tmp/mod/jarvis-$tag-source.tar.gz"
! scripts/verify_release.sh "$tmp/mod" 2>/dev/null || { echo "FAIL: modified artifact accepted" >&2; exit 1; }
cp -R "dist/$tag" "$tmp/uns"; rm "$tmp/uns/SHA256SUMS.minisig"
! scripts/verify_release.sh "$tmp/uns" 2>/dev/null || { echo "FAIL: unsigned release accepted" >&2; exit 1; }
cp -R "dist/$tag" "$tmp/forged"; echo "deadbeef  evil" >>"$tmp/forged/SHA256SUMS"
! scripts/verify_release.sh "$tmp/forged" 2>/dev/null || { echo "FAIL: forged checksums accepted" >&2; exit 1; }
echo "ok: modified, unsigned and forged releases rejected"
