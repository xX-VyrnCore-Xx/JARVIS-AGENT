import AppKit
import JarvisClientKit
import MetalKit
import QuartzCore

struct CoreUniforms {
    var a = SIMD4<Float>(0, 1, 1, 1)
    var b = SIMD4<Float>(0, 0, 0, 0)
    var c = SIMD4<Float>(0, 0, 0, 0)
    var d = SIMD4<Float>(0, 1, 1, 0)
}

/// Rolling frame statistics, used to *measure* the 60 FPS target instead of asserting it.
struct FrameStats: Sendable {
    var frames = 0
    var cpuMs: [Double] = []
    var gpuMs: [Double] = []
    var intervals: [Double] = []

    func summary() -> String {
        func pct(_ a: [Double], _ p: Double) -> Double {
            guard !a.isEmpty else { return 0 }
            let s = a.sorted(); return s[min(s.count - 1, Int(Double(s.count) * p))]
        }
        let avgInterval = intervals.isEmpty ? 0 : intervals.reduce(0, +) / Double(intervals.count)
        return String(
            format: "frames=%d fps=%.1f interval_p95=%.2fms cpu_avg=%.2fms cpu_p95=%.2fms gpu_avg=%.2fms gpu_p95=%.2fms",
            frames, avgInterval > 0 ? 1000 / avgInterval : 0, pct(intervals, 0.95),
            cpuMs.isEmpty ? 0 : cpuMs.reduce(0, +) / Double(cpuMs.count), pct(cpuMs, 0.95),
            gpuMs.isEmpty ? 0 : gpuMs.reduce(0, +) / Double(gpuMs.count), pct(gpuMs, 0.95))
    }
}

/// Real-time procedural renderer of the holographic core.
@MainActor
final class MetalCoreRenderer: NSObject, MTKViewDelegate {
    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let fieldPipeline: MTLRenderPipelineState
    private let particlePipeline: MTLRenderPipelineState
    private let particles: CoreParticleSystem

    private var current = VisualStyle.of(.offline)
    private var target = VisualStyle.of(.offline)
    private var angles = SIMD3<Float>(0.4, 0.2, 0.0)
    private var clock: Double = 0
    private var pulsePhase: Double = 0
    private var lastFrame: CFTimeInterval = 0
    private var level: Double = 0
    private var smoothedLevel: Double = 0
    private var shownState = CoreVisualState.offline
    private var stateAge: Double = 10

    var lowPower = false
    var thermalPressure = false
    var reduceMotion = false

    private(set) var lastDrawableSize = CGSize.zero
    private(set) var stats = FrameStats()
    private let statsCap = 600
    nonisolated(unsafe) private var gpuSamples: [Double] = []
    private let gpuLock = NSLock()

    init?(view: MTKView) {
        guard let device = view.device ?? MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue(),
            let library = try? CoreShaderLibrary.makeLibrary(device: device),
            let particles = CoreParticleSystem(device: device)
        else { return nil }
        self.device = device
        self.queue = queue
        self.particles = particles
        view.device = device
        view.colorPixelFormat = .bgra8Unorm
        view.framebufferOnly = true
        view.clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
        (view.layer as? CAMetalLayer)?.isOpaque = false

        func pipeline(_ v: String, _ f: String) -> MTLRenderPipelineState? {
            let d = MTLRenderPipelineDescriptor()
            d.vertexFunction = library.makeFunction(name: v)
            d.fragmentFunction = library.makeFunction(name: f)
            let ca = d.colorAttachments[0]!
            ca.pixelFormat = view.colorPixelFormat
            ca.isBlendingEnabled = true
            ca.rgbBlendOperation = .add; ca.alphaBlendOperation = .add
            ca.sourceRGBBlendFactor = .one; ca.destinationRGBBlendFactor = .one
            ca.sourceAlphaBlendFactor = .one; ca.destinationAlphaBlendFactor = .one
            return try? device.makeRenderPipelineState(descriptor: d)
        }
        guard let f = pipeline("field_vertex", "field_fragment"), let p = pipeline("particle_vertex", "particle_fragment") else { return nil }
        fieldPipeline = f
        particlePipeline = p
        super.init()
        view.delegate = self
    }

