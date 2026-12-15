import AVFoundation
import AppKit
import Foundation
import Observation

enum SetupStep: Int, CaseIterable { case welcome, engine, voice, provider, ready }

enum EnginePhase: Equatable { case idle, working(String), done, failed(String) }

/// Drives the first-run wizard and the start of the local engine.
@MainActor @Observable
final class SetupModel {
    enum Mode: Equatable { case starting, wizard, running, failed(String) }

    private(set) var mode: Mode = .starting
    var step: SetupStep = .welcome
    private(set) var engine: EnginePhase = .idle
    private(set) var micAccess: MicAccess = MicLevelMonitor.access
    var nimKey = ""
    var nimAccepted = false
    var state = SetupState()
    let runtime: LocalRuntime

    init(runtime: LocalRuntime = LocalRuntime()) { self.runtime = runtime }

    /// Called once at launch.
    func boot() async {
        let rt = runtime
        // A development build (no bundled engine) or an already running Core goes straight to the dashboard.
        if !rt.isBundled || rt.coreIsUp() { mode = .running; return }
        state = rt.loadState()
        if !state.completed { mode = .wizard; return }
        await startEngine()
    }

    func startEngine() async {
        mode = .starting
        let rt = runtime, st = state
        let r = await Task.detached { Result { try rt.start(st) } }.value
        switch r {
        case .success: mode = .running
        case .failure(let e): mode = .failed(e.localizedDescription)
        }
    }

    /// Wizard step "engine": creates the database and keys, then starts everything for real.
    func prepareEngine() async {
        engine = .working("Creazione del database locale e delle chiavi…")
        let rt = runtime, st = state
        let r = await Task.detached { Result { try rt.provision(); try rt.start(st) } }.value
        switch r {
        case .success: engine = .done
        case .failure(let e): engine = .failed(e.localizedDescription)
        }
    }

    func requestMicrophone() async {
        _ = await AVCaptureDevice.requestAccess(for: .audio)
        micAccess = MicLevelMonitor.access
    }

    func openMicrophoneSettings() {
        if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") { NSWorkspace.shared.open(u) }
    }

    var canUseProvider: Bool { nimAccepted && nimKey.trimmingCharacters(in: .whitespacesAndNewlines).count >= 20 }

    /// Saves the optional provider key (file mode 0600, never logged) and restarts the Core so it takes effect.
    func saveProvider() async {
        guard canUseProvider else { return }
        let rt = runtime, key = nimKey
        state.nimEnabled = true
        nimKey = ""
        let st = state
        let r = await Task.detached { Result { try rt.storeNIMKey(key); rt.stop(); try rt.start(st) } }.value
        if case .failure(let e) = r { engine = .failed(e.localizedDescription); state.nimEnabled = false }
    }

    func next() { if let n = SetupStep(rawValue: step.rawValue + 1) { step = n } }
    func back() { if let p = SetupStep(rawValue: step.rawValue - 1) { step = p } }

    func finish() {
        state.completed = true
        try? runtime.saveState(state)
        mode = .running
    }

    func shutdown() { if runtime.isBundled { runtime.stop() } }
}
