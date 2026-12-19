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
    var engine: EngineSample?
}

/// What the Core measured about itself (counts from the database, latency, uptime). nil with an older Core.
struct EngineSample: Sendable, Equatable {
    var version: String, uptime: Int, pingMs: Int, databaseOK: Bool
    var memories: Int, agentsApproved: Int, agentsTotal: Int, goalsActive: Int, goalsTotal: Int
    var toolRuns24h: Int, auditRecords: Int, autonomySuspended: Bool
}

struct RunRow: Sendable, Equatable, Identifiable { var id: String, tool: String, target: String, state: String, detail: String }
struct ProposalInfo: Sendable, Equatable { var runID: String, tool: String, target: String, risk: String, requiresApproval: Bool, diff: String }
struct RunOutcome: Sendable, Equatable { var state: String, output: String, truncated: Bool, detail: String }
struct AgentRow: Sendable, Equatable, Identifiable {
    var id: String, agent: String, version: UInt32, digest: String, state: String, purpose: String
    var tools: [String], scopes: [String], model: String, supervisor: String, maxToolCalls: UInt64, maxSeconds: UInt64
}

struct GoalRow: Sendable, Equatable, Identifiable {
    var id: String, description: String, state: String, priority: Int, runsStarted: Int, budgetRuns: Int
    var met: Int, total: Int, needsReview: Bool, blockedBy: String, actions: [String], criteria: [String]
    var steps: [StepInfo] = [], results: [StepResult] = []
}
struct StepInfo: Sendable, Equatable, Identifiable { var id: Int, tool: String, args: String, criterion: String }
struct StepResult: Sendable, Equatable, Identifiable { var id: String, run: String, ord: Int, tool: String, state: String, detail: String, at: Int }
struct StepSpec: Sendable, Equatable, Identifiable {
    let id = UUID()
    var tool: String
    var args: [String: String]
    var criterion: String
}
struct LevelRow: Sendable, Equatable, Identifiable { var id: String, level: Int }
struct TriggerRow: Sendable, Equatable, Identifiable {
    var id: String, goalID: String, goal: String, kind: String, arg: Int, enabled: Bool, lastFire: Int, expires: Int, fires: Int
}
struct AutonomyInfo: Sendable, Equatable {
    var tzOffsetMin = 0
    var suspended: Bool, quietStart: Int, quietEnd: Int, maxPerDay: Int, maxConcurrent: Int, maxSeconds: Int, starts24h: Int
    var levels: [LevelRow] = []
}
struct AuditLine: Sendable, Equatable, Identifiable { var id: Int, at: Int, actor: String, action: String, subject: String, outcome: String }
struct AuditInfo: Sendable, Equatable { var intact: Bool, records: Int, problem: String, tail: [AuditLine] }
struct DeviceRow: Sendable, Equatable, Identifiable { var id: String, short: String, principal: String, pairedAt: Int, revokedAt: Int }
struct IncidentRow: Sendable, Equatable, Identifiable { var id: String, state: String, severity: String }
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

/// One conversation in the Core's history.
struct ConversationInfo: Sendable, Equatable, Identifiable {
    var id: String
    var title: String
    var lastActivity: Date?
    var turnCount: UInt64
    var archived = false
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
            databaseBytes: r.databaseSizeKnown ? r.databaseSizeBytes : nil,
            engine: r.hasEngine
                ? EngineSample(
                    version: r.engine.version, uptime: Int(r.engine.uptimeSecs), pingMs: Int(r.engine.databasePingMs), databaseOK: r.engine.databaseOk,
                    memories: Int(r.engine.memories), agentsApproved: Int(r.engine.agentsApproved), agentsTotal: Int(r.engine.agentsTotal),
                    goalsActive: Int(r.engine.goalsActive), goalsTotal: Int(r.engine.goalsTotal), toolRuns24h: Int(r.engine.toolRuns24H),
                    auditRecords: Int(r.engine.auditRecords), autonomySuspended: r.engine.autonomySuspended)
                : nil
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

