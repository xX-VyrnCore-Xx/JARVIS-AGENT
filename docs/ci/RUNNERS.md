# CI runners (ADR-026)

GitHub-hosted minutes for the private repo are exhausted (confirmed 2026-12-15: run 49493628516 failed with "job was not started because ... spending limit"; no hosted job can start). The compliant, free options are:
1. **Self-hosted runners on hardware the owner controls** (chosen). Self-hosted runner use does not consume
   GitHub-hosted minutes. This is not quota evasion: no extra accounts, no public repo, no abuse of free tiers.
2. Wait for the monthly quota reset (fallback for hosted `ubuntu`/`windows` jobs).

Rejected: making the repo public, creating throwaway accounts/orgs to multiply quotas, third-party paid CI (FREE_ONLY).

## Runners

| Label set | Host | Purpose | Status |
|---|---|---|---|
| `self-hosted, macOS, ARM64, jarvis` | owner's Mac (runner v2.339.0, name `jarvis-mac`, dir `~/actions-runner-jarvis`) | Rust/Python/.NET/buf/gitleaks gate + Swift + Xcode (macOS client) | ONLINE 2026-12-15; runs as the owner's own user, started manually (`./run.sh`), not a service — deviates from the dedicated-user rule below |
| `self-hosted, Windows` | Windows 11 VM (e.g. VMware Fusion ARM or x64 host) | .NET, WinUI 3 / Windows App SDK, DirectX (M03) | NOT AVAILABLE — needs a Windows VM/host |

## Security rules (runner = remote-code-execution surface on the owner's machine)
* Private repo only; "Require approval for all outside collaborators" and no fork-PR execution.
* Workflows use `permissions: contents: read`; no secrets are exposed to PR jobs; no deploy credentials in M00.
* Run the runner as a dedicated unprivileged user (macOS: separate standard account); never as admin/root.
* Ephemeral/clean workspace each run (`_work` wiped); the gate installs nothing (REQ-REPO-002).
* Windows runner inside a VM with snapshot rollback and no shared folders.

## Setup (macOS) — see scripts/setup_runner_macos.sh; registration token is entered by the owner, never stored.

## Evidence
* Run 49492963802 (hosted, commit a3834fa) — job `core-and-services (macos-latest)` **succeeded** (`just ci` green on GitHub-hosted macOS). ubuntu/windows/macos-native jobs failed on workflow install bugs, since removed. Windows `just ci` has never passed.
* Run 49496228669 (self-hosted `jarvis-mac`, commit 310c77d): `macos-gate` (`just ci`) **succeeded**.
