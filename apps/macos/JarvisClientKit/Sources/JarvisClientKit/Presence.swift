import Foundation

/// Observable runtime phase of the Core (mirrors `RuntimePhase` without depending on generated code).
public enum CorePhase: Sendable, Equatable {
    case initializing, ready, safeMode, maintenance, recovering, suspended, shuttingDown, stopped, unknown
}

public enum DependencyHealth: Sendable, Equatable { case unknown, healthy, degraded, failed }

/// Everything the presence layer may look at. Each field must come from a real signal: the visual
/// state is derived, never scripted (a core that "thinks" without work would be a lie).
public struct PresenceInputs: Sendable, Equatable {
    public var link: LinkState = .connecting
    public var phase: CorePhase = .unknown
    public var workloadActive = false
    public var anyDependencyFailed = false
    public var anyDependencyDegraded = false
    /// A verified security event (integrity failure, blocked egress attempt). Never inferred from silence.
    public var securityAlert = false
    public var micCapturing = false
    public var modelRequestInFlight = false
    public var speechPlaying = false
    public var awaitingApproval = false
    public init() {}
}

public enum CoreVisualState: String, Sendable, CaseIterable {
    case standby, listening, thinking, speaking, executing, awaitingApproval, degraded, suspended, securityAlert, error, offline
}

public enum Presence {
    /// Strict priority: an unreachable Core is OFFLINE whatever else is claimed; failures outrank activity.
    public static func derive(_ i: PresenceInputs) -> CoreVisualState {
        switch i.link {
        case .offline, .connecting: return .offline
        case .online, .stale: break
        }
        if i.securityAlert { return .securityAlert }
        if i.anyDependencyFailed || i.phase == .stopped { return .error }
        if i.phase == .suspended { return .suspended }
        if i.awaitingApproval { return .awaitingApproval }
        if i.speechPlaying { return .speaking }
        if i.micCapturing { return .listening }
        if i.modelRequestInFlight { return .thinking }
        if i.workloadActive { return .executing }
        if i.anyDependencyDegraded || i.phase == .safeMode || i.phase == .recovering { return .degraded }
        return .standby
    }
}

public enum Tint: Sendable, Equatable { case gold, amber, red, dim }

/// Rendering intent for a state. The renderer blends smoothly between two styles, so transitions
/// never jump.
public struct VisualStyle: Sendable, Equatable {
    public var rotation: Double      // multiplier on base angular speed
    public var pulse: Double         // 0...1 amplitude of the breathing pulse
    public var pulseRate: Double     // Hz
    public var flow: Double          // energy flow / particle speed multiplier
    public var brightness: Double    // 0...1.2
    public var particles: Double     // 0...1 share of the particle budget in use
    public var warm: Double          // 0 gold ... 1 deep orange
    public var alert: Double         // 0...1 shift towards red/amber alarm colour
    public var amber: Double         // 0...1 shift towards the approval amber

    public static func of(_ s: CoreVisualState) -> VisualStyle {
        switch s {
        case .standby: return .init(rotation: 0.35, pulse: 0.10, pulseRate: 0.25, flow: 0.35, brightness: 0.85, particles: 0.45, warm: 0.5, alert: 0, amber: 0)
        case .listening: return .init(rotation: 0.5, pulse: 0.2, pulseRate: 0.6, flow: 0.55, brightness: 1.0, particles: 0.6, warm: 0.45, alert: 0, amber: 0)
        case .thinking: return .init(rotation: 1.6, pulse: 0.25, pulseRate: 1.2, flow: 1.5, brightness: 1.05, particles: 1.0, warm: 0.55, alert: 0, amber: 0)
        case .speaking: return .init(rotation: 0.6, pulse: 0.45, pulseRate: 1.8, flow: 0.7, brightness: 1.05, particles: 0.7, warm: 0.4, alert: 0, amber: 0)
        case .executing: return .init(rotation: 1.0, pulse: 0.15, pulseRate: 0.8, flow: 1.8, brightness: 1.0, particles: 0.9, warm: 0.6, alert: 0, amber: 0)
        case .awaitingApproval: return .init(rotation: 0.25, pulse: 0.5, pulseRate: 0.9, flow: 0.25, brightness: 0.95, particles: 0.4, warm: 0.2, alert: 0, amber: 1)
        case .degraded: return .init(rotation: 0.3, pulse: 0.2, pulseRate: 0.5, flow: 0.3, brightness: 0.8, particles: 0.35, warm: 0.75, alert: 0.35, amber: 0.3)
        case .suspended: return .init(rotation: 0.1, pulse: 0.05, pulseRate: 0.15, flow: 0.08, brightness: 0.4, particles: 0.15, warm: 0.5, alert: 0, amber: 0)
        case .securityAlert: return .init(rotation: 0.3, pulse: 0.55, pulseRate: 3.0, flow: 0.3, brightness: 1.0, particles: 0.35, warm: 1, alert: 1, amber: 0)
        case .error: return .init(rotation: 0.2, pulse: 0.35, pulseRate: 2.4, flow: 0.2, brightness: 0.9, particles: 0.3, warm: 1, alert: 1, amber: 0)
        case .offline: return .init(rotation: 0.08, pulse: 0.04, pulseRate: 0.1, flow: 0.05, brightness: 0.28, particles: 0.12, warm: 0.5, alert: 0, amber: 0)
        }
    }

    /// Exponential approach: frame-rate independent smoothing (`halfLife` in seconds).
    public func approaching(_ target: VisualStyle, dt: Double, halfLife: Double = 0.35) -> VisualStyle {
        let k = 1 - pow(0.5, dt / halfLife)
        func m(_ a: Double, _ b: Double) -> Double { a + (b - a) * k }
        return .init(
            rotation: m(rotation, target.rotation), pulse: m(pulse, target.pulse), pulseRate: m(pulseRate, target.pulseRate),
            flow: m(flow, target.flow), brightness: m(brightness, target.brightness), particles: m(particles, target.particles),
            warm: m(warm, target.warm), alert: m(alert, target.alert), amber: m(amber, target.amber)
        )
    }
}

