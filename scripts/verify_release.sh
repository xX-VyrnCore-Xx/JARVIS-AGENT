#!/usr/bin/env bash
# Verify a release directory: signature over SHA256SUMS first (unsigned/forged => reject), then every checksum.
set -euo pipefail
dir="${1:?usage: verify_release.sh <dir>}"
pub="$(dirname "$0")/../release/minisign.pub"
[ -f "$dir/SHA256SUMS.minisig" ] || { echo "REJECT: unsigned release" >&2; exit 2; }
minisign -V -p "$pub" -x "$dir/SHA256SUMS.minisig" -m "$dir/SHA256SUMS" >/dev/null 2>&1 || { echo "REJECT: bad signature" >&2; exit 3; }
(cd "$dir" && shasum -a 256 -c SHA256SUMS >/dev/null 2>&1) || { echo "REJECT: modified artifact" >&2; exit 4; }
echo "ok: release verified"
