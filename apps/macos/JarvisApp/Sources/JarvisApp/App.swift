import AppKit
import Foundation
import JarvisClientKit
import JarvisCoreAPI
import MetalKit
import SwiftUI

/// Opt-in measurement hook: `JARVIS_PERF_SECONDS=N` prints frame statistics after N seconds and quits,
/// so the 60 FPS target can be measured rather than assumed.
@MainActor
enum PerfProbe {
    private static var renderer: MetalCoreRenderer?
    private static var started = false

    static func attach(_ r: MetalCoreRenderer) {
        renderer = r
        guard !started, let s = ProcessInfo.processInfo.environment["JARVIS_PERF_SECONDS"], let secs = Double(s) else { return }
        started = true
        let warmup = 2.0
        DispatchQueue.main.asyncAfter(deadline: .now() + warmup) { renderer?.resetStats() }
        DispatchQueue.main.asyncAfter(deadline: .now() + warmup + secs) {
            if let r = renderer {
                print("PERF \(r.device.name) reduceMotion=\(r.reduceMotion) lowPower=\(r.lowPower) thermalPressure=\(r.thermalPressure) drawable=\(r.lastDrawableSize) \(r.stats.summary())")
                fflush(stdout)
            }
            exit(0)
        }
    }
}

func resolveSocketPath() -> String {
    let args = CommandLine.arguments
    if let i = args.firstIndex(of: "--socket"), i + 1 < args.count { return args[i + 1] }
    if let e = ProcessInfo.processInfo.environment["JARVIS_CORE_SOCKET"], !e.isEmpty { return e }
    return RuntimePaths.standard().coreSocket.path
}

/// Stops the bundled engine (the Core we started, then its database) when the app quits.
final class AppDelegate: NSObject, NSApplicationDelegate {
    var setup: SetupModel?
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationDidFinishLaunching(_ notification: Notification) { Task { @MainActor in AlwaysOn.applyAtLaunch() } }
    func applicationWillTerminate(_ notification: Notification) { setup?.shutdown() }
}

/// Setup wizard → engine start → dashboard.
struct RootView: View {
    @Bindable var setup: SetupModel
    let dashboard: DashboardViewModel

    var body: some View {
        Group {
            switch setup.mode {
            case .wizard: SetupView(model: setup)
            case .starting, .failed: EngineStatusView(model: setup)
            case .running:
                DashboardView(model: dashboard)
                    .frame(minWidth: DS.Layout.minWidth, minHeight: DS.Layout.minHeight)
            }
        }
        .preferredColorScheme(.dark)
        .background(WindowConfigurator())
        .task {
            await setup.boot()
            await UpdateModel.shared.checkIfDue()
        }
    }
}

