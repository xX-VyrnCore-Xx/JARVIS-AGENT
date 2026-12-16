# JARVIS for Windows — foundations

Status: **foundations only**. There is no WinUI 3 application yet, and nothing in this folder has been built or run on Windows.
The development host so far is macOS (see `docs/IMPLEMENTATION_STATUS.md`).

## What exists

| Project | Target | What it is | Verified |
|---|---|---|---|
| `src/Jarvis.Transport` | `net10.0` (any OS) | Generated gRPC clients from `contracts/proto`; device identity (self-signed P-256 certificate); at-rest protection (DPAPI on Windows, 0600 file elsewhere); `PinnedChannel` = TLS 1.3 mutual authentication with the Core's certificate pinned by SHA-256, no CA; pairing (`Pair`, `RevokeSelf`) | unit tests on macOS (`tests/Jarvis.Transport.Tests`, 10 pass, 1 Windows-only skipped) |
| `src/Jarvis.Cli` | `net10.0` | `jarvis-device pair|revoke`: a command-line device on the same transport | built; the end-to-end test against the real Core listener is `core/crates/jarvis-core/tests/remote.rs::the_dotnet_device_transport_pairs_with_the_real_core_and_is_pinned` — **skipped on macOS** (see below) |
| `src/Jarvis.Domain` | `net10.0` | UI-independent logic ported from the macOS ClientKit: link state machine, presence derivation, conversation replica + outbox, endpointer, transcript cleaning, playback gate with barge-in, section capabilities | `tests/Jarvis.Domain.Tests`: 21 pass on macOS |
| `tests/Jarvis.Contracts.Tests` | `net10.0` | contract fixtures round trip | passes |

## Hard constraint found while building this

The Core accepts **TLS 1.3 only**. .NET's TLS stack has no TLS 1.3 on macOS, and Windows 10's SChannel has none either (Windows 11 /
Server 2022, build 20348+, does). Consequences:

* the end-to-end pairing test cannot run on this Mac; it reports `SKIPPED` rather than pass, and must be run on Windows 11 or Linux
  (`cargo test -p jarvis-core --test remote the_dotnet`);
* the Windows client requires **Windows 11**. Supporting Windows 10 would need a decision (a TLS 1.2 mode, or an application-level
  secure channel) and an ADR; nothing was relaxed.

## What is not here (and why)

* `Jarvis.App` (WinUI 3, XAML, MVVM), `Jarvis.Presence`/DirectX 12 rendering, WASAPI voice, Windows Hello, a Windows service +
  user-session agent split (REQ-WIN-001..005): they need the Windows App SDK and a Windows host to build and launch; adding
  unbuilt code would be a claim nobody checked. They follow once a Windows 11 machine or CI runner is available.
* MSIX packaging and signing.

## Suggested next steps on a Windows 11 host

1. `dotnet test apps/windows/tests/Jarvis.Transport.Tests` (the DPAPI test runs there).
2. Run the Core with `--remote-listen <ip>:<port> --identity-dir <dir>` and pair with `jarvis-device pair ...`.
3. Create `Jarvis.App` (WinUI 3) on top of `Jarvis.Transport`, then `Jarvis.Domain` (state/view models) and `Jarvis.Presence`.
