#!/usr/bin/env bash
# Negative self-tests for two gates (AT-ARC-001, AT-ARC-004, AT-COM-001): each gate must REJECT a
# deliberately broken copy of the repository, and accept the pristine one. Nothing real is modified.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# ---- architecture gate ------------------------------------------------------------------------
mkdir -p "$tmp/arch/core" "$tmp/arch/apps"
cp -R core/crates "$tmp/arch/core/crates"
export JARVIS_ROOT="$tmp/arch"
python3 scripts/check_architecture.py >/dev/null || { echo "FAIL: pristine copy rejected" >&2; exit 1; }

expect_reject() { # name
    if python3 scripts/check_architecture.py >/dev/null 2>&1; then
        echo "FAIL: architecture gate accepted: $1" >&2
        exit 1
    fi
    echo "ok: architecture gate rejects $1"
}

# provider SDK / HTTP client in the domain crate
cp "$tmp/arch/core/crates/jarvis-domain/Cargo.toml" "$tmp/domain.bak"
python3 - "$tmp/arch/core/crates/jarvis-domain/Cargo.toml" <<'PY'
import sys, pathlib
p = pathlib.Path(sys.argv[1]); t = p.read_text()
p.write_text(t.replace("[dependencies]", '[dependencies]\nreqwest = "0.12"', 1))
PY
expect_reject "an HTTP client in the domain crate"
cp "$tmp/domain.bak" "$tmp/arch/core/crates/jarvis-domain/Cargo.toml"

# dependency cycle: domain -> store (store already depends on domain)
python3 - "$tmp/arch/core/crates/jarvis-domain/Cargo.toml" <<'PY'
import sys, pathlib
p = pathlib.Path(sys.argv[1]); t = p.read_text()
p.write_text(t.replace("[dependencies]", '[dependencies]\njarvis-store = { path = "../jarvis-store" }', 1))
PY
expect_reject "a dependency cycle"
cp "$tmp/domain.bak" "$tmp/arch/core/crates/jarvis-domain/Cargo.toml"

# embedded web shell in a native app tree
mkdir -p "$tmp/arch/apps/windows"
printf '<Project><ItemGroup><PackageReference Include="electron" /></ItemGroup></Project>\n' >"$tmp/arch/apps/windows/App.csproj"
expect_reject "an embedded web shell in a native app"
rm -f "$tmp/arch/apps/windows/App.csproj"
python3 scripts/check_architecture.py >/dev/null
unset JARVIS_ROOT

# ---- contract compatibility gate ----------------------------------------------------------------
mkdir -p "$tmp/base" "$tmp/new"
cp -R contracts/buf.yaml contracts/proto "$tmp/base/"
buf breaking "$tmp/base" --against "$tmp/base" >/dev/null || { echo "FAIL: identical contracts flagged" >&2; exit 1; }

expect_break() { # name sed-expression file
    rm -rf "$tmp/new" && mkdir -p "$tmp/new" && cp -R contracts/buf.yaml contracts/proto "$tmp/new/"
    sed -i.bak "$2" "$tmp/new/proto/jarvis/v1/$3"
    if buf breaking "$tmp/new" --against "$tmp/base" >/dev/null 2>&1; then
        echo "FAIL: contract gate accepted: $1" >&2
        exit 1
    fi
    echo "ok: contract gate rejects $1"
}
expect_break "a changed field number" 's/string aggregate_id = 9;/string aggregate_id = 19;/' common.proto
expect_break "a changed field type" 's/uint64 expected_revision = 5;/string expected_revision = 5;/' common.proto
expect_break "a removed field" '/string aggregate_id = 9;/d' common.proto
expect_break "a removed enum value" '/DEPENDENCY_STATE_DEGRADED = 3;/d' health.proto
# An additive change is allowed.
rm -rf "$tmp/new" && mkdir -p "$tmp/new" && cp -R contracts/buf.yaml contracts/proto "$tmp/new/"
sed -i.bak 's/string aggregate_id = 9;/string aggregate_id = 9;\n  string extra_note = 99;/' "$tmp/new/proto/jarvis/v1/common.proto"
buf breaking "$tmp/new" --against "$tmp/base" >/dev/null || { echo "FAIL: additive change rejected" >&2; exit 1; }
echo "ok: contract gate accepts an additive change"
