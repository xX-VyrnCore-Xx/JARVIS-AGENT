# JARVIS for Windows — foundations

Status: **foundations + app shell**. The tests were run on Windows 11 (see `docs/IMPLEMENTATION_STATUS.md`); the WinUI 3 shell only shows navigation and the link banner.

## What exists

| Project | Target | What it is | Verified |
|---|---|---|---|
| `src/Jarvis.Transport` | `net10.0` (any OS) | Generated gRPC clients from `contracts/proto`; device identity (self-signed P-256 certificate); at-rest protection (DPAPI on Windows, 0600 file elsewhere); `PinnedChannel` = TLS 1.3 mutual authentication with the Core's certificate pinned by SHA-256, no CA; pairing (`Pair`, `RevokeSelf`) | unit tests on macOS (`tests/Jarvis.Transport.Tests`, 10 pass, 1 Windows-only skipped) |
| `src/Jarvis.Cli` | `net10.0` | `jarvis-device pair|revoke`: a command-line device on the same transport | built; the end-to-end test against the real Core listener is `core/crates/jarvis-core/tests/remote.rs::the_dotnet_device_transport_pairs_with_the_real_core_and_is_pinned` — **skipped on macOS** (see below) |
| `src/Jarvis.Domain` | `net10.0` | UI-independent logic ported from the macOS ClientKit: link state machine, presence derivation, conversation replica + outbox, endpointer, transcript cleaning, playback gate with barge-in, section capabilities | `tests/Jarvis.Domain.Tests`: 21 pass on macOS |
| `src/Jarvis.App` | `net10.0-windows10.0.22621.0` | WinUI 3 shell: Italian navigation, link banner (`ShellModel`/`ConnectionModel`); unpackaged, Windows App SDK self-contained (no machine-wide runtime needed) | builds with `just windows-app`; launched on Windows 11, window «JARVIS» responding (no UI screenshot taken, no Core connected yet: the banner shows "Connessione in corso") |
| `src/Jarvis.App` chat | — | `ChatView` + `ChatSession` (Domain): history list, offline cache (DPAPI), outbox, same conversations as macOS once paired | Domain tests with a test double; UI inspected only unpaired; **not run against a real Core** |
| `src/Jarvis.App` dashboard | — | `DashboardView` + `DashboardSession` (Domain) from `SystemService.Overview` (read-only, policy `system.read`) | Domain tests with a test double; UI inspected only unpaired; **not run against a real Core** |
| `packaging/` | PowerShell + manifest + Inno Setup | setup wizard (`just windows-setup`, signed in the release workflow; self-signed unless the owner certificate secrets exist); `build-installer.ps1` (tray icon, uninstall stops background process) | MSIX test-signed once, never installed; wizard: silent install/uninstall in CI only |
| `src/Jarvis.Platform` | `net10.0-windows` | WASAPI capture/playback (NAudio), microphone privacy check, offline SAPI speech, local Whisper recognizer (Whisper.net) | tests: Platform 7 (real mic test opt-in); recognition needs an owner-downloaded model, not run |
| `src/Jarvis.Presence` + `src/Jarvis.Presence.D3D12` + `PresenceView` | `net10.0` / `net10.0-windows` | holographic core: state styles, animator, pacing (portable); Direct3D 12 + HLSL renderer with GPU probe (hardware → WARP → XAML fallback) | tests: Presence 8, D3D12 8 (offscreen render on the RTX and WARP, PNGs inspected); swap chain on screen **not seen** |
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
* Trusted code signing (a self-signed certificate is used unless the owner provides one).

## Suggested next steps on a Windows 11 host

1. `dotnet test apps/windows/tests/Jarvis.Transport.Tests` (the DPAPI test runs there).
2. Run the Core with `--remote-listen <ip>:<port> --identity-dir <dir>` and pair with `jarvis-device pair ...`.
3. Create `Jarvis.App` (WinUI 3) on top of `Jarvis.Transport`, then `Jarvis.Domain` (state/view models) and `Jarvis.Presence`.