    func resetStats() { stats = FrameStats() }
    func setState(_ s: CoreVisualState) {
        if s != shownState { shownState = s; stateAge = 0 }
        target = VisualStyle.of(s)
    }
    func setAudioLevel(_ v: Double) { level = max(0, min(1, v)) }

    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}

    func draw(in view: MTKView) {
        let frameStart = CACurrentMediaTime()
        let dt = lastFrame == 0 ? 1.0 / 60 : min(0.1, frameStart - lastFrame)
        if lastFrame != 0 {
            stats.intervals.append(dt * 1000)
            if stats.intervals.count > statsCap { stats.intervals.removeFirst() }
        }
        lastFrame = frameStart

        current = current.approaching(target, dt: dt)
        smoothedLevel += (level - smoothedLevel) * min(1, dt * 12)
        let motion = reduceMotion ? 0.3 : 1.0
        clock += dt * motion
        stateAge = min(10, stateAge + dt)
        pulsePhase += dt * current.pulseRate * 2 * .pi * motion
        let spin = Float(dt * current.rotation * motion)
        angles += SIMD3<Float>(0.21, 0.33, 0.12) * spin

        guard let drawable = view.currentDrawable, let pass = view.currentRenderPassDescriptor,
            let cb = queue.makeCommandBuffer(), let enc = cb.makeRenderCommandEncoder(descriptor: pass)
        else { return }

        let size = view.drawableSize
        lastDrawableSize = size
        encodeScene(enc, size: size, scale: Float(view.window?.backingScaleFactor ?? 2))
        enc.endEncoding()
        cb.present(drawable)
        cb.addCompletedHandler { [weak self] buf in
            let g = (buf.gpuEndTime - buf.gpuStartTime) * 1000
            guard let self, g > 0 else { return }
            self.gpuLock.lock(); self.gpuSamples.append(g); self.gpuLock.unlock()
        }
        cb.commit()

        stats.frames += 1
        stats.cpuMs.append((CACurrentMediaTime() - frameStart) * 1000)
        if stats.cpuMs.count > statsCap { stats.cpuMs.removeFirst() }
        gpuLock.lock()
        stats.gpuMs.append(contentsOf: gpuSamples); gpuSamples.removeAll()
        gpuLock.unlock()
        if stats.gpuMs.count > statsCap { stats.gpuMs.removeFirst(stats.gpuMs.count - statsCap) }
    }
    /// Draws the field and the particles for the current style into an open encoder.
    private func encodeScene(_ enc: MTLRenderCommandEncoder, size: CGSize, scale: Float) {
        let pulse = Float(current.pulse * (0.5 + 0.5 * sin(pulsePhase)))
        var u = CoreUniforms()
        u.a = SIMD4(Float(clock), Float(size.width), Float(size.height), Float(current.brightness))
        u.b = SIMD4(angles.x, angles.y, angles.z, pulse)
        u.c = SIMD4(Float(current.flow), Float(current.warm), Float(current.alert), Float(current.amber))
        u.d = SIMD4(Float(smoothedLevel), scale, reduceMotion ? 0.8 : 1.0, Float(reduceMotion ? 10 : stateAge))

        enc.setRenderPipelineState(fieldPipeline)
        enc.setFragmentBytes(&u, length: MemoryLayout<CoreUniforms>.stride, index: 0)
        enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)

        let count = particles.visibleCount(style: current, drawablePixels: Double(size.width * size.height), lowPower: lowPower, thermal: thermalPressure, reduceMotion: reduceMotion)
        enc.setRenderPipelineState(particlePipeline)
        enc.setVertexBytes(&u, length: MemoryLayout<CoreUniforms>.stride, index: 0)
        enc.setVertexBuffer(particles.buffer, offset: 0, index: 1)
        enc.drawPrimitives(type: .point, vertexStart: 0, vertexCount: count)
    }

    /// Renders one frame to a PNG without a window or a screen, for `--render-core`: the state is applied at once and `seconds`
    /// of animation are simulated first, so the picture is what the live view shows after that long in that state.
    func snapshotPNG(side: Int, state: CoreVisualState, audio: Double, seconds: Double) -> Data? {
        target = VisualStyle.of(state); current = target; shownState = state
        stateAge = min(10, max(0, seconds))
        level = audio; smoothedLevel = audio
        var t = 0.0
        while t < seconds {
            let dt = 1.0 / 60
            clock += dt; pulsePhase += dt * current.pulseRate * 2 * .pi
            angles += SIMD3<Float>(0.21, 0.33, 0.12) * Float(dt * current.rotation)
            t += dt
        }
        let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: side, height: side, mipmapped: false)
        d.usage = [.renderTarget, .shaderRead]; d.storageMode = .shared
        guard let tex = device.makeTexture(descriptor: d), let cb = queue.makeCommandBuffer() else { return nil }
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = tex
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0.012, green: 0.035, blue: 0.063, alpha: 1)
        pass.colorAttachments[0].storeAction = .store
        guard let enc = cb.makeRenderCommandEncoder(descriptor: pass) else { return nil }
        encodeScene(enc, size: CGSize(width: side, height: side), scale: 2)
        enc.endEncoding(); cb.commit(); cb.waitUntilCompleted()
        var px = [UInt8](repeating: 0, count: side * side * 4)
        tex.getBytes(&px, bytesPerRow: side * 4, from: MTLRegionMake2D(0, 0, side, side), mipmapLevel: 0)
        for i in stride(from: 0, to: px.count, by: 4) { px.swapAt(i, i + 2); px[i + 3] = 255 }
        guard
            let ctx = CGContext(
                data: &px, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ),
            let img = ctx.makeImage()
        else { return nil }
        return NSBitmapImageRep(cgImage: img).representation(using: .png, properties: [:])
    }
}
