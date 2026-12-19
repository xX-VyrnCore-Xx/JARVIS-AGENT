import AVFoundation
import AppKit
import Darwin
import Foundation
import Observation

enum SetupStep: Int, CaseIterable { case welcome, engine, voice, provider, ready }

enum EnginePhase: Equatable { case idle, working(String), done, failed(String) }

/// Drives the first-run wizard and the start of the local engine.
@MainActor @Observable
final class SetupModel {
    enum Mode: Equatable { case starting, wizard, running, failed(String) }

    private(set) var mode: Mode = .starting
    var step: SetupStep = .welcome
    private(set) var engine: EnginePhase = .idle
    private(set) var micAccess: MicAccess = MicLevelMonitor.access
    var nimKey = ""
    var nimAccepted = false
    var state = SetupState()
    let runtime: LocalRuntime

    init(runtime: LocalRuntime = LocalRuntime()) { self.runtime = runtime }

    /// Called once at launch.
    func boot() async {
        let rt = runtime
        // A development build (no bundled engine) or an already running Core goes straight to the dashboard.
        if !rt.isBundled || rt.coreIsUp() {
            mode = .running
            startInboxWatcher()
            return
        }
        state = rt.loadState()
        // No wizard on install or update: the engine is prepared with safe defaults, silently. Voice permission and the
        // optional provider key are asked in Settings when the owner wants them. The wizard stays reachable from there.
        if !state.completed {
            state.completed = true
            try? rt.saveState(state)
        }
        await startEngine()
    }

    func startEngine() async {
        mode = .starting
        let rt = runtime, st = state
        let r = await Task.detached { Result { try rt.start(st) } }.value
        switch r {
        case .success:
            mode = .running
            startInboxWatcher()
        case .failure(let e): mode = .failed(e.localizedDescription)
        }
    }

    /// Wizard step "engine": creates the database and keys, then starts everything for real.
    func prepareEngine() async {
        engine = .working("Creazione del database locale e delle chiavi…")
        let rt = runtime, st = state
        let r = await Task.detached {
            Result {
                try rt.provision(); try rt.start(st)
            }
        }.value
        switch r {
        case .success: engine = .done
        case .failure(let e): engine = .failed(e.localizedDescription)
        }
    }

    func requestMicrophone() async {
        _ = await AVCaptureDevice.requestAccess(for: .audio)
        micAccess = MicLevelMonitor.access
    }

    func openMicrophoneSettings() {
        if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") { NSWorkspace.shared.open(u) }
    }

    var canUseProvider: Bool { nimAccepted && nimKey.trimmingCharacters(in: .whitespacesAndNewlines).count >= 20 }

    /// Saves the optional provider key (file mode 0600, never logged) and restarts the Core so it takes effect.
    func saveProvider() async {
        guard canUseProvider else { return }
        let rt = runtime, key = nimKey
        state.nimEnabled = true
        nimKey = ""
        let st = state
        let r = await Task.detached {
            Result {
                try rt.storeNIMKey(key); rt.stop(); try rt.start(st)
            }
        }.value
        if case .failure(let e) = r { engine = .failed(e.localizedDescription); state.nimEnabled = false }
    }

    // MARK: Settings operations (the engine runs from the app bundle; these act on it for real)

    private(set) var engineBusy = false
    private(set) var settingsNote: String?
    private(set) var deviceRequests: [SettingsRequest] = []
    @ObservationIgnored fileprivate var inboxTask: Task<Void, Never>?
    private(set) var remoteFingerprint: String?
    var providerKey = ""
    var providerModel = ""
    var providerAccepted = false

    var hasProviderKey: Bool { runtime.hasNIMKey }
    var telegramToken = ""
    var telegramIDs = ""
    var briefOn = false
    var briefAt = "08:00"
    var remindOn = false
    var remindMinutes = 15
    var securityOn = false
    var learnOn = false
    var hasTelegramToken: Bool { runtime.hasTelegramToken }
    var githubToken = ""
    var githubUser = ""
    var hasGithubToken: Bool { runtime.hasGithubToken }
    var webSearchKey = ""
    var hasWebSearchKey: Bool { runtime.hasWebSearchKey }