/// Number of particles to draw: scales with the state, the render surface, and power conditions.
public enum ParticleBudget {
    public static func count(base: Int, share: Double, pixels: Double, lowPower: Bool, thermalPressure: Bool, reduceMotion: Bool) -> Int {
        var f = max(0.05, min(1, share))
        f *= min(1, max(0.35, pixels / 2_000_000))
        if lowPower { f *= 0.5 }
        if thermalPressure { f *= 0.5 }
        if reduceMotion { f *= 0.4 }
        return max(64, Int(Double(base) * f))
    }
}


/// Speech state derived from what the speaker is really doing (REQ-PRE-003, REQ-VOICE-102, REQ-VOC-003).
///
/// Audio chunks belong to a generation. A barge-in starts a new generation: everything queued under an
/// older one is dropped and any late chunk of it is refused, so stale speech never plays. Amplitude comes
/// only from chunks that were actually played; muted or stopped playback shows no speaking at all.
public struct PlaybackGate: Sendable, Equatable {
    public struct Chunk: Sendable, Equatable {
        public var generation: Int
        public var samples: Int
        public var rms: Double
        public init(generation: Int, samples: Int, rms: Double) { self.generation = generation; self.samples = samples; self.rms = rms }
    }

    public private(set) var generation = 0
    public private(set) var queue: [Chunk] = []
    public private(set) var playing = false
    public private(set) var muted = false
    public private(set) var amplitude = 0.0
    /// Samples handed to the output in the current generation: the boundary reported to the Core on interruption.
    public private(set) var playedSamples = 0
    public private(set) var refused = 0
    public init() {}

    /// True only while something is audibly playing.
    public var speaking: Bool { playing && !muted }

    public mutating func setMuted(_ m: Bool) {
        muted = m
        if m { amplitude = 0 }
    }

    /// Queues a chunk of the current generation; chunks of an older generation are refused.
    @discardableResult public mutating func enqueue(_ c: Chunk) -> Bool {
        guard c.generation == generation else { refused += 1; return false }
        queue.append(c)
        return true
    }

    /// Output asks for the next chunk. Muted output consumes nothing and shows nothing.
    public mutating func playNext() -> Chunk? {
        guard !muted, !queue.isEmpty else {
            playing = false
            amplitude = 0
            return nil
        }
        let c = queue.removeFirst()
        playing = true
        amplitude = min(1, max(0, c.rms))
        playedSamples += c.samples
        return c
    }

    /// The queue ran dry: playback ended for real.
    public mutating func finish() { playing = false; amplitude = 0 }

    /// Barge-in: stops at once, drops everything queued and invalidates the old generation.
    /// Returns the samples that were actually played, the delivered boundary.
    @discardableResult public mutating func bargeIn() -> Int {
        let heard = playedSamples
        generation += 1
        queue.removeAll()
        playing = false
        amplitude = 0
        playedSamples = 0
        return heard
    }
}

public enum QualityTier: Int, Sendable, Comparable, CaseIterable {
    case minimal = 0, reduced, standard, full
    public static func < (a: QualityTier, b: QualityTier) -> Bool { a.rawValue < b.rawValue }
}

/// Adaptive frame pacing from measured frame times (REQ-PRE-004, REQ-DASH-102). The tier drops fast when
/// frames miss the budget and recovers slowly, never above what reduced motion or low power allows.
public struct FramePacer: Sendable, Equatable {
    public let targetFPS: Double
    public private(set) var tier: QualityTier = .full
    public private(set) var smoothedMs = 0.0
    public private(set) var frames = 0
    public private(set) var slowFrames = 0
    private var goodStreak = 0
    private var badStreak = 0
    public private(set) var worstMs = 0.0
    public private(set) var samples: [Double] = []

    public init(targetFPS: Double = 60) { self.targetFPS = targetFPS }

    public var budgetMs: Double { 1000 / targetFPS }

    /// Highest tier the environment allows regardless of speed.
    public static func ceiling(reduceMotion: Bool, lowPower: Bool, thermalPressure: Bool, gpuAvailable: Bool) -> QualityTier {
        if !gpuAvailable { return .minimal }
        if reduceMotion { return .reduced }
        if thermalPressure || lowPower { return .standard }
        return .full
    }

    public mutating func record(frameMs: Double, ceiling: QualityTier) {
        frames += 1
        worstMs = max(worstMs, frameMs)
        samples.append(frameMs)
        if samples.count > 600 { samples.removeFirst(samples.count - 600) }
        smoothedMs = smoothedMs == 0 ? frameMs : smoothedMs * 0.9 + frameMs * 0.1
        if frameMs > budgetMs * 1.25 { slowFrames += 1; badStreak += 1; goodStreak = 0 }
        else if frameMs < budgetMs * 0.8 { goodStreak += 1; badStreak = 0 }
        else { badStreak = 0 }
        if badStreak >= 8, let lower = QualityTier(rawValue: tier.rawValue - 1) { tier = lower; badStreak = 0 }
        if goodStreak >= 240, let higher = QualityTier(rawValue: tier.rawValue + 1) { tier = higher; goodStreak = 0 }
        if tier > ceiling { tier = ceiling }
    }

    /// 95th percentile of the recorded frame times, for the performance report.
    public var p95Ms: Double? {
        guard samples.count >= 20 else { return nil }
        let s = samples.sorted()
        return s[min(s.count - 1, Int(Double(s.count) * 0.95))]
    }
}
