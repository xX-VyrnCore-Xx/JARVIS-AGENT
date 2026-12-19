import Darwin
import Foundation

/// Where the installed app keeps everything. Nothing leaves the user's account directory.
struct RuntimePaths: Sendable {
    let support: URL  // ~/Library/Application Support/JARVIS
    let run: URL  // ~/.jarvis/run  (short path: Unix socket limit is 104 bytes)
    var pgdata: URL { support.appendingPathComponent("pgdata") }
    var keys: URL { support.appendingPathComponent("keys") }
    var workspace: URL { support.appendingPathComponent("workspace") }
    var secrets: URL { support.appendingPathComponent("secrets") }
    var logs: URL { support.appendingPathComponent("logs") }
    var state: URL { support.appendingPathComponent("setup.json") }
    var coreSocket: URL { run.appendingPathComponent("core.sock") }
    var pgSocketDir: URL { run.appendingPathComponent("pg") }
    var nimKey: URL { secrets.appendingPathComponent("nim.key") }
    var telegramToken: URL { secrets.appendingPathComponent("telegram.token") }
    var githubToken: URL { secrets.appendingPathComponent("github.token") }
    var webSearchKey: URL { secrets.appendingPathComponent("websearch.key") }
    /// Where paired devices leave settings requests for the owner to approve (ADR-048); the Core creates it, owner-only.
    var settingsInbox: URL { support.appendingPathComponent("settings-inbox") }
    var identity: URL { support.appendingPathComponent("identity") }
    var corePID: URL { support.appendingPathComponent("core.pid") }

    static func standard() -> RuntimePaths {
        // JARVIS_HOME relocates all state (used to run an isolated instance, e.g. for release checks).
        if let h = ProcessInfo.processInfo.environment["JARVIS_HOME"], !h.isEmpty {
            return RuntimePaths(support: URL(fileURLWithPath: h + "/support"), run: URL(fileURLWithPath: h + "/run"))
        }
        let fm = FileManager.default
        let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("JARVIS")
        return RuntimePaths(support: support, run: URL(fileURLWithPath: NSHomeDirectory() + "/.jarvis/run"))
    }
}

/// What the owner chose in the setup wizard.
struct SetupState: Codable, Sendable, Equatable {
    var completed = false
    var version = 1
    var nimEnabled = false
    var nimModel = "nvidia/nemotron-3.5-lightning-30b-a3b"
    /// Database the Core serves. nil means the default one; a restored backup lives in its own database.
    var database: String?
    /// Opt-in listener for paired remote devices. The address is one specific local interface (never a wildcard).
    var remoteEnabled = false
    var remoteAddress: String?
    var remotePort = 7443
    /// Telegram bot: the token lives only in a 0600 file under `secrets`; this holds the numeric ids allowed to talk to it.
    var telegramEnabled = false
    var telegramIDs = ""
    /// Proactive notices (sent to Telegram): morning brief at "HH:MM" local time, reminder N minutes before an event. 0 = off.
    var briefAt = ""
    var remindMinutes = 0
    var securityWatch = false
    var learnWatch = false
    /// Weather lookups (Open-Meteo, ADR-044): the Core registers and enables the two destinations when this is on.
    var weatherEnabled = false
    /// GitHub (ADR-045): the token lives only in a 0600 file under `secrets`; this holds the one login JARVIS may act for.
    var githubEnabled = false
    var githubUser = ""
    var webSearchEnabled = false
    /// Folder JARVIS may work in (create, move, trash, write). nil means the default workspace under the support folder.
    var workspacePath: String?

    init() {}