    /// The owner's conversations held by the Core, newest activity first: the same list on every paired device.
    func conversations(limit: UInt32 = 50, includeArchived: Bool = false) async throws -> [ConversationInfo] {
        var req = Jarvis_V1_ListConversationsRequest()
        req.principalID = ownerPrincipal; req.limit = limit; req.includeArchived = includeArchived
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_ConversationService.Client(wrapping: client).listConversations(req, options: options)
        return r.conversations.map {
            ConversationInfo(id: $0.conversationID, title: $0.title, lastActivity: ISO8601DateFormatter().date(from: $0.lastActivity), turnCount: $0.turnCount, archived: $0.archived)
        }
    }

    func archiveConversation(_ id: String, archived: Bool) async throws {
        var req = Jarvis_V1_ArchiveConversationRequest()
        req.principalID = ownerPrincipal; req.conversationID = id; req.archived = archived
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        _ = try await Jarvis_V1_ConversationService.Client(wrapping: client).archiveConversation(req, options: options)
    }

    func renameConversation(_ id: String, title: String) async throws {
        var req = Jarvis_V1_RenameConversationRequest()
        req.principalID = ownerPrincipal; req.conversationID = id; req.title = title
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        _ = try await Jarvis_V1_ConversationService.Client(wrapping: client).renameConversation(req, options: options)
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

    /// A one-time pairing code (valid five minutes) for a new remote device. Shown once; the Core never logs it.
    func createPairing(device: String, principal: String? = nil) async throws -> String {
        var req = Jarvis_V1_ControlRequest(); req.action = .createPairing; req.principalID = principal ?? ownerPrincipal; req.reason = "owner pairs the device \(device.prefix(60))"
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        return try await Jarvis_V1_ControlService.Client(wrapping: client).apply(req, options: options).pairingCode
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

    func evaluation() async throws -> EvaluationInfo {
        var req = Jarvis_V1_EvaluationLatestRequest(); req.principalID = ownerPrincipal
        var options = CallOptions.defaults; options.timeout = .seconds(5)
        let r = try await Jarvis_V1_EvaluationService.Client(wrapping: client).latest(req, options: options)
        var rows: [EvaluationDomainRow] = []
        for d in r.domains {
            let baseline: Double? = d.hasBaseline ? d.baseline : nil
            let rules: Double? = d.hasRules ? d.rules : nil
            let trained: Double? = d.hasTrained ? d.trained : nil
            let ceiling: Double? = d.hasTrainedCeiling ? d.trainedCeiling : nil
            let testRules: Double? = d.hasTestRules ? d.testRules : nil
            var errors: [String] = []
            for e in d.errors {
                errors.append("\(e.exampleID) · \(e.field): atteso \(e.expected), ottenuto \(e.got)")
            }
            let row = EvaluationDomainRow(
                domain: d.domain, status: d.status, baseline: baseline, rules: rules,
                trained: trained, trainedCeiling: ceiling, testRules: testRules, errors: errors
            )
            rows.append(row)
        }
        var regressions: [String] = []
        for g in r.regressions {
            let before = String(format: "%.2f", g.before)
            let after = String(format: "%.2f", g.after)
            regressions.append("\(g.domain) · \(g.predictor): \(before) → \(after)")
        }
        return EvaluationInfo(
            available: r.available, reason: r.reason, datasetName: r.datasetName, datasetVersion: r.datasetVersion,
            contentHash: r.contentHash, evaluationsRecorded: Int(r.evaluationsRecorded), resultsSHA256: r.resultsSha256,
            fineTuning: r.fineTuning, domains: rows, regressions: regressions)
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

    // MARK: Goals, automations, security

    private var shortOptions: CallOptions { var o = CallOptions.defaults; o.timeout = .seconds(8); return o }

    func goals() async throws -> [GoalRow] {
        var r = Jarvis_V1_ListGoalsRequest(); r.principalID = ownerPrincipal
        return try await Jarvis_V1_AutomationService.Client(wrapping: client).listGoals(r, options: shortOptions).goals.map {
            GoalRow(
                id: $0.goalID, description: $0.description_p, state: $0.state, priority: Int($0.priority), runsStarted: Int($0.runsStarted),
                budgetRuns: Int($0.budgetRuns), met: Int($0.criteriaMet), total: Int($0.criteriaTotal), needsReview: $0.needsReview,
                blockedBy: $0.blockedBy, actions: $0.scopeActions, criteria: $0.criteria,
                steps: $0.steps.map { StepInfo(id: Int($0.ord), tool: $0.tool, args: $0.args, criterion: $0.criterionKey) },
                results: $0.results.map { StepResult(id: "\($0.runID)-\($0.ord)", run: $0.runID, ord: Int($0.ord), tool: $0.tool, state: $0.state, detail: $0.detail, at: Int($0.at)) })
        }
    }

    func createGoal(description: String, criteria: [String], actions: [String], budget: Int, priority: Int, steps: [StepSpec] = []) async throws {
        var r = Jarvis_V1_CreateGoalRequest()
        r.principalID = ownerPrincipal; r.description_p = description; r.criteria = criteria; r.actions = actions
        r.budgetRuns = Int32(budget); r.priority = Int32(priority)
        r.steps = steps.map {
            var x = Jarvis_V1_GoalStepSpec(); x.tool = $0.tool; x.args = $0.args; x.criterionKey = $0.criterion; return x
        }
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).createGoal(r, options: shortOptions)
    }

    func move(goal: String, to state: String) async throws {
        var r = Jarvis_V1_MoveGoalRequest(); r.principalID = ownerPrincipal; r.goalID = goal; r.to = state
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).moveGoal(r, options: shortOptions)
    }

    func attest(goal: String, key: String, ok: Bool) async throws {
        var r = Jarvis_V1_AttestRequest(); r.principalID = ownerPrincipal; r.goalID = goal; r.key = key; r.ok = ok; r.detail = "confermato dal proprietario"
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).attest(r, options: shortOptions)
    }