@main
struct JarvisApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = DashboardViewModel(socketPath: resolveSocketPath())
    @State private var setup = SetupModel()

    /// Drives the owner controls and the export through the same `CoreConnection` calls the Settings window uses.
    static func controlSelfTest(socket: String) -> Int32 {
        let failed = FailureList()
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            defer { done.signal() }
            guard let c = try? CoreConnection(socketPath: socket) else { failed.add("connect"); return }
            await c.start()
            func step(_ name: String, _ action: Jarvis_V1_ControlAction, expect: (JarvisClientKit.CorePhase, Bool) -> Bool) async {
                do {
                    let r = try await c.control(action, reason: "selftest")
                    if expect(r.phase, r.online) { print("selftest: \(name) -> \(r.phase), online=\(r.online)") } else { failed.add("\(name) gave \(r.phase)/\(r.online)") }
                } catch { failed.add("\(name): \(error)") }
            }
            await step("suspend", .suspend) { p, _ in p == .suspended }
            await step("resume", .resume) { p, _ in p == .ready }
            await step("safe mode", .safeMode) { p, _ in p == .safeMode }
            await step("exit safe mode", .exitSafeMode) { p, _ in p == .ready }
            await step("isolate network", .isolateNetwork) { _, o in !o }
            await step("restore network", .restoreNetwork) { _, o in o }
            do { let e = try await c.exportMemories(); print("selftest: export ok (\(e.json.count) bytes, disclosure: \(e.disclosure.isEmpty ? "none" : "given"))") } catch {
                failed.add("export: \(error)")
            }
            do { let o = try await c.overview(); print("selftest: overview ok (pending approvals \(o.pendingApprovals))") } catch { failed.add("overview: \(error)") }
            await c.stop()
        }
        done.wait()
        for f in failed.all { print("selftest: FAILED \(f)") }
        return failed.all.isEmpty ? 0 : 1
    }

    init() {
        // `JARVIS --engine-selftest`: provisions, starts and stops the bundled engine without any UI, for
        // release verification. Exit status 0 only if the Core really answered on its socket.
        if CommandLine.arguments.contains("--engine-selftest") {
            let rt = LocalRuntime()
            var code: Int32 = 1
            do {
                guard rt.isBundled else { throw RuntimeError.missingBundle }
                try rt.start(rt.loadState())
                print("selftest: core socket answers = \(rt.coreIsUp())")
                code = rt.coreIsUp() ? 0 : 1
                if code == 0 { code = Self.controlSelfTest(socket: rt.paths.coreSocket.path) }
            } catch { print("selftest: FAILED \(error.localizedDescription)") }
            rt.stop()
            print("selftest: stopped, core socket answers = \(rt.coreIsUp())")
            fflush(stdout)
            exit(code)
        }
        if let i = CommandLine.arguments.firstIndex(of: "--update-selftest"), i + 2 < CommandLine.arguments.count {
            exit(UpdateSelfTest.run(dmg: URL(fileURLWithPath: CommandLine.arguments[i + 1]), version: CommandLine.arguments[i + 2]))
        }
        if CommandLine.arguments.contains("--backup-selftest") { exit(BackupSelfTest.run()) }
        if CommandLine.arguments.contains("--models-selftest") { exit(ModelSelfTest.run()) }
        if CommandLine.arguments.contains("--mic-selftest") { exit(MicSelfTest.run()) }
        // `JARVIS --render-core <dir>`: draws the core offscreen in several states to PNG files (no window, no screen capture).
        if let i = CommandLine.arguments.firstIndex(of: "--render-core"), i + 1 < CommandLine.arguments.count {
            let dir = CommandLine.arguments[i + 1]
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            let ok: Bool = MainActor.assumeIsolated {
                let view = MTKView()
                guard let r = MetalCoreRenderer(view: view) else { print("render-core: no Metal renderer"); return false }
                for (name, st, audio, secs) in [
                    ("standby", CoreVisualState.standby, 0.0, 3.0), ("thinking", .thinking, 0.0, 3.0), ("listening", .listening, 0.7, 3.0), ("offline", .offline, 0.0, 3.0),
                    ("alert", .securityAlert, 0.0, 3.0), ("speaking", .speaking, 0.8, 3.0),
                    ("wave-0.5s", .thinking, 0.0, 0.5),
                ] {
                    guard let png = r.snapshotPNG(side: 900, state: st, audio: audio, seconds: secs) else { print("render-core: \(name) failed"); return false }
                    try? png.write(to: URL(fileURLWithPath: "\(dir)/core-\(name).png"))
                }
                return true
            }
            exit(ok ? 0 : 1)
        }
        if CommandLine.arguments.contains("--speech-selftest") { exit(SpeechSelfTest.run()) }
        // `JARVIS --render-setup <dir>`: renders each wizard step offscreen to PNG files (no screen capture).
        if let i = CommandLine.arguments.firstIndex(of: "--render-setup"), i + 1 < CommandLine.arguments.count {
            let dir = CommandLine.arguments[i + 1]
            _ = NSApplication.shared
            MainActor.assumeIsolated {
                let m = SetupModel()
                for step in SetupStep.allCases {
                    m.step = step
                    let r = ImageRenderer(content: SetupView(model: m).frame(width: 900, height: 700).preferredColorScheme(.dark))
                    r.scale = 1
                    if let img = r.nsImage, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
                        let png = rep.representation(using: .png, properties: [:])
                    {
                        try? png.write(to: URL(fileURLWithPath: "\(dir)/setup-\(step.rawValue).png"))
                    }
                }
            }
            exit(0)
        }
        if let i = CommandLine.arguments.firstIndex(of: "--render-settings"), i + 1 < CommandLine.arguments.count {
            let dir = CommandLine.arguments[i + 1]
            _ = NSApplication.shared
            MainActor.assumeIsolated {
                OffscreenRender.active = true
                let m = SetupModel(), d = DashboardViewModel(socketPath: "/nonexistent")
                for p in ["general", "core", "model", "voice", "models", "data", "about"] {
                    let r = ImageRenderer(content: SettingsView(setup: m, model: d, initialPane: p))
                    r.scale = 1
                    if let img = r.nsImage, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
                        let png = rep.representation(using: .png, properties: [:])
                    {
                        try? png.write(to: URL(fileURLWithPath: "\(dir)/settings-\(p).png"))
                    }
                }
            }
            exit(0)
        }
        NSApplication.shared.setActivationPolicy(.regular)
    }

    private func wire() { delegate.setup = setup }

    var body: some Scene {
        WindowGroup("JARVIS") {
            RootView(setup: setup, dashboard: model)
                .onAppear { wire() }
        }
        .windowResizability(.contentMinSize)
        Settings {
            SettingsView(setup: setup, model: model)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1440, height: 900)
        .commands {
            CommandGroup(replacing: .newItem) {}
            // The same sections as the navigation bar, reachable from the menu bar; the shortcuts live in the bar itself.
            CommandMenu("Vai") {
                ForEach(NavItem.allCases) { item in
                    Button(item.title) { model.selected = item }
                }
            }
        }
    }
}

private struct WindowConfigurator: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        let v = NSView()
        DispatchQueue.main.async {
            guard let w = v.window else { return }
            w.titlebarAppearsTransparent = true
            w.titleVisibility = .hidden
            w.isMovableByWindowBackground = true
            w.backgroundColor = NSColor(red: 3 / 255, green: 9 / 255, blue: 16 / 255, alpha: 1)
            w.collectionBehavior.insert(.fullScreenPrimary)
            NSApp.activate(ignoringOtherApps: true)
        }
        return v
    }
    func updateNSView(_ v: NSView, context: Context) {}
}

final class FailureList: @unchecked Sendable {
    private let lock = NSLock(); private var items: [String] = []
    func add(_ s: String) { lock.lock(); items.append(s); lock.unlock() }
    var all: [String] { lock.lock(); defer { lock.unlock() }; return items }
}
