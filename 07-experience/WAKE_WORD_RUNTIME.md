# Background wake-word runtime

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Design
[VOICE_PIPELINE](VOICE_PIPELINE.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md).

Use a local ONNX wake detector; openWakeWord pre-trained `hey jarvis` is the initial candidate. Package pinned model/feature extractor hashes and licenses; validate native ONNX runtime on both OS targets rather than assume Python package portability. Evaluate Italian-accented and English speakers, near/far microphones, TV, music and JARVIS playback. Train a custom phrase model from consented or licensed data if quality is insufficient. VAD and debounce reduce false positives; wake detection never invokes a cloud model or authenticates identity.

On macOS use an opt-in per-user login item/helper (SMAppService where appropriate), AVAudioEngine/AVFoundation and OS microphone permission with visible menu bar status. On Windows use opt-in per-user background/tray process with WASAPI and supported startup registration; never capture from Session 0. Closing the main window leaves an armed helper active only if user selected that behavior. Explicit Quit/Disable Wake Word stops capture. No hidden recording, permission bypass, wake from hardware sleep, or guaranteed locked-session operation. Resume from sleep/device change with permission recheck and bounded retry. Only one device owns an active voice turn by default; Core coordinates a lease among paired clients; disconnected devices may offer local-only mode without external side effects. Idle microphone frames remain in RAM, with proposed rolling 1 s buffer; no disk or network write. A visible indicator and optional chime signal activation.

## Calibration and test plan
Initial target <= 1 false wake per 8 listening hours and <= 5% missed wakes on a held-out owner-relevant dataset; report confidence intervals, noise conditions, mic distances, CPU/RAM/battery and model version. Tune thresholds per device. Test 100 positive utterances minimum, negative audio over multiple hours, immediate follow-on command, suspend/resume, denied/revoked permission, close window, quit, audio device loss and concurrent clients. These are engineering targets, not verified claims.

Reference: https://github.com/dscripka/openWakeWord

### REQ-WAKE-101 — Background activation

**Requirement:** Recognize Hey Jarvis locally in an authorized interactive user session while the main window is closed; provide persistent mute and opt-in startup.

**Acceptance (AT-WAKE-101):** On both OSes close window, say phrase and finish a real turn; quit or mute and verify zero capture afterward.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-WAKE-102 — Wake isolation

**Requirement:** Idle wake detection must not send audio or requests externally and cannot authorize privileged actions.

**Acceptance (AT-WAKE-102):** Network capture shows no idle audio egress; replay wake phrase and verify no privileged action without policy approval.

**Target:** M03 · **Evidence status:** NOT_RUN
