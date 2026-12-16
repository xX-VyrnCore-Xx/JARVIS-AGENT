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
    var gauges: [String: Double]  // only gauges the Core marked `known`
}

/// What `SystemService.Overview` answered. Absent facts stay absent.
struct OverviewSample: Sendable, Equatable {
    struct Connector: Sendable, Equatable { var host: String; var port: Int; var purposes: [String]; var enabled: Bool }
    var configured: Bool
    var provider: String
    var modelID: String
    var connectorEnabled: Bool
    var requestsTotal: UInt64
    var requestsLastMinute: UInt64
    var inFlight: Int
    var connectors: [Connector]
    var pendingApprovals: Int
    var databaseBytes: UInt64?
}

struct RunRow: Sendable, Equatable, Identifiable { var id: String, tool: String, target: String, state: String, detail: String }
struct ProposalInfo: Sendable, Equatable { var runID: String, tool: String, target: String, risk: String, requiresApproval: Bool, diff: String }
struct RunOutcome: Sendable, Equatable { var state: String, output: String, truncated: Bool, detail: String }
struct AgentRow: Sendable, Equatable, Identifiable {
    var id: String, agent: String, version: UInt32, digest: String, state: String, purpose: String
    var tools: [String], scopes: [String], model: String, supervisor: String, maxToolCalls: UInt64, maxSeconds: UInt64
}

struct GoogleItem: Sendable, Equatable, Identifiable {
    var title: String, subtitle: String, when: String, detail: String
    var id: String { title + subtitle + when }
}

struct ConnectorInfo: Sendable, Equatable {
    var provider: String
    var state: String
    var granted: [String]
    var missing: [String]
    var operations: [String]
    var detail: String
    var hasClient: Bool
}

struct MemoryItem: Sendable, Equatable, Identifiable {
    var id: String
    var type: String
    var scope: String
    var classification: String
    var content: String
    var sourceKind: String
    var sourceRef: String
    var confirmed: Bool
    var revision: Int64
    var updated: Date
    /// Set for search results: the lexical score components the Core reported.
    var score: Double?
}

struct ChatTurn: Sendable, Equatable, Identifiable {
    var id: String
    var seq: UInt64
    var role: String
    var content: String
    var status: String
    var path: String
    var provider: String
    var modelID: String
    var date: Date
    var runID: String
}

enum CoreConnectionError: Error { case unreachable, rejected(String) }

