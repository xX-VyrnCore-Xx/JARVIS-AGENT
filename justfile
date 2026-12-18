# JARVIS task runner. Every recipe is deterministic and installs nothing (REQ-REPO-002).
set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Detect prerequisites; writes docs/evidence/toolchain-matrix.json. Exit 1 if any is missing.
probe:
    python3 scripts/probe_toolchain.py

# Generate git-ignored Python bindings from contracts/proto.
gen-py:
    cd services && uv sync --all-packages --frozen && uv run --all-packages python ../scripts/gen_contracts_py.py

contracts:
    cd contracts && buf lint
    # Breaking-change gate (AT-COM-001): compare against the last committed baseline when one exists.
    if git rev-parse --verify -q HEAD >/dev/null && git cat-file -e HEAD:contracts/buf.yaml 2>/dev/null; then \
        cd contracts && buf breaking --against '../.git#subdir=contracts'; \
    else echo "buf breaking: no committed baseline yet (skipped)"; fi

rust:
    cd core && cargo fmt --all -- --check
    cd core && cargo clippy --workspace --all-targets --locked -- -D warnings
    cd core && cargo test --workspace --locked

# Benchmark of the registered dataset (validation only; the sealed test split is never scored here). Fails on a regression versus the last recorded run.
bench:
    cd core && cargo run -q --locked -p jarvis-eval -- bench --registry ../eval/registry --name jarvis-mixed --history ../eval/history --check > /dev/null

# Deterministic evaluation gate: fails when a critical security case regresses (REQ-EVAL-003).
eval:
    cd core && cargo run -q --locked -p jarvis-eval -- run ../eval --out ../docs/evidence/eval-report.json > /dev/null

python: gen-py
    cd services && uv run --all-packages ruff check . ../scripts
    cd services && uv run --all-packages ruff format --check . ../scripts
    cd services && uv run --all-packages pytest -q

dotnet:
    # Test first: it restores and generates the protobuf types that the format check needs on a clean clone.
    cd apps/windows/tests/Jarvis.Contracts.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Contracts.Tests && dotnet format --verify-no-changes --no-restore
    # Device transport (identity, pinning, pairing) and its command-line device; both build warnings-as-errors.
    cd apps/windows/tests/Jarvis.Transport.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Transport.Tests && dotnet format --verify-no-changes --no-restore
    cd apps/windows/tests/Jarvis.Domain.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Domain.Tests && dotnet format --verify-no-changes --no-restore
    cd apps/windows/tests/Jarvis.Presence.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Presence.Tests && dotnet format --verify-no-changes --no-restore
    cd apps/windows/src/Jarvis.Cli && dotnet build --property:RestoreLockedMode=true
    cd apps/windows/src/Jarvis.Cli && dotnet format --verify-no-changes --no-restore

# Windows only (WinUI 3 needs a Windows host; not part of `ci` so macOS/Linux gates keep working).
windows-app:
    cd apps/windows/tests/Jarvis.Presence.D3D12.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Presence.D3D12.Tests && dotnet format --verify-no-changes --no-restore
    cd apps/windows/tests/Jarvis.Platform.Tests && dotnet test --property:RestoreLockedMode=true
    cd apps/windows/tests/Jarvis.Platform.Tests && dotnet format --verify-no-changes --no-restore
    cd apps/windows/src/Jarvis.App && dotnet build -p:Platform=x64 --property:RestoreLockedMode=true
    cd apps/windows/src/Jarvis.App && dotnet format --verify-no-changes --no-restore

windows-setup:
    # Signed setup wizard in the temp folder (Windows only, needs Inno Setup; not part of ci).
    powershell -NoProfile -ExecutionPolicy Bypass -File apps/windows/packaging/build-installer.ps1

swift:
    # Formatting and lint of hand-written Swift (generated bindings are excluded and checked by gen_swift_contracts --check).
    cd apps/macos && swift format lint --strict -r --configuration .swift-format JarvisClientKit/Sources JarvisClientKit/Tests JarvisApp/Sources JarvisContracts/Tests
    cd apps/macos/JarvisContracts && swift test
    cd apps/macos/JarvisClientKit && swift test
    # The app target itself: a compile error here used to surface only in the release DMG build, after the merge.
    cd apps/macos/JarvisApp && swift build
    scripts/gen_swift_contracts.sh --check

arch:
    python3 scripts/check_architecture.py
    bash scripts/test_policies.sh
    python3 scripts/check_threat_model.py

reqs:
    python3 scripts/check_requirements.py

audit:
    bash scripts/audit.sh

# Signed-release policy self-test (needs the local minisign key; not part of `ci`).
release-check:
    bash scripts/test_release_policy.sh

secrets:
    bash scripts/test_secret_scan.sh

# Full local gate (REQ-TEST-005). `swift` runs only on macOS; `dotnet` WinUI projects need Windows.
ci: probe arch reqs contracts rust eval bench python dotnet audit secrets
    @if [ "$(uname)" = "Darwin" ]; then just swift; fi