    func loadSettings() {
        if runtime.isBundled { state = runtime.loadState() }
        providerModel = state.nimModel
        telegramIDs = state.telegramIDs
        githubUser = state.githubUser
        briefOn = !state.briefAt.isEmpty
        if briefOn { briefAt = state.briefAt }
        remindOn = state.remindMinutes > 0
        if remindOn { remindMinutes = state.remindMinutes }
        securityOn = state.securityWatch
        learnOn = state.learnWatch
    }

    /// Runs `work` off the main thread with the engine stopped around it, then starts it again.
    private func withEngineRestart(_ done: String, _ work: @escaping @Sendable (LocalRuntime, SetupState) throws -> Void, mutate: (inout SetupState) -> Void) async {
        guard runtime.isBundled else { settingsNote = "Questa è una build di sviluppo: il motore non è gestito dall'app."; return }
        engineBusy = true; defer { engineBusy = false }
        mutate(&state)
        let rt = runtime, st = state
        let r = await Task.detached {
            Result {
                try work(rt, st); rt.stop(); try rt.start(st); try rt.saveState(st)
            }
        }.value
        switch r {
        case .success: settingsNote = done
        case .failure(let e): settingsNote = "Operazione non riuscita: \(e.localizedDescription)"
        }
    }

    /// Private IPv4 addresses of this Mac the remote listener may bind to (never a wildcard). Read at run time, so a
    /// different Mac or network just shows different choices.
    nonisolated static func localAddresses() -> [String] {
        var out: [String] = []
        var head: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&head) == 0, let first = head else { return [] }
        defer { freeifaddrs(head) }
        for p in sequence(first: first, next: { $0.pointee.ifa_next }) {
            guard let sa = p.pointee.ifa_addr, sa.pointee.sa_family == UInt8(AF_INET), p.pointee.ifa_flags & UInt32(IFF_UP) != 0 else { continue }
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            guard getnameinfo(sa, socklen_t(sa.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0 else { continue }
            let ip = String(cString: host)
            let o = ip.split(separator: ".").compactMap { Int($0) }
            let isPrivate = o.count == 4 && (o[0] == 10 || (o[0] == 172 && (16...31).contains(o[1])) || (o[0] == 192 && o[1] == 168) || (o[0] == 100 && (64...127).contains(o[1])))
            if isPrivate { out.append(ip) }
        }
        return Array(Set(out)).sorted()
    }

    /// Turns the remote listener on (bound to one chosen private address) or off, and restarts the engine.
    func applyRemote(enabled: Bool, address: String, port: Int) async {
        if enabled, !Self.localAddresses().contains(address) { settingsNote = "Scegli un indirizzo di rete privata di questo Mac."; return }
        guard (1024...65535).contains(port) else { settingsNote = "La porta deve essere tra 1024 e 65535."; return }
        await withEngineRestart(
            enabled ? "Listener remoto attivo su \(address):\(port). Solo dispositivi abbinati possono usarlo." : "Listener remoto spento.",
            { _, _ in },
            mutate: {
                $0.remoteEnabled = enabled; $0.remoteAddress = enabled ? address : nil; $0.remotePort = port
            })
        remoteFingerprint = enabled ? runtime.identityFingerprint() : nil
    }

    func loadRemoteFingerprint() { remoteFingerprint = state.remoteEnabled ? runtime.identityFingerprint() : nil }

    func restartEngine() async {
        await withEngineRestart("Motore riavviato.", { _, _ in }, mutate: { _ in })
    }

    func applyProvider() async {
        guard providerAccepted else { settingsNote = "Conferma prima l'informativa sulla privacy."; return }
        let key = providerKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let model = providerModel.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (key.count >= 20 || runtime.hasNIMKey), !model.isEmpty else { settingsNote = "Inserisci una chiave valida e un modello."; return }
        providerKey = ""
        await withEngineRestart(
            "Modello collegato: il Core è stato riavviato con la nuova configurazione.",
            { rt, _ in
                if key.count >= 20 { try rt.storeNIMKey(key) }
            },
            mutate: {
                $0.nimEnabled = true; $0.nimModel = model
            })
    }

    /// Connects the Telegram bot. The token goes straight from the field into a private file; it is never logged or sent anywhere else.
    func applyTelegram() async {
        let token = telegramToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let ids = telegramIDs.split(whereSeparator: { $0 == "," || $0 == " " }).map(String.init)
        guard !ids.isEmpty, ids.allSatisfy({ Int64($0).map { $0 > 0 } ?? false }) else {
            settingsNote = "Inserisci uno o più ID Telegram numerici, separati da virgola."; return
        }
        guard token.count >= 30 || runtime.hasTelegramToken else { settingsNote = "Inserisci il token del bot."; return }
        let parts = briefAt.split(separator: ":").compactMap { Int($0) }
        if briefOn, !(parts.count == 2 && (0..<24).contains(parts[0]) && (0..<60).contains(parts[1])) {
            settingsNote = "L'ora del riepilogo deve essere HH:MM, per esempio 08:00."; return
        }
        telegramToken = ""
        let joined = ids.joined(separator: ",")
        let brief = briefOn ? String(format: "%02d:%02d", parts[0], parts[1]) : ""
        let remind = remindOn ? min(max(remindMinutes, 1), 240) : 0
        await withEngineRestart(
            "Bot Telegram collegato: rispondo solo agli ID autorizzati.",
            { rt, _ in
                if token.count >= 30 { try rt.storeTelegramToken(token) }
            },
            mutate: {
                $0.telegramEnabled = true; $0.telegramIDs = joined; $0.briefAt = brief; $0.remindMinutes = remind; $0.securityWatch = securityOn; $0.learnWatch = learnOn
            })
    }

    /// The folder JARVIS works in. An existing, writable directory outside the app's own state; the Core restarts to use it.
    func chooseWorkspace(_ url: URL?) async {
        if let url {
            var isDir: ObjCBool = false
            guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), isDir.boolValue, FileManager.default.isWritableFile(atPath: url.path),
                url.path != NSHomeDirectory(), url.path != "/"
            else { settingsNote = "Scegli una cartella di lavoro esistente e scrivibile (non la cartella Home)."; return }
        }
        let path = url?.standardizedFileURL.path
        await withEngineRestart(
            path.map { "Workspace impostato: \($0). JARVIS può creare, spostare e cestinare lì, sempre con la tua approvazione." } ?? "Workspace riportato a quello predefinito.",
            { _, _ in },
            mutate: { $0.workspacePath = path })
    }