/// The local owner principal registered by the dev Core (`--owner-principal`).
let ownerPrincipal = "local-owner"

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

    func overview() async throws -> OverviewSample {
        var options = CallOptions.defaults
        options.timeout = .seconds(3)
        let r = try await Jarvis_V1_SystemService.Client(wrapping: client).overview(Jarvis_V1_OverviewRequest(), options: options)
        return OverviewSample(
            configured: r.inference.configured, provider: r.inference.provider, modelID: r.inference.modelID,
            connectorEnabled: r.inference.connectorEnabled, requestsTotal: r.inference.requestsTotal,
            requestsLastMinute: r.inference.requestsLastMinute, inFlight: Int(r.inference.inFlight),
            connectors: r.connectors.map { .init(host: $0.host, port: Int($0.port), purposes: $0.purposes, enabled: $0.enabled) },
            pendingApprovals: Int(r.pendingApprovals),
            databaseBytes: r.databaseSizeKnown ? r.databaseSizeBytes : nil
        )
    }

    func createConversation(title: String) async throws -> String {
        var req = Jarvis_V1_CreateConversationRequest()
        req.principalID = ownerPrincipal; req.title = title; req.classification = "internal"
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        return try await Jarvis_V1_ConversationService.Client(wrapping: client).create(req, options: options).conversationID
    }

    func ask(conversation: String, clientTurnID: String, text: String) async throws -> (user: ChatTurn, reply: ChatTurn) {
        var req = Jarvis_V1_AskRequest()
        req.principalID = ownerPrincipal; req.conversationID = conversation; req.clientTurnID = clientTurnID; req.text = text
        var options = CallOptions.defaults; options.timeout = .seconds(90)
        let r = try await Jarvis_V1_ConversationService.Client(wrapping: client).ask(req, options: options)
        return (Self.turn(r.userTurn), Self.turn(r.assistantTurn))
    }

    /// Tells the Core how much of a reply was heard before the owner interrupted it.
    func markDelivered(conversation: String, seq: UInt64, chars: Int) async throws {
        var req = Jarvis_V1_MarkDeliveredRequest()
        req.principalID = ownerPrincipal; req.conversationID = conversation; req.seq = seq; req.deliveredChars = UInt32(max(0, chars))
        var options = CallOptions.defaults; options.timeout = .seconds(3)
        _ = try await Jarvis_V1_ConversationService.Client(wrapping: client).markDelivered(req, options: options)
    }

    func turns(conversation: String) async throws -> [ChatTurn] {
        var req = Jarvis_V1_ListTurnsRequest()
        req.principalID = ownerPrincipal; req.conversationID = conversation; req.limit = 200
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        return try await Jarvis_V1_ConversationService.Client(wrapping: client).list(req, options: options).turns.map(Self.turn)
    }

    private func connectorInfo(_ s: Jarvis_V1_ConnectorStatus) -> ConnectorInfo {
        ConnectorInfo(
            provider: s.provider, state: s.state, granted: s.grantedScopes, missing: s.missingScopes,
            operations: s.availableOperations, detail: s.detail, hasClient: s.hasClient_p)
    }

    func connectorStatus() async throws -> ConnectorInfo {
        var req = Jarvis_V1_ConnectorStatusRequest(); req.principalID = ownerPrincipal
        var options = CallOptions.defaults; options.timeout = .seconds(3)
        let r = try await Jarvis_V1_ConnectorService.Client(wrapping: client).status(req, options: options)
        guard let s = r.connectors.first else { throw CoreConnectionError.rejected("risposta vuota") }
        return connectorInfo(s)
    }

    func importGoogleClient(json: String) async throws -> ConnectorInfo {
        var req = Jarvis_V1_ImportClientRequest(); req.principalID = ownerPrincipal; req.provider = "google"; req.clientJson = json
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        return connectorInfo(try await Jarvis_V1_ConnectorService.Client(wrapping: client).importClient(req, options: options))
    }

    /// Returns the authorization URL, to be opened in the SYSTEM browser.
    func beginGoogleAuth() async throws -> URL {
        var req = Jarvis_V1_BeginAuthRequest(); req.principalID = ownerPrincipal; req.provider = "google"
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_ConnectorService.Client(wrapping: client).beginAuth(req, options: options)
        guard let url = URL(string: r.authorizationURL), url.host == "accounts.google.com" else { throw CoreConnectionError.rejected("URL di autorizzazione inatteso") }
        return url
    }

    func refreshGoogle() async throws -> ConnectorInfo {
        var req = Jarvis_V1_RefreshRequest(); req.principalID = ownerPrincipal; req.provider = "google"
        var options = CallOptions.defaults; options.timeout = .seconds(20)
        return connectorInfo(try await Jarvis_V1_ConnectorService.Client(wrapping: client).refresh(req, options: options))
    }

    /// Read-only call the owner asks for: recent mail headers or upcoming events. The Core holds the token.
    func readGoogle(operation: String, limit: Int = 5) async throws -> [GoogleItem] {
        var req = Jarvis_V1_ReadRequest(); req.principalID = ownerPrincipal; req.provider = "google"; req.operation = operation; req.limit = UInt32(limit)
        var options = CallOptions.defaults; options.timeout = .seconds(45)
        let r = try await Jarvis_V1_ConnectorService.Client(wrapping: client).read(req, options: options)
        return r.items.map { GoogleItem(title: $0.title, subtitle: $0.subtitle, when: $0.when, detail: $0.detail) }
    }

    func disconnectGoogle(forgetClient: Bool) async throws -> ConnectorInfo {
        var req = Jarvis_V1_DisconnectRequest(); req.principalID = ownerPrincipal; req.provider = "google"; req.forgetClient = forgetClient
        var options = CallOptions.defaults; options.timeout = .seconds(20)
        return connectorInfo(try await Jarvis_V1_ConnectorService.Client(wrapping: client).disconnect(req, options: options))
    }

    /// The owner's global memories (the Core applies policy and classification limits).
    func memories() async throws -> [MemoryItem] {
        var req = Jarvis_V1_MemoryListRequest()
        req.principalID = ownerPrincipal; req.scope = "global"; req.limit = 200
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_MemoryService.Client(wrapping: client).list(req, options: options)
        return r.records.map {
            MemoryItem(
                id: $0.memoryID, type: $0.memoryType, scope: $0.scope, classification: $0.classification, content: $0.content,
                sourceKind: $0.sourceKind, sourceRef: $0.sourceRef, confirmed: $0.confirmed, revision: $0.revision,
                updated: Date(timeIntervalSince1970: TimeInterval($0.updatedAt)), score: nil)
        }
    }

    /// Lexical search as the owner sees it; the Core states when no semantic index exists.
    func searchMemory(_ query: String) async throws -> (items: [MemoryItem], note: String) {
        var req = Jarvis_V1_MemorySearchRequest()
        req.principalID = ownerPrincipal; req.query = query; req.purpose = "owner_view"; req.limit = 20
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_MemoryService.Client(wrapping: client).search(req, options: options)
        let items = r.hits.map {
            MemoryItem(
                id: $0.memoryID, type: $0.memoryType, scope: $0.scope, classification: $0.classification, content: $0.excerpt,
                sourceKind: $0.sourceKind, sourceRef: $0.sourceRef, confirmed: $0.provenance >= 1, revision: 0, updated: Date(), score: $0.score)
        }
        return (items, r.semanticIndex)
    }

    /// Stores one owner-confirmed global memory (used by the portable-backup self-test and available to the UI).
    func remember(_ content: String) async throws -> String {
        var req = Jarvis_V1_RememberRequest()
        req.principalID = ownerPrincipal; req.memoryType = "semantic"; req.scope = "global"; req.classification = "internal"
        req.content = content; req.sourceKind = "owner_stated"; req.sourceRef = "settings"; req.confirmed = true; req.confidence = 1
        var options = CallOptions.defaults; options.timeout = .seconds(10)
        return try await Jarvis_V1_MemoryService.Client(wrapping: client).remember(req, options: options).memoryID
    }

    func forget(memory id: String) async throws {
        var req = Jarvis_V1_MemoryForgetRequest()
        req.principalID = ownerPrincipal; req.memoryID = id
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        _ = try await Jarvis_V1_MemoryService.Client(wrapping: client).forget(req, options: options)
    }

    /// Owner emergency control (suspend, safe mode, network isolation, emergency stop). Authenticated by the
    /// local peer credential only; the Core answers with the phase it actually reached.
    func control(_ action: Jarvis_V1_ControlAction, reason: String) async throws -> (phase: CorePhase, online: Bool, unknownEffects: UInt32) {
        var req = Jarvis_V1_ControlRequest(); req.action = action; req.reason = reason
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_ControlService.Client(wrapping: client).apply(req, options: options)
        return (Self.phase(r.phase), r.connectivity == .online, r.unknownEffects)
    }

    /// Everything the Core holds about the owner's memories, with provenance and history, as JSON.
    func exportMemories() async throws -> (json: String, disclosure: String) {
        var req = Jarvis_V1_MemoryExportRequest(); req.principalID = ownerPrincipal
        var options = CallOptions.defaults; options.timeout = .seconds(15)
        let r = try await Jarvis_V1_MemoryService.Client(wrapping: client).export(req, options: options)
        return (r.json, r.disclosure)
    }

    /// States of the principal's recent tool runs, by run id.
    func runStates() async throws -> [String: String] {
        var req = Jarvis_V1_ListRunsRequest()
        req.principalID = ownerPrincipal; req.limit = 100
        var options = CallOptions.defaults; options.timeout = .seconds(3)
        let r = try await Jarvis_V1_ToolService.Client(wrapping: client).listRuns(req, options: options)
        return Dictionary(r.runs.map { ($0.runID, $0.state) }, uniquingKeysWith: { a, _ in a })
    }

    func runs() async throws -> [RunRow] {
        var req = Jarvis_V1_ListRunsRequest(); req.principalID = ownerPrincipal; req.limit = 50
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_ToolService.Client(wrapping: client).listRuns(req, options: options)
        return r.runs.map { RunRow(id: $0.runID, tool: $0.tool, target: $0.target, state: $0.state, detail: $0.detail) }
    }

    func propose(tool: String, args: [(String, String)]) async throws -> ProposalInfo {
        var req = Jarvis_V1_ProposeRequest(); req.principalID = ownerPrincipal; req.tool = tool
        req.args = args.map {
            var a = Jarvis_V1_ToolArg(); a.name = $0.0; a.value = $0.1; return a
        }
        var options = CallOptions.defaults; options.timeout = .seconds(10)
        let r = try await Jarvis_V1_ToolService.Client(wrapping: client).propose(req, options: options)
        return ProposalInfo(runID: r.runID, tool: r.tool, target: r.target, risk: r.risk, requiresApproval: r.requiresApproval, diff: r.diff)
    }

    /// Runs a proposal. A write is approved first (the Core binds the approval to the exact arguments).
    func run(_ p: ProposalInfo) async throws -> RunOutcome {
        let tools = Jarvis_V1_ToolService.Client(wrapping: client)
        var options = CallOptions.defaults; options.timeout = .seconds(30)
        var e = Jarvis_V1_ExecuteRequest(); e.principalID = ownerPrincipal; e.runID = p.runID
        if p.requiresApproval {
            var a = Jarvis_V1_ApproveRequest(); a.principalID = ownerPrincipal; a.runID = p.runID
            let granted = try await tools.approve(a, options: options)
            e.approvalID = granted.approvalID; e.nonce = granted.nonce
        }
        let r = try await tools.execute(e, options: options)
        return RunOutcome(state: r.state, output: r.output, truncated: r.outputTruncated, detail: r.detail)
    }

    func cancel(run: String) async throws {
        var c = Jarvis_V1_CancelRunRequest(); c.principalID = ownerPrincipal; c.runID = run
        var options = CallOptions.defaults; options.timeout = .seconds(10)
        _ = try await Jarvis_V1_ToolService.Client(wrapping: client).cancel(c, options: options)
    }

    func agents() async throws -> [AgentRow] {
        var req = Jarvis_V1_ListAgentsRequest(); req.principalID = ownerPrincipal
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_AgentService.Client(wrapping: client).list(req, options: options)
        return r.agents.map {
            AgentRow(
                id: "\($0.agentID)@\($0.version)", agent: $0.agentID, version: $0.version, digest: $0.digest, state: $0.state, purpose: $0.purpose,
                tools: $0.tools, scopes: $0.dataScopes, model: $0.model, supervisor: $0.supervisor, maxToolCalls: $0.maxToolCalls, maxSeconds: $0.maxSeconds)
        }
    }

    func decide(agent: AgentRow, decision: String) async throws {
        var req = Jarvis_V1_DecideAgentRequest()
        req.principalID = ownerPrincipal; req.agentID = agent.agent; req.version = agent.version; req.reviewedDigest = agent.digest; req.decision = decision
        var options = CallOptions.defaults; options.timeout = .seconds(10)
        _ = try await Jarvis_V1_AgentService.Client(wrapping: client).decide(req, options: options)
    }

    /// The owner's decision on a proposal: approve (the Core binds it to the exact arguments and
    /// runs it) or cancel. Returns the final state and the Core's detail.
    func decide(run: String, approve: Bool) async throws -> (state: String, detail: String) {
        let tools = Jarvis_V1_ToolService.Client(wrapping: client)
        var options = CallOptions.defaults; options.timeout = .seconds(30)
        if !approve {
            var c = Jarvis_V1_CancelRunRequest(); c.principalID = ownerPrincipal; c.runID = run
            return (try await tools.cancel(c, options: options).state, "")
        }
        var a = Jarvis_V1_ApproveRequest(); a.principalID = ownerPrincipal; a.runID = run
        let granted = try await tools.approve(a, options: options)
        var e = Jarvis_V1_ExecuteRequest()
        e.principalID = ownerPrincipal; e.runID = run; e.approvalID = granted.approvalID; e.nonce = granted.nonce
        let r = try await tools.execute(e, options: options)
        return (r.state, r.detail)
    }

    private static func turn(_ t: Jarvis_V1_Turn) -> ChatTurn {
        ChatTurn(
            id: t.turnID, seq: t.seq, role: t.role, content: t.content, status: t.status, path: t.path,
            provider: t.provider, modelID: t.modelID, date: t.createdAt.date, runID: t.runID)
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