    func triggers() async throws -> [TriggerRow] {
        var r = Jarvis_V1_ListTriggersRequest(); r.principalID = ownerPrincipal
        return try await Jarvis_V1_AutomationService.Client(wrapping: client).listTriggers(r, options: shortOptions).triggers.map {
            TriggerRow(
                id: $0.triggerID, goalID: $0.goalID, goal: $0.goal, kind: $0.kind, arg: Int($0.arg), enabled: $0.enabled, lastFire: Int($0.lastFire),
                expires: Int($0.expires), fires: Int($0.fires))
        }
    }

    /// Starts one run of an ACTIVE goal now. Returns a sentence for the owner: either that it started or why it did not.
    func runGoalNow(_ goal: String) async throws -> String {
        var r = Jarvis_V1_RunGoalNowRequest(); r.principalID = ownerPrincipal; r.goalID = goal
        let a = try await Jarvis_V1_AutomationService.Client(wrapping: client).runGoalNow(r, options: shortOptions)
        switch a.outcome {
        case "started": return "Avviato: i risultati dei passi compaiono qui sotto."
        case "held": return "Non avviato: \(Self.holdText(a.reason))."
        case "duplicate": return "Già avviato."
        default: return "Non avviato: \(a.reason == "unknown_trigger" ? "l'obiettivo non è attivo" : a.reason)."
        }
    }

    private static func holdText(_ reason: String) -> String {
        [
            "autonomy is suspended": "l'autonomia è sospesa",
            "quiet hours": "sono in corso gli orari di silenzio",
            "the daily limit is used up": "il limite giornaliero è esaurito",
            "too many runs are live": "ci sono già troppe esecuzioni in corso",
            "wait a minute between manual runs": "attendi un minuto tra due avvii manuali",
            "the schedule expired": "la programmazione è scaduta",
            "the goal's own run budget is used up": "il budget di avvii dell'obiettivo è esaurito",
        ][reason] ?? reason
    }