    var workspaceLabel: String { state.workspacePath ?? runtime.paths.workspace.path }

    /// Turns an already configured bot on or off without touching the token: on restarts the Core with the saved ids and notices.
    func setTelegramActive(_ on: Bool) async {
        guard !on || (runtime.hasTelegramToken && !state.telegramIDs.isEmpty) else {
            settingsNote = "Salva prima token e ID con «Collega il bot»."; return
        }
        await withEngineRestart(
            on ? "Bot Telegram attivo con la configurazione di JARVIS." : "Bot Telegram in pausa: il token resta salvato.",
            { _, _ in },
            mutate: { $0.telegramEnabled = on })
    }

    var telegramActive: Bool { state.telegramEnabled && runtime.hasTelegramToken }

    func removeTelegram() async {
        await withEngineRestart("Bot Telegram scollegato e token eliminato.", { rt, _ in rt.removeTelegramToken() }, mutate: { $0.telegramEnabled = false })
    }

    /// Connects GitHub. The token goes straight from the field into a private file; it is never logged or sent anywhere but GitHub.
    func applyGithub() async {
        let token = githubToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let user = githubUser.trimmingCharacters(in: .whitespacesAndNewlines)
        let valid = !user.isEmpty && user.count <= 39 && user.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
        guard valid else { settingsNote = "Inserisci il tuo nome utente GitHub (lettere, numeri e trattini)."; return }
        guard token.count >= 20 || runtime.hasGithubToken else { settingsNote = "Inserisci il token di accesso GitHub."; return }
        githubToken = ""
        await withEngineRestart(
            "GitHub collegato: ogni modifica ti sarà chiesta prima di essere eseguita.",
            { rt, _ in
                if token.count >= 20 { try rt.storeGithubToken(token) }
            },
            mutate: {
                $0.githubEnabled = true; $0.githubUser = user
            })
    }

