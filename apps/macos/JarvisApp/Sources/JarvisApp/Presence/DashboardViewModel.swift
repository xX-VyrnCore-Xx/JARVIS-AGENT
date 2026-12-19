import AVFoundation
import AppKit
import Foundation
import JarvisClientKit
import JarvisCoreAPI
import Observation

enum NavItem: String, CaseIterable, Identifiable {
    case dashboard, chat, goals, agents, tools, memory, knowledge, connectors, security, analytics, system
    var id: String { rawValue }

    /// Sections shown in the header bar; the others are opened from Settings → Sezioni or the command palette.
    static let headerItems: [NavItem] = [.dashboard, .chat]
    static var settingsItems: [NavItem] { allCases.filter { !headerItems.contains($0) } }

    var title: String {
        switch self {
        case .dashboard: "Dashboard"
        case .chat: "Chat"
        case .goals: "Obiettivi"
        case .agents: "Agenti"
        case .tools: "Strumenti"
        case .memory: "Memoria"
        case .knowledge: "Conoscenza"
        case .security: "Sicurezza"
        case .connectors: "Connettori"
        case .analytics: "AI Analytics"
        case .system: "Sistema"
        }
    }

    var symbol: String {
        switch self {
        case .dashboard: "square.grid.2x2"
        case .chat: "bubble.left.and.bubble.right"
        case .goals: "target"
        case .agents: "person.2.wave.2"
        case .tools: "wrench.and.screwdriver"
        case .memory: "externaldrive"
        case .knowledge: "books.vertical"
        case .security: "lock.shield"
        case .connectors: "link"
        case .analytics: "chart.xyaxis.line"
        case .system: "cpu"
        }
    }

    var section: JarvisClientKit.Section {
        switch self {
        case .dashboard: .overview
        case .chat: .conversations
        case .goals: .goals
        case .agents: .agents
        case .tools: .tools
        case .memory: .memory
        case .knowledge: .knowledge
        case .security: .security
        case .connectors: .integrations
        case .analytics: .intelligence
        case .system: .system
        }
    }
}

struct Alert: Identifiable, Equatable { let id = UUID(); let tone: DS.Tone; let text: String }

/// Application state. Rendering, telemetry and Core communication stay in separate types; this
/// object only joins their results.
@MainActor @Observable
final class DashboardViewModel {
    // Navigation and preferences
    var selected: NavItem = .dashboard
    var reduceMotionOverride = false
    var showSearch = false

    // Telemetry
    private(set) var host: HostSample?
    private(set) var cpuHistory: [Double] = []
    private(set) var latencyHistory: [Double] = []
    private(set) var core: CoreSample?
    private(set) var overview: OverviewSample?
    private(set) var chatTurns: [ChatTurn] = []
    private(set) var conversations: [ConversationInfo] = []
    var showArchived = false
    private(set) var runStates: [String: String] = [:]
    private(set) var runNotes: [String: String] = [:]
    private(set) var chatBusy = false
    private(set) var chatError: String?
    private(set) var google: ConnectorInfo?
    private(set) var connectorMessage: String?
    private(set) var memories: [MemoryItem] = []
    // Local speech (REQ-VOC-003): off until the owner turns it on, never speaks without a real reply.
    let speech = SpeechPlayer()
    private(set) var speakReplies = UserDefaults.standard.bool(forKey: "jarvis.speak.replies")
    /// Always-listening mode: the microphone stays open, everything is recognized on the Mac and dropped unless it starts with "JARVIS".
    private(set) var wakeWordOn = UserDefaults.standard.bool(forKey: "jarvis.wake.word")
    private var awaitingCommand = false
    private var wakeTask: Task<Void, Never>?
    private(set) var speechNote: String?
    private var speakingTurn: (conversation: String, seq: UInt64)?
    private(set) var memoryNote = ""
    private(set) var memoryError: String?
    private(set) var memorySearched = false
    private var conversationID: String? = UserDefaults.standard.string(forKey: "jarvis.conversation.id")
    private(set) var link = ConnectionModel()
    private(set) var tasksPerMinute: Double?
    private(set) var lastError: String?

    // Voice
    private(set) var micAccess: MicAccess = MicMonitor.access
    private(set) var micCapturing = false
    private(set) var micLevel = 0.0
    /// What the voice input is doing right now, in words for the owner (nil = idle).
    private(set) var voiceStatus: String?

    // Presence
    private(set) var visualState: CoreVisualState = .offline

    // Power
    private(set) var lowPower = DashboardViewModel.powerSaving()
    private(set) var thermalPressure = ProcessInfo.processInfo.thermalState.rawValue >= ProcessInfo.ThermalState.serious.rawValue

