#!/usr/bin/env bash
# REQ-TEST-003: dependency vulnerability scan across Rust, Python and .NET. Fails on any finding.
set -euo pipefail
cd "$(dirname "$0")/.."
(cd core && cargo audit --deny warnings)
tmp="$(mktemp)"; trap 'rm -f "$tmp"' EXIT
(cd services && uv export --frozen --all-packages --no-emit-workspace --format requirements-txt -o "$tmp" >/dev/null)
pip-audit -r "$tmp" --no-deps --disable-pip
for proj in apps/windows/tests/*/; do
    # Windows-only projects (WinUI, DirectX) are never restored on macOS/Linux: say so, do not fail silently.
    if [ ! -f "$proj/obj/project.assets.json" ]; then
        echo "skip: $proj not restored on this host (Windows-only project), not audited on this host"
        continue
    fi
    out="$(cd "$proj" && dotnet list package --vulnerable --include-transitive 2>&1)" || { echo "$out"; exit 1; }
    echo "$out" | grep -qiE "non contiene pacchetti vulnerabili|no vulnerable packages" || { echo "$out"; exit 1; }
done
echo "ok: no known vulnerabilities (Rust, Python, .NET)"
