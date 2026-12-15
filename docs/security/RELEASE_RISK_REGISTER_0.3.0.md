# Release risk register — 0.3.0 (REQ-THR-002)

Scope: the first macOS release (`JARVIS-0.3.0-macos-arm64.dmg`) and the Core it bundles. Each item is a
limitation that is **not** resolved in this release. Nothing here is claimed as mitigated beyond what
`THREAT_REGISTER.md` and the evidence files show.

## Threats the design explicitly does not defeat

| Residual threat | Why it remains | What the owner can do |
|---|---|---|
| Compromised macOS or administrator account | The Core runs as the owner; sealed data and key file sit in the same account | Keep the OS updated, FileVault on |
| Provider-side retention (NVIDIA NIM, optional) | Once a request leaves the Mac, retention is the provider's | Leave the provider off, or send only non-sensitive text; the egress gateway blocks classified data |
| GUI-automation mistakes | No computer-use worker ships in this release; any future one acts with the owner's rights | Approve each action exactly |
| Physical access to an unlocked Mac | The app has no lock of its own (LocalAuthentication/Keychain not implemented) | Lock the screen |
| Same-user malware reading the key file | Keys are a 0600 file, not Keychain items | Use a separate macOS account for untrusted software |

## Release-specific limitations

1. **Not notarized, ad-hoc signed.** No Apple Developer ID is configured. macOS shows a one-time "unidentified developer" prompt; the owner must open the app via right-click → Open (or System Settings → Privacy & Security → Open Anyway) and should verify the published SHA-256 and minisign signature first.
2. **Apple silicon only, macOS 15+.** Intel Macs and Windows are not covered. Windows clients were not built or run (no Windows host).
3. **Verification host.** All checks ran on one macOS arm64 machine. No second-host or cross-platform claim is made (AGENTS.md REQ-DEVAG-005).
4. **No automatic updates.** A new version means downloading a new DMG.
5. **Voice.** Local speech-to-text, wake word and embedding models are not shipped (their download was not approved); microphone level metering and local text-to-speech only.
6. **The DMG is not bit-for-bit reproducible** (dmgbuild embeds timestamps). The source archive and checksums are verifiable; see `docs/release/RELEASING.md`.
7. **Requirements still NOT_RUN/BLOCKED** are listed in `docs/IMPLEMENTATION_STATUS.md` with the reason for each.

Reviewed: 2026-12-15. Owner acceptance of the items above is **not** recorded yet.
