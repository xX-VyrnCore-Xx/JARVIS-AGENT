import Foundation
import GRPCCore
import GRPCNIOTransportHTTP2
import JarvisClientKit
import JarvisCoreAPI

/// One poll of the Core. Every field is what the Core actually answered.
struct CoreSample: Sendable, Equatable {
    struct Dependency: Sendable, Equatable { var name: String; var health: DependencyHealth }
    var ready: Bool
    var phase: CorePhase
    var connectivityOnline: Bool
    var workloadActive: Bool
    var dependencies: [Dependency]
    var roundTrip: TimeInterval
    var counters: [String: UInt64]
    var gauges: [String: Double]      // only gauges the Core marked `known`
}

enum CoreConnectionError: Error { case unreachable }

/// gRPC client over the Core's Unix socket (owner credentials are the peer uid). It only reads:
/// controls (suspend, emergency stop...) are not exposed by this dashboard yet.
actor CoreConnection {
    private let client: GRPCClient<HTTP2ClientTransport.Posix>
    private var runner: Task<Void, Never>?

    init(socketPath: String) throws {
        let transport = try HTTP2ClientTransport.Posix(
            target: .unixDomainSocket(path: socketPath, authority: "localhost"),
            transportSecurity: .plaintext
        )
        client = GRPCClient(transport: transport)
    }

    func start() {
        guard runner == nil else { return }
        let c = client
        runner = Task { try? await c.runConnections() }
    }

    func stop() {
        client.beginGracefulShutdown()
        runner?.cancel()
    }

    func poll(withMetrics: Bool) async throws -> CoreSample {
        var options = CallOptions.defaults
        options.timeout = .seconds(2)
        let health = Jarvis_V1_HealthService.Client(wrapping: client)
        let started = ContinuousClock.now
        let r: Jarvis_V1_ReadyResponse
        do {
            r = try await health.ready(Jarvis_V1_ReadyRequest(), options: options)
        } catch {
            if ProcessInfo.processInfo.environment["JARVIS_DEBUG"] == "1" { FileHandle.standardError.write(Data("core poll failed: \(error)\n".utf8)) }
            throw CoreConnectionError.unreachable
        }
        let rtt = ContinuousClock.now - started
        var counters: [String: UInt64] = [:]
        var gauges: [String: Double] = [:]
        if withMetrics {
            let control = Jarvis_V1_ControlService.Client(wrapping: client)
            if let m = try? await control.metrics(Jarvis_V1_MetricsRequest(), options: options) {
                counters = m.counters
                for (k, g) in m.gauges where g.known { gauges[k] = g.value }
            }
        }
        return CoreSample(
            ready: r.ready,
            phase: Self.phase(r.phase),
            connectivityOnline: r.connectivity == .online,
            workloadActive: r.workload == .active,
            dependencies: r.dependencies.map { .init(name: $0.name, health: Self.health($0.state)) },
            roundTrip: Double(rtt.components.seconds) + Double(rtt.components.attoseconds) / 1e18,
            counters: counters,
            gauges: gauges
        )
    }

    private static func phase(_ p: Jarvis_V1_RuntimePhase) -> CorePhase {
        switch p {
        case .initializing: .initializing
        case .ready: .ready
        case .safeMode: .safeMode
        case .maintenance: .maintenance
        case .recovering: .recovering
        case .suspended: .suspended
        case .shuttingDown: .shuttingDown
        case .stopped: .stopped
        default: .unknown
        }
    }

    private static func health(_ s: Jarvis_V1_DependencyState) -> DependencyHealth {
        switch s {
        case .healthy: .healthy
        case .degraded: .degraded
        case .failed: .failed
        default: .unknown
        }
    }
}