    /// Turns on the web search. The key goes straight from the field into a private file; it is only sent, as a bearer, to the search provider.
    func applyWebSearch() async {
        let key = webSearchKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard key.count >= 16 || runtime.hasWebSearchKey else { settingsNote = "Inserisci la chiave del servizio di ricerca."; return }
        webSearchKey = ""
        await withEngineRestart(
            "Ricerca web attiva: la frase cercata esce verso il servizio di ricerca, ogni richiesta è nell'audit.",
            { rt, _ in
                if key.count >= 16 { try rt.storeWebSearchKey(key) }
            },
            mutate: { $0.webSearchEnabled = true })
    }

    func removeWebSearch() async {
        await withEngineRestart("Ricerca web disattivata e chiave eliminata.", { rt, _ in rt.removeWebSearchKey() }, mutate: { $0.webSearchEnabled = false })
    }

    func removeGithub() async {
        await withEngineRestart("GitHub scollegato e token eliminato.", { rt, _ in rt.removeGithubToken() }, mutate: { $0.githubEnabled = false })
    }

    /// Turns the weather lookups on or off (the Core is restarted). Only the place and approximate coordinates are sent to Open-Meteo.
    func setWeather(_ on: Bool) async {
        await withEngineRestart(on ? "Meteo attivo: il Core può interrogare Open-Meteo." : "Meteo disattivato.", { _, _ in }, mutate: { $0.weatherEnabled = on })
    }

    func removeProvider() async {
        await withEngineRestart("Chiave rimossa: JARVIS usa solo le funzioni locali.", { rt, _ in rt.removeNIMKey() }, mutate: { $0.nimEnabled = false })
        providerAccepted = false
    }

    func repeatSetup() {
        state.completed = false
        try? runtime.saveState(state)
        engine = .idle; step = .welcome; micAccess = MicLevelMonitor.access
        runtime.stop()
        mode = .wizard
    }

    /// Deletes all local data after the owner confirmed in the UI. The app quits afterwards.
    func eraseEverythingAndQuit() async {
        let rt = runtime
        engineBusy = true
        await Task.detached { rt.eraseEverything() }.value
        NSApplication.shared.terminate(nil)
    }

    // MARK: Moving to another Mac (portable backup)

    var restoreFile: URL?
    var restorePassphrase = ""
    var showRestore = false
    private(set) var restoring = false
    private(set) var restoreNote: String?
    var backupPassphrase = ""
    private(set) var backupNote: String?

    func chooseRestoreFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.data]
        panel.message = "Scegli il file di backup creato da JARVIS su un altro Mac"
        if panel.runModal() == .OK { restoreFile = panel.url }
    }

    /// Fresh install only: puts the owner's data and keys from a portable backup in place, starts the engine, continues the wizard.
    func restoreFromBackup() async {
        guard let file = restoreFile else { restoreNote = "Scegli prima il file di backup."; return }
        restoring = true; defer { restoring = false }
        let rt = runtime, pass = restorePassphrase, st = state
        engine = .working("Ripristino del backup…")
        let r = await Task.detached {
            Result {
                let next = try rt.restorePortableBackup(from: file, passphrase: pass, state: st)
                try rt.start(next)
                try rt.saveState(next)
                return next
            }
        }.value
        restorePassphrase = ""
        switch r {
        case .success(let next):
            state = next; engine = .done; restoreNote = nil; showRestore = false
            step = .voice
        case .failure(let e):
            engine = .idle; restoreNote = e.localizedDescription
        }
    }

    /// Writes the portable backup the owner can carry to a new Mac.
    func createBackup() async {
        guard runtime.isBundled else { backupNote = "Questa è una build di sviluppo: il motore non è gestito dall'app."; return }
        let panel = NSSavePanel()
        let day = ISO8601DateFormatter().string(from: Date()).prefix(10)
        panel.nameFieldStringValue = "JARVIS-\(day).jarvisbackup"
        panel.message = "Il file contiene i tuoi dati e le chiavi, protetti dalla password che hai scelto."
        guard panel.runModal() == .OK, let url = panel.url else { backupNote = "Backup annullato."; return }
        engineBusy = true; defer { engineBusy = false }
        let rt = runtime, pass = backupPassphrase, st = state
        let r = await Task.detached { Result { try rt.createPortableBackup(to: url, passphrase: pass, state: st) } }.value
        switch r {
        case .success: backupNote = "Backup salvato in \(url.path). Conserva la password: senza non si può ripristinare."; backupPassphrase = ""
        case .failure(let e): backupNote = e.localizedDescription
        }
    }

    func next() { if let n = SetupStep(rawValue: step.rawValue + 1) { step = n } }
    func back() { if let p = SetupStep(rawValue: step.rawValue - 1) { step = p } }

    func finish() {
        state.completed = true
        try? runtime.saveState(state)
        mode = .running
    }

    func shutdown() { if runtime.isBundled { runtime.stop() } }
}