    /// Tolerant on purpose: a setup file written by an older or newer version must never be discarded (it used to send the
    /// owner back to the wizard every time a field was added).
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        completed = try c.decodeIfPresent(Bool.self, forKey: .completed) ?? false
        version = try c.decodeIfPresent(Int.self, forKey: .version) ?? 1
        nimEnabled = try c.decodeIfPresent(Bool.self, forKey: .nimEnabled) ?? false
        nimModel = try c.decodeIfPresent(String.self, forKey: .nimModel) ?? nimModel
        database = try c.decodeIfPresent(String.self, forKey: .database)
        remoteEnabled = try c.decodeIfPresent(Bool.self, forKey: .remoteEnabled) ?? false
        remoteAddress = try c.decodeIfPresent(String.self, forKey: .remoteAddress)
        remotePort = try c.decodeIfPresent(Int.self, forKey: .remotePort) ?? 7443
        telegramEnabled = try c.decodeIfPresent(Bool.self, forKey: .telegramEnabled) ?? false
        telegramIDs = try c.decodeIfPresent(String.self, forKey: .telegramIDs) ?? ""
        briefAt = try c.decodeIfPresent(String.self, forKey: .briefAt) ?? ""
        remindMinutes = try c.decodeIfPresent(Int.self, forKey: .remindMinutes) ?? 0
        securityWatch = try c.decodeIfPresent(Bool.self, forKey: .securityWatch) ?? false
        learnWatch = try c.decodeIfPresent(Bool.self, forKey: .learnWatch) ?? false
        weatherEnabled = try c.decodeIfPresent(Bool.self, forKey: .weatherEnabled) ?? false
        githubEnabled = try c.decodeIfPresent(Bool.self, forKey: .githubEnabled) ?? false
        githubUser = try c.decodeIfPresent(String.self, forKey: .githubUser) ?? ""
        webSearchEnabled = try c.decodeIfPresent(Bool.self, forKey: .webSearchEnabled) ?? false
        workspacePath = try c.decodeIfPresent(String.self, forKey: .workspacePath)
    }

    private enum Keys: String, CodingKey {
        case completed, version, nimEnabled, nimModel, database, remoteEnabled, remoteAddress, remotePort
        case telegramEnabled, telegramIDs, briefAt, remindMinutes, securityWatch, learnWatch, weatherEnabled
        case githubEnabled, githubUser, webSearchEnabled, workspacePath
    }
}

enum RuntimeError: Error, LocalizedError {
    case missingBundle, step(String, String)
    var errorDescription: String? {
        switch self {
        case .missingBundle: "Questa copia di JARVIS non contiene il motore locale."
        case .step(let s, let m): "\(s): \(m)"
        }
    }
}

/// The PostgreSQL and Core processes that ship inside JARVIS.app. Real processes, real database:
/// nothing here is simulated. Methods are blocking and must run off the main thread.
struct LocalRuntime: Sendable {
    let paths: RuntimePaths
    let bundle: URL?  // Contents/Resources/runtime, nil for a development build

    init(paths: RuntimePaths = .standard()) {
        self.paths = paths
        let r = Bundle.main.resourceURL?.appendingPathComponent("runtime")
        bundle = r.flatMap { FileManager.default.fileExists(atPath: $0.appendingPathComponent("jarvis-core").path) ? $0 : nil }
    }

    var isBundled: Bool { bundle != nil }
    var pgBin: URL? { bundle?.appendingPathComponent("pg/bin") }
    var coreBin: URL? { bundle?.appendingPathComponent("jarvis-core") }

    func loadState() -> SetupState {
        (try? Data(contentsOf: paths.state)).flatMap { try? JSONDecoder().decode(SetupState.self, from: $0) } ?? SetupState()
    }

    func saveState(_ s: SetupState) throws {
        try ensure(paths.support)
        try JSONEncoder().encode(s).write(to: paths.state, options: .atomic)
    }

