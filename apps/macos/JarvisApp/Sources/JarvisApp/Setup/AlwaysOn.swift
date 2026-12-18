import Foundation

/// Keeps JARVIS reachable around the clock (owner request 2026-12-18).
///
/// Two independent switches, both off by default:
/// * keep awake: while the app runs, macOS does not put the Mac to sleep on its own (the screen may still turn off);
/// * restart: a per-user launchd job starts the app at login and starts it again after an abnormal exit. Quitting from the
///   app (exit status 0) is respected, so the job never fights the owner.
/// Neither switch survives a lid closed on battery, a shutdown, or a power cut: the Mac itself must stay powered.
@MainActor
enum AlwaysOn {
    nonisolated static let label = "app.jarvis.keepalive"
    private static let awakeKey = "alwaysOn.keepAwake"
    private static var activity: NSObjectProtocol?

    static var plistURL: URL { FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/LaunchAgents/\(label).plist") }

    static var keepAwake: Bool { UserDefaults.standard.bool(forKey: awakeKey) }
    static var restartInstalled: Bool { FileManager.default.fileExists(atPath: plistURL.path) }

    /// Called once when the app has started: re-applies the saved keep-awake choice.
    static func applyAtLaunch() { setKeepAwake(keepAwake) }

    static func setKeepAwake(_ on: Bool) {
        UserDefaults.standard.set(on, forKey: awakeKey)
        if on {
            if activity == nil {
                activity = ProcessInfo.processInfo.beginActivity(options: [.idleSystemSleepDisabled, .automaticTerminationDisabled], reason: "JARVIS è raggiungibile")
            }
        } else if let a = activity {
            ProcessInfo.processInfo.endActivity(a)
            activity = nil
        }
    }

    enum Failure: Error, LocalizedError {
        case notInstalled
        var errorDescription: String? { "Il riavvio automatico funziona solo con JARVIS installato come app (JARVIS.app)." }
    }

    /// The launchd job definition, built as a property list so no path can break its syntax.
    nonisolated static func jobData(executable: String) throws -> Data {
        let job: [String: Any] = [
            "Label": label,
            "ProgramArguments": [executable],
            "RunAtLoad": true,
            "KeepAlive": ["SuccessfulExit": false],
            "ProcessType": "Interactive",
            "ThrottleInterval": 30,
        ]
        return try PropertyListSerialization.data(fromPropertyList: job, format: .xml, options: 0)
    }

    /// Installs or removes the job. It takes effect at the next login (launchd reads user jobs then), so the running app is never started twice.
    static func setRestart(_ on: Bool) throws {
        let fm = FileManager.default
        if on {
            guard Bundle.main.bundlePath.hasSuffix(".app"), let exe = Bundle.main.executablePath else { throw Failure.notInstalled }
            try fm.createDirectory(at: plistURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try jobData(executable: exe).write(to: plistURL, options: .atomic)
        } else {
            launchctl(["bootout", "gui/\(getuid())/\(label)"])
            try? fm.removeItem(at: plistURL)
        }
    }

    private static func launchctl(_ arguments: [String]) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        p.arguments = arguments
        p.standardOutput = nil
        p.standardError = nil
        try? p.run()
        p.waitUntilExit()
    }
}
