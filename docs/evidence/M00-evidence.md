# M00 evidence (REQ-TEST evidence format)

All entries: **fixture/local**, not live provider tests. Host: macOS 27.2.1 (Darwin 27.2.0) arm64.
Toolchain: rustc/cargo 1.99.1, Python 3.13.18 (uv 0.13.15), dotnet 10.0.405, Swift 6.4.4 / Xcode 27.3,
protoc 37.0, buf 1.76.0, gitleaks 8.30.1, just 1.59.0. Full matrix: `toolchain-matrix.json`. Commit: see `git log` (first commit).

| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-REPO-001 | REQ-REPO-001 | `just ci` (generated bindings are git-ignored; `buf lint`) | PASS | `buf breaking` skipped until first commit exists |
| AT-REPO-002 | REQ-REPO-002 | `just probe` → exit 0, matrix written | PASS | macOS only; no fresh-host run; Windows not run |
| AT-REPO-003 | REQ-REPO-003 | `bash scripts/test_secret_scan.sh` → canary detected, tree clean | PASS | working tree only; history scan after first commit |
| AT-TEC-001 | REQ-TEC-001 | `cargo --locked`, `uv sync --frozen`, `RestoreLockedMode` | PASS | not re-verified from a pristine clone |
| AT-TEST-001 | REQ-TEST-001 | `python3 scripts/check_requirements.py` (253/253, status consistent) | PASS | maps IDs, not test coverage |
| AT-TEST-004 | REQ-TEST-004 | evidence format separates fixture/live | PASS | no live tests exist yet |
| AT-SECPOL-001 | REQ-SECPOL-001 | `docs/security/INTAKE.md` | PASS | contact channel owner-pending; no external access enabled |
| AT-COM-002 (M01, early) | REQ-COM-002 | `cargo test -p jarvis-domain` | NOT_RUN as M01 gate | 20 fixture cases pass locally; M01 gate also needs transport |
| AT-DEV-001/003 | REQ-DEV-001/003 | — | BLOCKED | needs Windows host and CI runners |
| AT-TEST-005, AT-CONTRIB-001/002 | — | — | BLOCKED | needs remote with protected main |

Raw output of the local gate: `m00-just-ci.log` (exit status 0 on the last line).

## CI (GitHub, private repo)
| run | job | status |
|---|---|---|
| 49492963802 | gate on macos-latest (hosted) | PASS (fixture/local, arm64 runner) |
| 49492963802 | ubuntu / windows / macos-native | FAIL (workflow install errors, fixed in design) |
| 49493628516 | windows+macos hosted | NOT STARTED — Actions billing/spending limit |
| 49496228669 | macos-gate on self-hosted jarvis-mac | PASS (macOS arm64 only; Windows not run) |
| AT-CONTRIB-003 | REQ-CONTRIB-003 | `bash scripts/test_release_policy.sh` | PASS | local key, macOS only; SBOM Rust+Python only |
| AT-TEST-003 (partial) | REQ-TEST-003 | `bash scripts/audit.sh` clean; chrono (RUSTSEC-2026-0543 unmaintained) replaced by `time` | NOT_RUN as a gate | negative/injection/egress tests need M01 |

## M01 slice 1 (local, real PostgreSQL 17.12, macOS arm64)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-RUN-001 | REQ-RUN-001 | `cargo test -p jarvis-domain` (64 transition pairs) | PASS | table proposed (C-009) |
| AT-CORE-001 (store level) | REQ-CORE-001 | `cargo test -p jarvis-store` (10 tests) | NOT_RUN as requirement | no authn/authz/gRPC yet |