    func addTrigger(goal: String, kind: String, everySeconds: Int, minuteOfDay: Int, eventDir: String = "") async throws {
        var r = Jarvis_V1_AddTriggerRequest()
        r.principalID = ownerPrincipal; r.goalID = goal; r.kind = kind; r.everySeconds = Int64(everySeconds); r.minuteOfDay = Int64(minuteOfDay)
        r.tzOffsetMin = Int64(TimeZone.current.secondsFromGMT() / 60); r.validDays = 90; r.eventDir = eventDir
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).addTrigger(r, options: shortOptions)
    }

    func set(trigger: String, enabled: Bool) async throws {
        var r = Jarvis_V1_SetTriggerRequest(); r.principalID = ownerPrincipal; r.triggerID = trigger; r.enabled = enabled
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).setTrigger(r, options: shortOptions)
    }

    func autonomy() async throws -> AutonomyInfo {
        var r = Jarvis_V1_AutonomyRequest(); r.principalID = ownerPrincipal
        let a = try await Jarvis_V1_AutomationService.Client(wrapping: client).autonomy(r, options: shortOptions)
        return AutonomyInfo(
            tzOffsetMin: Int(a.tzOffsetMin), suspended: a.suspended, quietStart: Int(a.quietStart), quietEnd: Int(a.quietEnd), maxPerDay: Int(a.maxRunsPerDay),
            maxConcurrent: Int(a.maxConcurrent), maxSeconds: Int(a.maxRunSecs), starts24h: Int(a.starts24H),
            levels: a.levels.map { LevelRow(id: $0.capability, level: Int($0.level)) })
    }

    func setPolicy(_ p: AutonomyInfo) async throws {
        var r = Jarvis_V1_SetPolicyRequest()
        r.principalID = ownerPrincipal; r.quietStart = Int64(p.quietStart); r.quietEnd = Int64(p.quietEnd); r.tzOffsetMin = Int64(p.tzOffsetMin)
        r.maxRunsPerDay = UInt32(p.maxPerDay); r.maxConcurrent = UInt32(p.maxConcurrent); r.maxRunSecs = Int64(p.maxSeconds)
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).setPolicy(r, options: shortOptions)
    }

    func setLevel(_ capability: String, _ level: Int) async throws {
        var r = Jarvis_V1_SetLevelRequest(); r.principalID = ownerPrincipal; r.capability = capability; r.level = Int32(level)
        _ = try await Jarvis_V1_AutomationService.Client(wrapping: client).setLevel(r, options: shortOptions)
    }

    func switchAutonomy(suspend: Bool) async throws -> Int {
        var r = Jarvis_V1_AutonomySwitchRequest(); r.principalID = ownerPrincipal; r.suspend = suspend
        return Int(try await Jarvis_V1_AutomationService.Client(wrapping: client).setAutonomy(r, options: shortOptions).runsCancelled)
    }

    func audit(limit: Int = 40) async throws -> AuditInfo {
        var r = Jarvis_V1_AuditRequest(); r.principalID = ownerPrincipal; r.limit = Int32(limit)
        let a = try await Jarvis_V1_SecurityService.Client(wrapping: client).audit(r, options: shortOptions)
        return AuditInfo(
            intact: a.intact, records: Int(a.records), problem: a.problem,
            tail: a.tail.map { AuditLine(id: Int($0.seq), at: Int($0.at), actor: $0.actor, action: $0.action, subject: $0.subject, outcome: $0.outcome) })
    }

    func incidents() async throws -> [IncidentRow] {
        var r = Jarvis_V1_IncidentsRequest(); r.principalID = ownerPrincipal
        return try await Jarvis_V1_SecurityService.Client(wrapping: client).incidents(r, options: shortOptions).incidents.map { IncidentRow(id: $0.incidentID, state: $0.state, severity: $0.severity) }
    }

    func devices() async throws -> [DeviceRow] {
        var r = Jarvis_V1_DevicesRequest(); r.principalID = ownerPrincipal
        return try await Jarvis_V1_SecurityService.Client(wrapping: client).devices(r, options: shortOptions).devices.map {
            DeviceRow(id: $0.fingerprint, short: $0.short, principal: $0.principal, pairedAt: Int($0.pairedAt), revokedAt: Int($0.revokedAt))
        }
    }

    func revoke(device fingerprint: String) async throws {
        var r = Jarvis_V1_RevokeDeviceByPrintRequest(); r.principalID = ownerPrincipal; r.fingerprint = fingerprint
        _ = try await Jarvis_V1_SecurityService.Client(wrapping: client).revokeDevice(r, options: shortOptions)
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

/// Latest recorded benchmark as the Core read it from disk. Absent figures stay `nil`; nothing is estimated.
struct EvaluationDomainRow: Identifiable, Sendable {
    var id: String { domain }
    let domain: String, status: String
    let baseline: Double?, rules: Double?, trained: Double?, trainedCeiling: Double?, testRules: Double?
    let errors: [String]
}

struct EvaluationInfo: Sendable {
    let available: Bool, reason: String
    let datasetName: String, datasetVersion: String, contentHash: String
    let evaluationsRecorded: Int, resultsSHA256: String, fineTuning: String
    let domains: [EvaluationDomainRow]
    let regressions: [String]
}