    let socketPath: String
    private var connection: CoreConnection?
    private let sampler = HostSampler()
    private let mic = MicLevelMonitor()
    private var loop: Task<Void, Never>?
    private var counterWindow: [(Date, UInt64)] = []

    /// Low Power Mode throttles the scene. `JARVIS_IGNORE_POWER=1` exists only to benchmark full rate.
    nonisolated static func powerSaving() -> Bool {
        ProcessInfo.processInfo.isLowPowerModeEnabled && ProcessInfo.processInfo.environment["JARVIS_IGNORE_POWER"] != "1"
    }

    var reduceMotion: Bool { reduceMotionOverride || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
    var linkState: LinkState { link.state }

    init(socketPath: String) {
        self.socketPath = socketPath
        if let raw = ProcessInfo.processInfo.environment["JARVIS_START_SECTION"], let item = NavItem(rawValue: raw) { selected = item }
        mic.onLevel = { [weak self] in self?.micLevel = $0 }
        mic.onInterrupted = { [weak self] in self?.micInterrupted() }
    }

    func start() {
        guard loop == nil else { return }
        connection = try? CoreConnection(socketPath: socketPath)
        let conn = connection
        Task { await conn?.start() }
        loop = Task { [weak self] in
            var n = 0
            while !Task.isCancelled {
                await self?.tick(withMetrics: n % 2 == 0, slow: n % 5 == 0)
                n += 1
                try? await Task.sleep(for: self?.pollInterval ?? .seconds(1))
            }
        }
    }

    /// Consecutive polls the Core did not answer. Drives the slower polling while it is down and a fresh client after a long outage
    /// (a gRPC client is run only once, so a fresh one is the clean way back).
    @ObservationIgnored private var failedPolls = 0
    private var pollInterval: Duration { failedPolls > 5 ? .seconds(3) : .seconds(1) }
    private static let rebuildAfterFailedPolls = 20

    /// Re-arms the always-listening mode chosen in a previous run.
    func resumeWakeWordIfEnabled() { if wakeWordOn, !micCapturing { armWake() } }

    /// Opens a fresh connection (after the engine was restarted or its settings changed).
    func reconnect() {
        let c = connection
        loop?.cancel(); loop = nil; connection = nil
        Task { await c?.stop() }
        start()
    }

    /// Owner control sent to the Core; the note says what the Core really answered.
    private(set) var controlNote: String?
    func control(_ action: Jarvis_V1_ControlAction, reason: String) async {
        guard let connection else { controlNote = "Core non raggiungibile."; return }
        do {
            let r = try await connection.control(action, reason: reason)
            controlNote = "Core: \(r.phase), rete \(r.online ? "attiva" : "isolata")" + (r.unknownEffects > 0 ? ", \(r.unknownEffects) effetti incerti da verificare" : "")
        } catch {
            controlNote = "Il Core ha rifiutato o non ha risposto: \(error.localizedDescription)"
        }
    }

    /// Owner export of the memories; nil with `controlNote` set when the Core cannot provide it.
    func exportMemories() async -> (json: String, disclosure: String)? {
        guard let connection else { controlNote = "Core non raggiungibile."; return nil }
        do { return try await connection.exportMemories() } catch {
            controlNote = "Esportazione non riuscita: \(error.localizedDescription)"; return nil
        }
    }

    func stop() {
        loop?.cancel(); loop = nil
        mic.stop()
        let c = connection
        Task { await c?.stop() }
    }

    /// `slow` marks the ticks that also refresh what changes rarely (overview, connector); the rest only poll health and metrics.
    private func tick(withMetrics: Bool, slow: Bool) async {
        let s = sampler
        let hostSample = await Task.detached { s.sample() }.value
        host = hostSample
        if let c = hostSample.cpu { push(&cpuHistory, c, 60) }
        lowPower = Self.powerSaving()
        thermalPressure = ProcessInfo.processInfo.thermalState.rawValue >= ProcessInfo.ThermalState.serious.rawValue

        let now = Date()
        do {
            guard let connection else { throw CoreConnectionError.unreachable }
            let sample = try await connection.poll(withMetrics: withMetrics)
            var merged = sample
            if !withMetrics, let old = core { merged.counters = old.counters; merged.gauges = old.gauges }
            core = merged
            failedPolls = 0
            lastError = nil
            link.confirmed(at: now)
            push(&latencyHistory, sample.roundTrip * 1000, 60)
            if withMetrics { updateRate(merged.counters["tasks.dispatched"], at: now) }
            // Assign only on change: an @Observable write invalidates every view that read the property, even for an equal value.
            if slow {
                let o = try? await connection.overview(); if o != overview { overview = o }
                let g = try? await connection.connectorStatus(); if g != google { google = g }
                if let rows = try? await connection.agents(), rows != agentRows { agentRows = rows }
                await refreshNextEvent()
            }
            if selected == .chat, let states = try? await connection.runStates(), states != runStates { runStates = states }
        } catch {
            if ProcessInfo.processInfo.environment["JARVIS_DEBUG"] == "1" {
                FileHandle.standardError.write(Data("tick failed: \(error) socket=\(socketPath) connection=\(connection == nil ? "nil" : "ok")\n".utf8))
            }
            link.failed(at: now)
            failedPolls += 1
            if failedPolls % Self.rebuildAfterFailedPolls == 0 { reconnect() }
            core = nil
            overview = nil
            tasksPerMinute = nil
            lastError = "Core non raggiungibile su \(socketPath)"
        }
        link.tick(at: now)
        refreshPresence()
    }

    private func updateRate(_ counter: UInt64?, at now: Date) {
        guard let counter else { tasksPerMinute = nil; return }
        counterWindow.append((now, counter))
        counterWindow.removeAll { now.timeIntervalSince($0.0) > 60 }
        if let first = counterWindow.first, counterWindow.count > 1 {
            let dt = now.timeIntervalSince(first.0)
            tasksPerMinute = dt > 5 ? Double(counter &- first.1) / dt * 60 : nil
        }
    }

    private func push(_ a: inout [Double], _ v: Double, _ cap: Int) {
        a.append(v)
        if a.count > cap { a.removeFirst(a.count - cap) }
    }

    func refreshPresence() {
        var i = PresenceInputs()
        i.link = link.state
        i.phase = core?.phase ?? .unknown
        i.workloadActive = core?.workloadActive ?? false
        i.anyDependencyFailed = core?.dependencies.contains { $0.health == .failed } ?? false
        i.anyDependencyDegraded = core?.dependencies.contains { $0.health == .degraded } ?? false
        i.micCapturing = micCapturing
        i.speechPlaying = speech.speaking
        i.modelRequestInFlight = (overview?.inFlight ?? 0) > 0
        i.awaitingApproval = (overview?.pendingApprovals ?? 0) > 0
        visualState = Presence.derive(i)
    }

    /// Loads the persisted conversation, or leaves the list empty when there is none yet.
    /// Lists memories, or searches when `query` has words. Errors are shown, never hidden.
    func loadMemories(query: String = "") async {
        guard let connection else { memoryError = "Il Core non è raggiungibile."; return }
        let q = query.trimmingCharacters(in: .whitespaces)
        do {
            if q.isEmpty {
                memories = try await connection.memories(); memoryNote = ""; memorySearched = false
            } else {
                let r = try await connection.searchMemory(q); memories = r.items; memoryNote = r.note; memorySearched = true
            }
            memoryError = nil
        } catch { memoryError = "Il Core ha rifiutato la richiesta: \(error)" }
    }

    func forget(memory id: String, query: String) async {
        guard let connection else { return }
        do { try await connection.forget(memory: id); await loadMemories(query: query) } catch { memoryError = "Cancellazione non riuscita: \(error)" }
    }

    // MARK: Goals, automations, security, knowledge

    private(set) var goalRows: [GoalRow] = []
    private(set) var triggerRows: [TriggerRow] = []
    private(set) var autonomyInfo: AutonomyInfo?
    private(set) var auditInfo: AuditInfo?
    private(set) var incidentRows: [IncidentRow] = []
    private(set) var deviceRows: [DeviceRow] = []
    private(set) var panelNote: String?
    private(set) var knowledgeHits: [String] = []
    private(set) var knowledgeNote: String?
    private(set) var knowledgeBusy = false

    private func friendlyPanel(_ error: Error) -> String {
        let t = "\(error)"
        if t.contains("PermissionDenied") || t.contains("permission") { return "Il Core non ti ha dato il permesso: riavvia JARVIS per aggiornare i permessi." }
        if t.contains("FailedPrecondition") || t.contains("failedPrecondition") { return "Mossa non consentita nello stato attuale (per chiudere un obiettivo servono tutti i criteri confermati)." }
        if t.contains("InvalidArgument") || t.contains("invalidArgument") { return "Dati non validi: serve una descrizione, almeno un criterio misurabile e almeno un'azione consentita." }
        return "Il Core ha rifiutato la richiesta."
    }

    func loadGoals() async {
        guard let connection else { panelNote = "Il Core non è raggiungibile."; return }
        do {
            goalRows = try await connection.goals(); triggerRows = try await connection.triggers(); autonomyInfo = try await connection.autonomy(); panelNote = nil
        } catch { panelNote = friendlyPanel(error) }
    }

    func createGoal(description: String, criteria: [String], actions: [String], budget: Int, priority: Int, steps: [StepSpec] = []) async -> Bool {
        guard let connection else { return false }
        do { try await connection.createGoal(description: description, criteria: criteria, actions: actions, budget: budget, priority: priority, steps: steps) } catch {
            panelNote = friendlyPanel(error); return false
        }
        await loadGoals(); return true
    }

    func move(goal: GoalRow, to state: String) async {
        guard let connection else { return }
        do { try await connection.move(goal: goal.id, to: state); panelNote = nil } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func attest(goal: GoalRow, key: String, ok: Bool) async {
        guard let connection else { return }
        do { try await connection.attest(goal: goal.id, key: key, ok: ok); panelNote = nil } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func runNow(goal: GoalRow) async {
        guard let connection else { return }
        do { panelNote = try await connection.runGoalNow(goal.id) } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func addTrigger(goal: GoalRow, kind: String, everySeconds: Int, minuteOfDay: Int, eventDir: String = "") async {
        guard let connection else { return }
        do { try await connection.addTrigger(goal: goal.id, kind: kind, everySeconds: everySeconds, minuteOfDay: minuteOfDay, eventDir: eventDir); panelNote = nil } catch {
            panelNote = friendlyPanel(error)
        }
        await loadGoals()
    }

    func set(trigger: TriggerRow, enabled: Bool) async {
        guard let connection else { return }
        do { try await connection.set(trigger: trigger.id, enabled: enabled); panelNote = nil } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    /// Asks the Core for a one-time pairing code; the code lives only in memory and is cleared by the caller.
    func createPairingCode(device: String, principal: String? = nil) async -> String? {
        guard let connection else { return nil }
        do { return try await connection.createPairing(device: device, principal: principal) } catch { panelNote = friendlyPanel(error); return nil }
    }

    func setPolicy(_ p: AutonomyInfo) async {
        guard let connection else { return }
        do { try await connection.setPolicy(p); panelNote = "Limiti aggiornati." } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func setLevel(_ capability: String, _ level: Int) async {
        guard let connection else { return }
        do { try await connection.setLevel(capability, level); panelNote = nil } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func switchAutonomy(suspend: Bool) async {
        guard let connection else { return }
        do {
            let cancelled = try await connection.switchAutonomy(suspend: suspend)
            panelNote = suspend ? "Autonomia sospesa. Esecuzioni interrotte: \(cancelled)." : "Autonomia ripresa."
        } catch { panelNote = friendlyPanel(error) }
        await loadGoals()
    }

    func loadSecurity() async {
        guard let connection else { panelNote = "Il Core non è raggiungibile."; return }
        do {
            auditInfo = try await connection.audit(); incidentRows = try await connection.incidents(); deviceRows = try await connection.devices()
            autonomyInfo = try await connection.autonomy(); panelNote = nil
        } catch { panelNote = friendlyPanel(error) }
    }

    func revoke(device: DeviceRow) async {
        guard let connection else { return }
        do { try await connection.revoke(device: device.id); panelNote = nil } catch { panelNote = friendlyPanel(error) }
        await loadSecurity()
    }

    /// Looks the query up in what the owner asked JARVIS to remember and in the text of the workspace files. Lexical only: no
    /// embedding model is configured, so a different wording of the same idea is not found.
    func searchKnowledge(_ query: String) async {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let connection, !q.isEmpty else { return }
        knowledgeBusy = true; defer { knowledgeBusy = false }
        var lines: [String] = []
        do {
            let m = try await connection.searchMemory(q)
            lines += m.items.map { "Memoria · \($0.content)" }
            let p = try await connection.propose(tool: "fs.search", args: [("path", "."), ("query", q)])
            let out = try await connection.run(p)
            lines += out.output.split(separator: "\n").map { "File · \($0)" }
            knowledgeNote = lines.isEmpty ? "Nessun risultato per «\(q)» nei ricordi e nei file della cartella di lavoro." : nil
        } catch { knowledgeNote = friendlyPanel(error) }
        knowledgeHits = lines
    }

    // MARK: Live context shown in the navigation bar

    struct NextEvent: Equatable { var title: String; var when: String }
    private(set) var nextEvent: NextEvent?
    private var lastEventCheck = Date.distantPast

    /// The next calendar event, at most once every five minutes and only while Calendar is granted.
    func refreshNextEvent() async {
        guard let connection, let g = google, g.state == "CONNECTED", g.operations.contains("calendar.events.list"),
            Date().timeIntervalSince(lastEventCheck) > 300
        else {
            if google?.operations.contains("calendar.events.list") != true, nextEvent != nil { nextEvent = nil }
            return
        }
        lastEventCheck = Date()
        guard let item = try? await connection.readGoogle(operation: "calendar.events.list", limit: 1).first else { nextEvent = nil; return }
        nextEvent = NextEvent(title: String(item.title.prefix(40)), when: Self.shortWhen(item.when))
    }

    static func shortWhen(_ raw: String) -> String {
        let iso = ISO8601DateFormatter()
        if let d = iso.date(from: raw) {
            return Calendar.current.isDateInToday(d)
                ? d.formatted(.dateTime.hour().minute()) : d.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated).hour().minute())
        }
        let day = DateFormatter(); day.dateFormat = "yyyy-MM-dd"
        if let d = day.date(from: raw) { return d.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated)) }
        return raw
    }

    // MARK: Agents and tools screens

    private(set) var agentRows: [AgentRow] = []
    private(set) var agentNote: String?
    private(set) var toolRuns: [RunRow] = []
    private(set) var proposal: ProposalInfo?
    private(set) var toolOutcome: RunOutcome?
    private(set) var toolNote: String?
    private(set) var toolBusy = false

    func loadAgents() async {
        guard let connection else { agentNote = "Il Core non è raggiungibile."; return }
        do { agentRows = try await connection.agents(); agentNote = nil } catch { agentNote = "Elenco non disponibile: \(error)" }
    }

    func decide(agent: AgentRow, decision: String) async {
        guard let connection else { return }
        do { try await connection.decide(agent: agent, decision: decision); agentNote = nil } catch { agentNote = "Il Core ha rifiutato: \(error)" }
        await loadAgents()
    }

    private(set) var evaluation: EvaluationInfo?

    func loadEvaluation() async {
        guard let connection else { return }
        if let e = try? await connection.evaluation() { evaluation = e }
    }

    func loadToolRuns() async {
        guard let connection else { return }
        if let r = try? await connection.runs() { toolRuns = r }
    }

    func proposeTool(_ tool: String, args: [(String, String)]) async {
        guard let connection, !toolBusy else { return }
        toolBusy = true; toolOutcome = nil; toolNote = nil; proposal = nil
        defer { toolBusy = false }
        do { proposal = try await connection.propose(tool: tool, args: args) } catch { toolNote = "Il Core ha rifiutato: \(error)" }
        await loadToolRuns()
    }

    func runProposal() async {
        guard let connection, let p = proposal, !toolBusy else { return }
        toolBusy = true; defer { toolBusy = false }
        do { toolOutcome = try await connection.run(p); proposal = nil; toolNote = nil } catch { toolNote = "Esecuzione non riuscita: \(error)" }
        await loadToolRuns()
    }

    func discardProposal() async {
        guard let connection, let p = proposal else { return }
        try? await connection.cancel(run: p.runID)
        proposal = nil; toolNote = "Operazione annullata."
        await loadToolRuns()
    }

    /// Imports the owner's OAuth client file and, if it is accepted, goes straight on to the browser sign-in.
    func importGoogleClient(json: String, thenSignIn: Bool = true) async {
        guard let connection else { connectorMessage = "Il Core non è raggiungibile."; return }
        do {
            google = try await connection.importGoogleClient(json: json)
            connectorMessage = nil
        } catch {
            connectorMessage = Self.importProblem(error)
            return
        }
        if thenSignIn, google?.hasClient == true { await connectGoogle() }
    }

    /// Reads a dropped or chosen file and imports it. The file never leaves this Mac except into the Core's sealed store.
    func importGoogleClient(file url: URL) async {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        guard url.pathExtension.lowercased() == "json" else { connectorMessage = "Serve il file .json scaricato da Google Cloud (credenziali OAuth, tipo «Desktop»)."; return }
        guard let data = try? Data(contentsOf: url), data.count <= 8192, let text = String(data: data, encoding: .utf8) else {
            connectorMessage = "Il file non è leggibile o è troppo grande per essere un client OAuth."; return
        }
        await importGoogleClient(json: text)
    }

    private static func importProblem(_ error: Error) -> String {
        let t = "\(error)"
        if t.contains("PermissionDenied") || t.contains("permission") { return "Il Core non ti ha dato il permesso di importare: riavvia JARVIS per aggiornare i permessi." }
        return "Il file non è accettato: deve essere il JSON di un client OAuth di tipo «Desktop» (non «Web» né un account di servizio)."
    }
    /// Results of the owner's own test reads, by operation id; `googleReading` is the operation in flight.
    private(set) var googleResults: [String: [GoogleItem]] = [:]
    private(set) var googleReading: String?
    private(set) var googleReadError: [String: String] = [:]

    func readGoogle(_ operation: String) async {
        guard let connection, googleReading == nil else { return }
        googleReading = operation; googleReadError[operation] = nil
        defer { googleReading = nil }
        do { googleResults[operation] = try await connection.readGoogle(operation: operation) } catch {
            googleReadError[operation] = Self.friendly(error)
            google = try? await connection.connectorStatus()
        }
    }

    private static func friendly(_ error: Error) -> String {
        let t = "\(error)"
        if t.contains("API non abilitata") { return "Google ha negato la richiesta: abilita l'API Gmail o Calendar nel tuo progetto Google Cloud." }
        if t.contains("nuovo accesso") { return "Google ha rifiutato l'accesso: ricollega l'account." }
        if t.contains("non è raggiungibile") { return "Google non è raggiungibile: controlla la connessione." }
        if t.contains("permission") || t.contains("denied") { return "Permesso non concesso per questa operazione: ricollega l'account concedendolo." }
        return "Lettura non riuscita: \(t)"
    }

    func refreshGoogle() async { await runConnector { try await $0.refreshGoogle() } }
    func disconnectGoogle(forgetClient: Bool) async { await runConnector { try await $0.disconnectGoogle(forgetClient: forgetClient) } }

    /// Starts the browser sign-in; the page opens in the system browser, never inside the app.
    func connectGoogle() async {
        guard let connection else { return }
        do {
            let url = try await connection.beginGoogleAuth()
            connectorMessage = "Completa l'accesso nel browser di sistema: il Core attende il ritorno su questo Mac per 5 minuti."
            NSWorkspace.shared.open(url)
            google = try? await connection.connectorStatus()
        } catch { connectorMessage = "Il Core ha rifiutato: \(error)" }
    }

    private func runConnector(_ op: (CoreConnection) async throws -> ConnectorInfo) async {
        guard let connection else { connectorMessage = "Il Core non è raggiungibile."; return }
        do { google = try await op(connection); connectorMessage = nil } catch { connectorMessage = "Il Core ha rifiutato: \(error)" }
    }

    /// Loads the history list from the Core. With no conversation chosen on this device (a new install, or a second device paired
    /// with the owner), the most recent one is adopted: the Core, not the device, holds the history.
    func loadChat() async {
        guard let connection else { return }
        if let list = try? await connection.conversations(includeArchived: showArchived) {
            conversations = list
            if conversationID == nil, let newest = list.first { select(newest.id) }
        }
        guard let id = conversationID else { return }
        do { chatTurns = try await connection.turns(conversation: id); chatError = nil } catch {
            conversationID = nil; UserDefaults.standard.removeObject(forKey: "jarvis.conversation.id"); chatTurns = []
        }
    }

    private func select(_ id: String) {
        conversationID = id
        UserDefaults.standard.set(id, forKey: "jarvis.conversation.id")
    }

    /// Opens an older conversation from the Core's history.
    func openConversation(_ id: String) async {
        select(id); chatTurns = []; chatError = nil
        await loadChat()
    }

    /// Renames a conversation in the Core's history, so every paired device shows the new title.
    func renameConversation(_ id: String, to title: String) async {
        guard let connection else { return }
        do { try await connection.renameConversation(id, title: title); chatError = nil } catch { chatError = "Il Core non ha rinominato: \(error)" }
        await loadChat()
    }

    /// Hides a conversation from the default history (or restores it). Nothing is deleted: the ledger keeps every turn.
    func archiveConversation(_ id: String, archived: Bool) async {
        guard let connection else { return }
        do { try await connection.archiveConversation(id, archived: archived); chatError = nil } catch { chatError = "Il Core non ha archiviato: \(error)" }
        if archived, id == conversationID { startNewConversation() }
        await loadChat()
    }

    /// Starts a new conversation on the next message.
    func startNewConversation() {
        conversationID = nil; UserDefaults.standard.removeObject(forKey: "jarvis.conversation.id"); chatTurns = []
    }

    var currentConversationID: String? { conversationID }

    /// Sends one message. The Core answers (or says it cannot); nothing is invented here. The
    /// `clientTurnID` makes a retry after a lost reply return the stored answer, not a second one.
    func setSpeakReplies(_ on: Bool) {
        speakReplies = on
        UserDefaults.standard.set(on, forKey: "jarvis.speak.replies")
        if !on { stopSpeaking() }
    }

    /// Barge-in: silence now and tell the Core how much was heard.
    func stopSpeaking() {
        guard let heard = speech.bargeIn(), let t = speakingTurn, let connection else { refreshPresence(); return }
        speakingTurn = nil
        refreshPresence()
        Task { try? await connection.markDelivered(conversation: t.conversation, seq: t.seq, chars: heard) }
    }

    /// `spoken`: the question was said aloud, so the answer is said aloud too (voice in, voice out), even with the «Voce» toggle off.
    private func speak(_ turn: ChatTurn, conversation: String, spoken: Bool = false) async {
        guard speakReplies || spoken, turn.status == "final", turn.runID.isEmpty || !turn.content.isEmpty else { return }
        speech.onChange = { [weak self] in self?.refreshPresence() }
        do {
            speakingTurn = (conversation, turn.seq)
            try await speech.speak(turn.content)
            speechNote = nil
        } catch {
            speakingTurn = nil
            speechNote = "Voce non disponibile: \(error)"
            // Never fail silently: the owner asked by voice and must see why nothing was said.
            voiceStatus = speechNote
        }
    }

    func sendChat(_ text: String, spoken: Bool = false) async {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !chatBusy, let connection else { return }
        stopSpeaking()
        chatBusy = true; chatError = nil
        defer { chatBusy = false }
        do {
            let id: String
            if let existing = conversationID {
                id = existing
            } else {
                id = try await connection.createConversation(title: String(text.prefix(48)))
                conversationID = id
                UserDefaults.standard.set(id, forKey: "jarvis.conversation.id")
            }
            let clientTurn = UUID().uuidString
            var attempts = 0
            while true {
                do {
                    let r = try await connection.ask(conversation: id, clientTurnID: clientTurn, text: text)
                    chatTurns.append(r.user); chatTurns.append(r.reply)
                    await speak(r.reply, conversation: id, spoken: spoken)
                    return
                } catch {
                    attempts += 1
                    if attempts >= 2 { throw error }
                }
            }
        } catch {
            chatError = "Il Core non ha risposto: \(error)"
            await loadChat()
        }
    }

    /// Approve or reject a file proposal shown in the chat.
    func decide(run: String, approve: Bool) async {
        guard let connection else { return }
        do {
            let r = try await connection.decide(run: run, approve: approve)
            runStates[run] = r.state
            runNotes[run] = r.detail
        } catch {
            runNotes[run] = "Il Core ha rifiutato: \(error)"
        }
        if let states = try? await connection.runStates() { runStates = states }
    }

    /// Microphone button: listens until the sentence ends, recognizes it locally and sends it as a chat message.
    /// Without the engine or a model it only meters the level, and says why.
    /// Asks macOS for the microphone (shows the system prompt once) without starting to listen.
    func requestMicAccess() async {
        if MicLevelMonitor.access == .notDetermined { _ = await AVCaptureDevice.requestAccess(for: .audio) }
        micAccess = MicLevelMonitor.access
        refreshPresence()
    }

    func toggleMic() async {
        stopSpeaking()
        if micCapturing {
            mic.stop(); micCapturing = false; voiceStatus = nil
            if wakeWordOn { setWakeWord(false) }
        } else {
            let engine = Result { try WhisperEngine.locate() }
            let recorder: ((AVAudioFormat) -> UtteranceRecorder?)? = {
                guard case .success = engine else { return nil }
                return { [weak self] format in
                    UtteranceRecorder(format: format) { decision, samples in
                        Task { @MainActor in await self?.finishUtterance(decision, samples) }
                    }
                }
            }()
            micAccess = await mic.start(recordingTo: recorder)
            micCapturing = mic.capturing
            if micCapturing {
                switch engine {
                case .success: voiceStatus = "Ti ascolto…"
                case .failure(let e): voiceStatus = "Solo livello del microfono: \(e)"
                }
            }
        }
        refreshPresence()
    }

    /// Turns the always-listening mode on or off. Needs the same engine, model and microphone access as the button.
    func setWakeWord(_ on: Bool) {
        wakeWordOn = on
        UserDefaults.standard.set(on, forKey: "jarvis.wake.word")
        awaitingCommand = false
        wakeTask?.cancel()
        if on {
            if !speakReplies { setSpeakReplies(true) }
            armWake()
        } else if micCapturing {
            mic.stop(); micCapturing = false; voiceStatus = nil
            refreshPresence()
        }
    }

    /// The system stopped the microphone (device changed, sleep). The always-listening loop notices `micCapturing == false`
    /// and opens it again; a single press of the microphone button is simply over.
    private func micInterrupted() {
        micCapturing = false
        awaitingCommand = false
        voiceStatus = wakeWordOn ? "Microfono cambiato: riprendo l'ascolto…" : "Microfono interrotto."
        refreshPresence()
    }

    /// Opens the microphone again once JARVIS has finished speaking, so it never hears itself.
    private func armWake() {
        wakeTask?.cancel()
        wakeTask = Task { @MainActor [weak self] in
            var failures = 0
            while let self, self.wakeWordOn, !Task.isCancelled {
                if self.micCapturing || self.chatBusy || self.speech.speaking { try? await Task.sleep(for: .milliseconds(300)); continue }
                let engine = Result { try WhisperEngine.locate() }
                guard case .success = engine else {
                    if case .failure(let e) = engine { self.voiceStatus = "Parola di attivazione non disponibile: \(e)" }
                    self.wakeWordOn = false; UserDefaults.standard.set(false, forKey: "jarvis.wake.word")
                    return
                }
                let recorder: (AVAudioFormat) -> UtteranceRecorder? = { [weak self] format in
                    UtteranceRecorder(format: format) { decision, samples in
                        Task { @MainActor in await self?.finishUtterance(decision, samples) }
                    }
                }
                self.micAccess = await self.mic.start(recordingTo: recorder)
                self.micCapturing = self.mic.capturing
                if self.micCapturing {
                    self.voiceStatus = self.awaitingCommand ? "Ti ascolto…" : "In attesa: di' «JARVIS»"
                    failures = 0
                } else {
                    failures += 1
                    // Permission problems are permanent until the owner changes them; a missing device is usually temporary.
                    let permanent = self.micAccess == .denied || self.micAccess == .restricted || failures >= 6
                    if permanent {
                        self.voiceStatus = self.micAccess == .denied ? "Microfono non autorizzato: abilitalo in Impostazioni di Sistema" : "Microfono non disponibile"
                        self.wakeWordOn = false; UserDefaults.standard.set(false, forKey: "jarvis.wake.word")
                        self.refreshPresence(); return
                    }
                    self.voiceStatus = "Microfono non disponibile, riprovo…"
                    self.refreshPresence()
                    try? await Task.sleep(for: .seconds(min(30, 2 << failures)))
                    continue
                }
                self.refreshPresence()
                while self.micCapturing, !Task.isCancelled { try? await Task.sleep(for: .milliseconds(200)) }
            }
        }
    }

    private func finishUtterance(_ decision: Endpointer.Decision, _ samples: [Float]) async {
        guard micCapturing else { return }
        mic.stop(); micCapturing = false
        refreshPresence()
        guard decision != .gaveUp else {
            voiceStatus = wakeWordOn ? (awaitingCommand ? nil : "In attesa: di' «JARVIS»") : "Non ho sentito nulla."
            if awaitingCommand { awaitingCommand = false }
            return
        }
        if !wakeWordOn { voiceStatus = "Riconosco…" }
        do {
            let engine = try WhisperEngine.locate()
            let text = try await engine.transcribe(samples, language: "it")
            if !wakeWordOn { voiceStatus = nil; await sendChat(text, spoken: true); return }
            // Always-listening: only a sentence that starts a request with the name is used; anything else is dropped.
            if awaitingCommand {
                awaitingCommand = false; voiceStatus = nil
                await sendChat(WakeWord.match(text)?.command.isEmpty == false ? WakeWord.match(text)!.command : text, spoken: true)
            } else if let m = WakeWord.match(text) {
                if m.command.isEmpty { awaitingCommand = true; voiceStatus = "Dimmi…" } else { voiceStatus = nil; await sendChat(m.command, spoken: true) }
            }
        } catch {
            if !wakeWordOn { voiceStatus = "\(error)" }
        }
    }

    /// Operational notices derived from real conditions only.
    var alerts: [Alert] {
        var a: [Alert] = []
        switch link.state {
        case .offline: a.append(.init(tone: .failure, text: "Core non raggiungibile"))
        case .stale: a.append(.init(tone: .warning, text: "Dati dal Core non aggiornati"))
        default: break
        }
        if let core {
            if core.phase == .safeMode { a.append(.init(tone: .warning, text: "Core in modalità sicura")) }
            if !core.connectivityOnline { a.append(.init(tone: .warning, text: "Rete isolata o assente nel Core")) }
            for d in core.dependencies where d.health == .failed { a.append(.init(tone: .failure, text: "Dipendenza in errore: \(d.name)")) }
            if let n = core.gauges["alerts.open"], n > 0 { a.append(.init(tone: .warning, text: "\(Int(n)) allarmi aperti nel Core")) }
            if let n = core.gauges["incidents.open"], n > 0 { a.append(.init(tone: .failure, text: "\(Int(n)) incidenti aperti")) }
        }
        if lowPower { a.append(.init(tone: .working, text: "Risparmio energetico attivo: animazioni ridotte")) }
        if thermalPressure { a.append(.init(tone: .warning, text: "Pressione termica: qualità grafica ridotta")) }
        if micAccess == .denied { a.append(.init(tone: .warning, text: "Accesso al microfono negato")) }
        return a
    }
}

typealias MicMonitor = MicLevelMonitor
extension MicLevelMonitor {}
