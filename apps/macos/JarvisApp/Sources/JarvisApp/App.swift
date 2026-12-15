import AppKit
import Foundation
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
        .task { await setup.boot() }
    }
}

@main
struct JarvisApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = DashboardViewModel(socketPath: resolveSocketPath())
    @State private var setup = SetupModel()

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
            } catch { print("selftest: FAILED \(error.localizedDescription)") }
            rt.stop()
            print("selftest: stopped, core socket answers = \(rt.coreIsUp())")
            fflush(stdout)
            exit(code)
        }
        if CommandLine.arguments.contains("--mic-selftest") { exit(MicSelfTest.run()) }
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
                       let png = rep.representation(using: .png, properties: [:]) {
                        try? png.write(to: URL(fileURLWithPath: "\(dir)/setup-\(step.rawValue).png"))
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
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1440, height: 900)
        .commands { CommandGroup(replacing: .newItem) {} }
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