// MARK: - Requests from paired devices (ADR-048)

extension SetupModel {
    /// Reads the inbox every few seconds and publishes what a device may read (never a secret). Idempotent.
    func startInboxWatcher() {
        guard runtime.isBundled, inboxTask == nil else { return }
        inboxTask = Task { [weak self] in
            while !Task.isCancelled {
                self?.refreshInbox()
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    func refreshInbox() {
        let dir = runtime.paths.settingsInbox
        let files = (try? FileManager.default.contentsOfDirectory(at: dir.appendingPathComponent("requests"), includingPropertiesForKeys: nil)) ?? []
        let found = files.filter { $0.pathExtension == "json" }.compactMap { f in (try? Data(contentsOf: f)).flatMap(SettingsRequest.parse) }
        if found != deviceRequests { deviceRequests = found.sorted { $0.id < $1.id } }
        publishInboxState(dir)
    }

    private func publishInboxState(_ dir: URL) {
        guard FileManager.default.fileExists(atPath: dir.path) else { return }
        let snapshot: [String: Any] = [
            "workspace": workspaceLabel, "telegram_active": telegramActive, "telegram_has_token": runtime.hasTelegramToken,
            "telegram_ids": state.telegramIDs, "github_active": state.githubEnabled && runtime.hasGithubToken,
            "github_has_token": runtime.hasGithubToken, "github_user": state.githubUser, "weather_enabled": state.weatherEnabled,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: snapshot, options: [.sortedKeys]) else { return }
        let file = dir.appendingPathComponent("state.json")
        if (try? Data(contentsOf: file)) != data {
            FileManager.default.createFile(atPath: file.path, contents: data, attributes: [.posixPermissions: 0o600])
        }
    }

    private func discard(_ r: SettingsRequest) {
        try? FileManager.default.removeItem(at: runtime.paths.settingsInbox.appendingPathComponent("requests/\(r.id).json"))
        deviceRequests.removeAll { $0.id == r.id }
    }

    func reject(_ r: SettingsRequest) {
        discard(r)
        settingsNote = "Richiesta rifiutata: non è cambiato nulla."
    }

    /// Applies an approved request through the same code the Settings screens use (so the same checks run), then removes the file.
    func approve(_ r: SettingsRequest) async {
        discard(r)
        switch r.kind {
        case "workspace": await chooseWorkspace(URL(fileURLWithPath: r.workspace))
        case "telegram":
            if r.enabled {
                telegramIDs = r.telegramIDs
                telegramToken = r.token
                await applyTelegram()
            } else {
                await setTelegramActive(false)
            }
        case "github":
            if r.enabled {
                githubUser = r.githubUser
                githubToken = r.token
                await applyGithub()
            } else {
                await setGithubActive(false)
            }
        default: await setWeather(r.enabled)
        }
    }

    /// Turns GitHub off without deleting the saved token.
    func setGithubActive(_ on: Bool) async {
        await withEngineRestart(on ? "GitHub attivo." : "GitHub in pausa: il token resta salvato.", { _, _ in }, mutate: { $0.githubEnabled = on })
    }
}
