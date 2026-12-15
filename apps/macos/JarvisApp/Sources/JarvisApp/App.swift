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
    return NSHomeDirectory() + "/.jarvis/run/core.sock"
}

@main
struct JarvisApp: App {
    @State private var model = DashboardViewModel(socketPath: resolveSocketPath())

    init() {
        NSApplication.shared.setActivationPolicy(.regular)
    }

    var body: some Scene {
        WindowGroup("JARVIS") {
            DashboardView(model: model)
                .frame(minWidth: DS.Layout.minWidth, minHeight: DS.Layout.minHeight)
                .preferredColorScheme(.dark)
                .background(WindowConfigurator())
        }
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
