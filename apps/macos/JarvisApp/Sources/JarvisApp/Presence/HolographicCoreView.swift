@preconcurrency import AppKit
@preconcurrency import Foundation
import JarvisClientKit
import MetalKit
import SwiftUI

/// SwiftUI host for the Metal core. Pauses rendering when the window is not visible.
struct HolographicCoreView: NSViewRepresentable {
    let state: CoreVisualState
    let audioLevel: Double
    let reduceMotion: Bool
    let lowPower: Bool
    let thermalPressure: Bool
    var onRenderer: ((MetalCoreRenderer) -> Void)?

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> MTKView {
        let view = MTKView()
        view.device = MTLCreateSystemDefaultDevice()
        view.preferredFramesPerSecond = 60
        view.enableSetNeedsDisplay = false
        view.isPaused = false
        view.autoResizeDrawable = true
        view.layer?.isOpaque = false
        view.setAccessibilityElement(true)
        view.setAccessibilityLabel("Nucleo olografico di JARVIS")
        if let r = MetalCoreRenderer(view: view) {
            context.coordinator.renderer = r
            context.coordinator.observe(view)
            onRenderer?(r)
        }
        return view
    }

    func updateNSView(_ view: MTKView, context: Context) {
        guard let r = context.coordinator.renderer else { return }
        r.setState(state)
        r.setAudioLevel(audioLevel)
        r.reduceMotion = reduceMotion
        r.lowPower = lowPower
        r.thermalPressure = thermalPressure
        context.coordinator.lowRate = reduceMotion || lowPower
        context.coordinator.apply(to: view)
    }

    @MainActor
    final class Coordinator {
        var renderer: MetalCoreRenderer?
        var lowRate = false
        private var visible = true
        nonisolated(unsafe) private var tokens: [NSObjectProtocol] = []

        func observe(_ view: MTKView) {
            let nc = NotificationCenter.default
            tokens.append(
                nc.addObserver(forName: NSWindow.didChangeOcclusionStateNotification, object: nil, queue: .main) { [weak self, weak view] _ in
                    MainActor.assumeIsolated {
                        guard let self, let view, let w = view.window else { return }
                        self.visible = w.occlusionState.contains(.visible) && !w.isMiniaturized
                        self.apply(to: view)
                    }
                })
        }

        func apply(to view: MTKView) {
            view.isPaused = !visible
            view.preferredFramesPerSecond = lowRate ? 30 : 60
        }

        deinit { tokens.forEach(NotificationCenter.default.removeObserver) }
    }
}