    /// True when something already answers on the Core socket (a development Core, or ours).
    func coreIsUp() -> Bool {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = paths.coreSocket.path
        guard path.utf8.count < MemoryLayout.size(ofValue: addr.sun_path) else { return false }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, byte) in path.utf8.enumerated() { raw[i] = byte }
        }
        let len = socklen_t(MemoryLayout<sockaddr_un>.size)
        return withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, len) == 0 } }
    }

    func ensure(_ dir: URL, mode: Int = 0o700) throws {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: mode])
    }

    @discardableResult
    func run(_ tool: URL, _ args: [String], step: String, allowFailure: Bool = false) throws -> String {
        let p = Process()
        p.executableURL = tool; p.arguments = args
        var env = ["LC_ALL": "en_US.UTF-8", "LANG": "en_US.UTF-8", "HOME": NSHomeDirectory(), "PATH": "/usr/bin:/bin"]
        env["TMPDIR"] = NSTemporaryDirectory()
        p.environment = env
        let out = Pipe(); p.standardOutput = out; p.standardError = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        let text = String(decoding: data, as: UTF8.self)
        if p.terminationStatus != 0 && !allowFailure { throw RuntimeError.step(step, String(text.suffix(400))) }
        return text
    }

    /// Creates the database cluster and the encryption keys on first run. Idempotent.
    func provision() throws {
        guard let pgBin, let coreBin else { throw RuntimeError.missingBundle }
        for d in [paths.support, paths.run, paths.pgSocketDir, paths.workspace, paths.secrets, paths.logs] { try ensure(d) }
        let hadDatabase = FileManager.default.fileExists(atPath: paths.pgdata.appendingPathComponent("PG_VERSION").path)
        if !hadDatabase {
            try run(
                pgBin.appendingPathComponent("initdb"),
                ["-D", paths.pgdata.path, "-U", "jarvis", "--auth-local=trust", "--locale=C", "-E", "UTF8"], step: "Creazione del database")
        }
        if !FileManager.default.fileExists(atPath: paths.keys.path) {
            // Never mint new keys next to existing data: it could not be decrypted and would hide the loss.
            if hadDatabase { throw RuntimeError.step("Chiavi di cifratura", "il file delle chiavi manca ma i dati esistono: ripristina le chiavi da un backup") }
            try run(coreBin, ["init-keys", paths.keys.path], step: "Creazione delle chiavi di cifratura")
        }
    }

    /// Starts the bundled PostgreSQL if it is not running. Idempotent.
    func startDatabase() throws {
        guard let pgBin else { throw RuntimeError.missingBundle }
        let pg = pgBin.appendingPathComponent("pg_ctl")
        let running = (try? run(pg, ["-D", paths.pgdata.path, "status"], step: "stato database", allowFailure: true))?.contains("server is running") ?? false
        if !running {
            try run(
                pg,
                [
                    "-D", paths.pgdata.path, "-o", "-c listen_addresses= -c unix_socket_directories=\(paths.pgSocketDir.path)",
                    "-w", "-l", paths.logs.appendingPathComponent("postgres.log").path, "start",
                ], step: "Avvio del database")
        }
    }

    /// Starts PostgreSQL and the Core unless they already run. Waits until the Core socket answers.
    func start(_ state: SetupState) throws {
        guard let pgBin, let coreBin else { throw RuntimeError.missingBundle }
        if coreIsUp() { return }
        try provision()  // idempotent: only creates what is missing
        try startDatabase()
        try? FileManager.default.removeItem(at: paths.coreSocket)
        var args = [
            "--socket", paths.coreSocket.path, "--pg-socket-dir", paths.pgSocketDir.path, "--pg-user", "jarvis",
            "--key-file", paths.keys.path, "--owner-principal", "local-owner", "--workspace-root", state.workspacePath ?? paths.workspace.path,
        ]
        args += ["--settings-inbox", paths.settingsInbox.path]
        if let db = state.database { args += ["--pg-db", db] }
        if state.remoteEnabled, let ip = state.remoteAddress, !ip.isEmpty {
            _ = try run(coreBin, ["ensure-identity", paths.identity.path], step: "Identità del Core")
            args += ["--remote-listen", "\(ip):\(state.remotePort)", "--identity-dir", paths.identity.path]
            // The owner's Windows Core may exchange memory with this one (ADR-049): it pairs as this principal, which can do nothing else.
            args += ["--sync-serve-principal", "sync-peer"]
        }
        if state.nimEnabled, FileManager.default.fileExists(atPath: paths.nimKey.path) {
            args += ["--nim-key-file", paths.nimKey.path, "--nim-model", state.nimModel, "--nim-accept-notice"]
        }
        if state.telegramEnabled, FileManager.default.fileExists(atPath: paths.telegramToken.path), !state.telegramIDs.isEmpty {
            args += ["--telegram-token-file", paths.telegramToken.path, "--telegram-allow-ids", state.telegramIDs]
            if !state.briefAt.isEmpty { args += ["--proactive-brief-at", state.briefAt] }
            if state.remindMinutes > 0 { args += ["--proactive-remind-min", "\(state.remindMinutes)"] }
            if state.securityWatch { args += ["--proactive-security"] }
            if state.learnWatch { args += ["--proactive-learn"] }
        }
        if state.weatherEnabled { args += ["--weather-accept-notice"] }
        if state.githubEnabled, !state.githubUser.isEmpty, FileManager.default.fileExists(atPath: paths.githubToken.path) {
            args += ["--github-token-file", paths.githubToken.path, "--github-user", state.githubUser, "--github-accept-notice"]
        }
        if state.webSearchEnabled, FileManager.default.fileExists(atPath: paths.webSearchKey.path) {
            args += ["--web-search-key-file", paths.webSearchKey.path, "--web-search-accept-notice"]
        }
        let core = Process()
        core.executableURL = coreBin; core.arguments = args
        core.environment = ["HOME": NSHomeDirectory(), "PATH": "/usr/bin:/bin", "LC_ALL": "en_US.UTF-8"]
        let logURL = paths.logs.appendingPathComponent("core.log")
        FileManager.default.createFile(atPath: logURL.path, contents: nil, attributes: [.posixPermissions: 0o600])
        let log = try FileHandle(forWritingTo: logURL)
        try log.seekToEnd()
        core.standardOutput = log; core.standardError = log
        try core.run()
        try "\(core.processIdentifier)".write(to: paths.corePID, atomically: true, encoding: .utf8)
        for _ in 0..<150 {
            if coreIsUp() { return }
            if !core.isRunning { throw RuntimeError.step("Avvio del Core", "il processo è terminato (vedi \(logURL.path))") }
            Thread.sleep(forTimeInterval: 0.1)
        }
        throw RuntimeError.step("Avvio del Core", "il socket non risponde entro 15 secondi")
    }

    /// Stops the Core we started and then the database. Used when the app quits.
    func stop() {
        if let s = try? String(contentsOf: paths.corePID, encoding: .utf8), let pid = Int32(s.trimmingCharacters(in: .whitespacesAndNewlines)), pid > 1,
            (try? run(URL(fileURLWithPath: "/bin/ps"), ["-p", "\(pid)", "-o", "comm="], step: "ps", allowFailure: true))?.contains("jarvis-core") == true
        {
            kill(pid, SIGTERM)
            for _ in 0..<50 { if kill(pid, 0) != 0 { break }; Thread.sleep(forTimeInterval: 0.1) }
            try? FileManager.default.removeItem(at: paths.corePID)
        }
        if let pgBin {
            _ = try? run(pgBin.appendingPathComponent("pg_ctl"), ["-D", paths.pgdata.path, "-m", "fast", "-w", "stop"], step: "stop", allowFailure: true)
        }
    }

    /// SHA-256 fingerprint of the Core's identity, to be compared by the device out of band. Creates the identity if missing.
    func identityFingerprint() -> String? {
        guard let coreBin else { return nil }
        return (try? run(coreBin, ["ensure-identity", paths.identity.path], step: "Identità del Core"))?.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func removeNIMKey() { try? FileManager.default.removeItem(at: paths.nimKey) }
    var hasNIMKey: Bool { FileManager.default.fileExists(atPath: paths.nimKey.path) }

    /// Stops the engine and deletes every file JARVIS created (database, keys, workspace, logs, sockets).
    func eraseEverything() {
        stop()
        for d in [paths.support, paths.run] { try? FileManager.default.removeItem(at: d) }
    }

    func removeTelegramToken() { try? FileManager.default.removeItem(at: paths.telegramToken) }
    var hasTelegramToken: Bool { FileManager.default.fileExists(atPath: paths.telegramToken.path) }

    func storeTelegramToken(_ token: String) throws {
        try ensure(paths.secrets)
        let trimmed = token.trimmingCharacters(in: .whitespacesAndNewlines)
        FileManager.default.createFile(atPath: paths.telegramToken.path, contents: Data(trimmed.utf8), attributes: [.posixPermissions: 0o600])
    }

    func removeWebSearchKey() { try? FileManager.default.removeItem(at: paths.webSearchKey) }
    var hasWebSearchKey: Bool { FileManager.default.fileExists(atPath: paths.webSearchKey.path) }

    func storeWebSearchKey(_ key: String) throws {
        try ensure(paths.secrets)
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        FileManager.default.createFile(atPath: paths.webSearchKey.path, contents: Data(trimmed.utf8), attributes: [.posixPermissions: 0o600])
    }

    func removeGithubToken() { try? FileManager.default.removeItem(at: paths.githubToken) }
    var hasGithubToken: Bool { FileManager.default.fileExists(atPath: paths.githubToken.path) }

    func storeGithubToken(_ token: String) throws {
        try ensure(paths.secrets)
        let trimmed = token.trimmingCharacters(in: .whitespacesAndNewlines)
        FileManager.default.createFile(atPath: paths.githubToken.path, contents: Data(trimmed.utf8), attributes: [.posixPermissions: 0o600])
    }

    func storeNIMKey(_ key: String) throws {
        try ensure(paths.secrets)
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        FileManager.default.createFile(atPath: paths.nimKey.path, contents: Data(trimmed.utf8), attributes: [.posixPermissions: 0o600])
    }
}
