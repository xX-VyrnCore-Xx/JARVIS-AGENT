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
    public var micCapturing = false
    public var modelRequestInFlight = false
    public var speechPlaying = false
    public var awaitingApproval = false
    public init() {}
}

public enum CoreVisualState: String, Sendable, CaseIterable {
    case standby, listening, thinking, speaking, executing, awaitingApproval, error, offline
}

public enum Presence {
    /// Strict priority: an unreachable Core is OFFLINE whatever else is claimed; failures outrank activity.
    public static func derive(_ i: PresenceInputs) -> CoreVisualState {
        switch i.link {
        case .offline, .connecting: return .offline
        case .online, .stale: break
        }
        if i.anyDependencyFailed || i.phase == .stopped { return .error }
        if i.awaitingApproval { return .awaitingApproval }
        if i.speechPlaying { return .speaking }
        if i.micCapturing { return .listening }
        if i.modelRequestInFlight { return .thinking }
        if i.workloadActive { return .executing }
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
