#!/usr/bin/env bash
# REQ-CONTRIB-003 / REQ-DEV-004: reproducible source artifact + SBOM + checksums + minisign signature.
# Usage: scripts/release.sh <tag>   (tree must be clean; the tag must exist)
set -euo pipefail
cd "$(dirname "$0")/.."
tag="${1:?usage: release.sh <tag>}"
[ -n "${JARVIS_SELFTEST:-}" ] || { git diff --quiet && git diff --cached --quiet; } || { echo "dirty tree" >&2; exit 1; }
git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "tag $tag not found" >&2; exit 1; }
key="${JARVIS_SIGNING_KEY:-$HOME/.jarvis/signing/minisign.key}"
out="dist/$tag"; rm -rf "$out"; mkdir -p "$out"
git archive --format=tar --prefix="jarvis-$tag/" "$tag" | gzip -n >"$out/jarvis-$tag-source.tar.gz"
(cd core && cargo cyclonedx --format json --spec-version 1.5 --all >/dev/null 2>&1) || { echo "cyclonedx failed" >&2; exit 1; }
for f in core/crates/*/*.cdx.json; do mv "$f" "$out/sbom-rust-$(basename "$f")"; done
(cd services && uv export --frozen --all-packages --no-emit-workspace --format cyclonedx1.5 -o "../$out/sbom-python.cdx.json" >/dev/null 2>&1)
# Drop the two volatile SBOM fields (random serial number, build timestamp) so the SBOMs are reproducible.
python3 - "$out" <<'PY'
import glob, json, sys
for f in glob.glob(sys.argv[1] + "/sbom-*.json"):
    d = json.load(open(f)); d.pop("serialNumber", None); d.get("metadata", {}).pop("timestamp", None)
    open(f, "w").write(json.dumps(d, indent=1, sort_keys=True) + "\n")
PY
for extra in ${JARVIS_EXTRA_ARTIFACTS:-}; do cp "$extra" "$out/"; done
(cd "$out" && shasum -a 256 -- * >SHA256SUMS)
minisign -S -s "$key" -x "$out/SHA256SUMS.minisig" -m "$out/SHA256SUMS" -c "jarvis $tag" >/dev/null
echo "release artifacts in $out"
