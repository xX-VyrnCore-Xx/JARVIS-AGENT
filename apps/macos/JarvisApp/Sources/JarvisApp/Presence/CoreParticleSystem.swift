import JarvisClientKit
import Metal

/// Orbit seeds for the particle pass. Positions are computed on the GPU from these seeds and the
/// clock, so the CPU only decides *how many* particles to draw per frame.
struct CoreParticleSystem {
    static let capacity = 12_000
    let buffer: MTLBuffer

    init?(device: MTLDevice) {
        var rng = SplitMix64(seed: 0x4A41_5256_4953)
        var seeds = [SIMD4<Float>]()
        seeds.reserveCapacity(Self.capacity)
        for _ in 0..<Self.capacity {
            // Radius distribution: a dense shell near the core plus a sparse outer halo.
            let u = rng.unit()
            let radius = u < 0.7 ? 0.62 + 0.55 * rng.unit() : 1.1 + 0.55 * rng.unit()
            let speed = (0.08 + 0.5 * rng.unit() / max(0.6, radius)) * (rng.unit() < 0.5 ? -1 : 1)
            seeds.append(SIMD4<Float>(Float(radius), Float(rng.unit()), Float(rng.unit() * 6.2831853), Float(speed)))
        }
        guard let b = device.makeBuffer(bytes: seeds, length: seeds.count * MemoryLayout<SIMD4<Float>>.stride, options: .storageModeShared) else { return nil }
        buffer = b
    }

    /// How many particles to draw now.
    func visibleCount(style: VisualStyle, drawablePixels: Double, lowPower: Bool, thermal: Bool, reduceMotion: Bool) -> Int {
        min(Self.capacity, ParticleBudget.count(base: Self.capacity, share: style.particles, pixels: drawablePixels, lowPower: lowPower, thermalPressure: thermal, reduceMotion: reduceMotion))
    }
}

/// Deterministic generator so the particle field is identical on every launch (reproducible visuals).
struct SplitMix64 {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
    mutating func unit() -> Double { Double(next() >> 11) / Double(1 << 53) }
}
