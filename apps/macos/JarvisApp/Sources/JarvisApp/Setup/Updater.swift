import AppKit
import CryptoKit
import Foundation
import Observation
import Security

/// Pure rules of the in-app updater, kept apart so they can be checked without a network.
enum UpdateLogic {
    /// `v0.4.8` newer than `0.4.7`: numeric, component-wise; anything that is not a plain dotted number is never "newer".
    static func isNewer(_ remote: String, than local: String) -> Bool {
        func parts(_ s: String) -> [Int]? {
            let t = s.hasPrefix("v") ? String(s.dropFirst()) : s
            let p = t.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
            return p.isEmpty || p.contains(nil) ? nil : p.compactMap { $0 }
        }
        guard let r = parts(remote), let l = parts(local) else { return false }
        for i in 0..<max(r.count, l.count) {
            let a = i < r.count ? r[i] : 0, b = i < l.count ? l[i] : 0
            if a != b { return a > b }
        }
        return false
    }

    /// `SHA256SUMS` holds `sha256sum` lines, `<64 lowercase hex>  <file name>`; only the entry for exactly this file counts.
    static func sha256(forFile file: String, inSums sums: String) -> String? {
        for line in sums.split(whereSeparator: \.isNewline) {
            let f = line.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
            guard f.count == 2, f[0].count == 64, f[0].allSatisfy({ $0.isASCII && ($0.isNumber || ("a"..."f").contains($0)) }) else { continue }
            let name = String(f[1]).trimmingCharacters(in: .whitespaces)
            if name == file || name == "*" + file { return String(f[0]) }
        }
        return nil
    }

    /// Older releases carried `SHA-256 del DMG: <64 hex>` in the notes; only that exact form is accepted.
    static func sha256(inNotes notes: String) -> String? {
        guard let r = notes.range(of: #"SHA-256 del DMG:\s*([0-9a-f]{64})"#, options: .regularExpression) else { return nil }
        return String(notes[r].suffix(64))
    }
}

/// An optional GitHub token lives in the macOS Keychain (never in a file, never logged). The repository is public, so none is
/// needed for a manual check; with one saved, the automatic check runs too. Read-only access to the contents is enough.
enum UpdateToken {
    private static let service = "JARVIS updates (GitHub)"
    private static var query: [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: "github"] }

    static func read() -> String? {
        var q = query; q[kSecReturnData as String] = true; q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }

    static func save(_ token: String) -> Bool {
        SecItemDelete(query as CFDictionary)
        var q = query; q[kSecValueData as String] = Data(token.utf8); q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }

    static func remove() { SecItemDelete(query as CFDictionary) }
}

struct AppRelease: Equatable, Sendable {
    let version: String, notes: String, sha256: String, assetURL: URL, size: Int
}

/// Redirects (GitHub → object storage) must not carry the GitHub token to another host.
private final class StripAuthOnRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ s: URLSession, task: URLSessionTask, willPerformHTTPRedirection r: HTTPURLResponse, newRequest req: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        var n = req
        if req.url?.host != task.originalRequest?.url?.host { n.setValue(nil, forHTTPHeaderField: "Authorization") }
        completionHandler(n)
    }
}

/// Checks the GitHub repository for a newer release and installs it over the running app, so the owner never has to
/// uninstall and reinstall. Data lives outside the app bundle, so it is untouched.
@MainActor @Observable
final class UpdateModel {
    static let shared = UpdateModel()
    static let repo = "xX-VyrnCore-Xx/JARVIS-AGENT"

    enum Phase: Equatable { case idle, checking, upToDate, available(AppRelease), working(String), failed(String) }
    private(set) var phase: Phase = .idle
    private(set) var hasToken = UpdateToken.read() != nil
    private var lastCheck: Date?

    var available: AppRelease? { if case .available(let r) = phase { r } else { nil } }
    static var current: String { (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? "0" }

    func saveToken(_ t: String) {
        let v = t.trimmingCharacters(in: .whitespacesAndNewlines)
        guard v.count >= 20, v.allSatisfy({ $0.isASCII && !$0.isWhitespace }) else { phase = .failed("Il token non sembra valido."); return }
        hasToken = UpdateToken.save(v)
        phase = hasToken ? .idle : .failed("Non sono riuscito a salvare il token nel Portachiavi.")
    }

    func removeToken() { UpdateToken.remove(); hasToken = false; phase = .idle }

    /// At most one check every six hours, and only when the owner has given a token.
    func checkIfDue() async {
        guard hasToken, lastCheck.map({ Date().timeIntervalSince($0) > 6 * 3600 }) ?? true else { return }
        await check()
    }

    private func request(_ url: URL, accept: String, token: String?) -> URLRequest {
        var r = URLRequest(url: url, timeoutInterval: 30)
        if let token { r.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        r.setValue(accept, forHTTPHeaderField: "Accept")
        r.setValue("2022-11-28", forHTTPHeaderField: "X-GitHub-Api-Version")
        r.setValue("JARVIS-updater", forHTTPHeaderField: "User-Agent")
        return r
    }

    func check() async {
        let token = UpdateToken.read()  // optional: the repository is public
        phase = .checking; lastCheck = Date()
        do {
            let url = URL(string: "https://api.github.com/repos/\(Self.repo)/releases/latest")!
            let (data, resp) = try await URLSession.shared.data(for: request(url, accept: "application/vnd.github+json", token: token))
            guard let http = resp as? HTTPURLResponse else { throw URLError(.badServerResponse) }
            if http.statusCode == 401 || http.statusCode == 403 || http.statusCode == 404 {
                phase = .failed("GitHub rifiuta la richiesta (\(http.statusCode)). Se il repository è privato serve un token con accesso in sola lettura ai contenuti di \(Self.repo).")
                return
            }
            guard http.statusCode == 200, let j = try JSONSerialization.jsonObject(with: data) as? [String: Any], let tag = j["tag_name"] as? String else { throw URLError(.cannotParseResponse) }
            guard UpdateLogic.isNewer(tag, than: Self.current) else { phase = .upToDate; return }
            let notes = (j["body"] as? String) ?? ""
            let assets = (j["assets"] as? [[String: Any]]) ?? []
            let dmgs = assets.filter { a in (a["name"] as? String).map { $0.hasSuffix(".dmg") && $0.contains("macos-arm64") } ?? false }
            guard dmgs.count == 1, let a = dmgs.first, let name = a["name"] as? String, let api = (a["url"] as? String).flatMap(URL.init(string:)),
                let size = a["size"] as? Int
            else {
                phase = .failed("La release \(tag) non ha un solo DMG per macOS: non la installo."); return
            }
            // The checksum list is a separate small asset of the same release; the notes are the fallback for older releases.
            var found: String?
            if let sums = assets.first(where: { ($0["name"] as? String) == "SHA256SUMS" }), let sumsURL = (sums["url"] as? String).flatMap(URL.init(string:)) {
                let session = URLSession(configuration: .ephemeral, delegate: StripAuthOnRedirect(), delegateQueue: nil)
                let (d, r) = try await session.data(for: request(sumsURL, accept: "application/octet-stream", token: token))
                if (r as? HTTPURLResponse)?.statusCode == 200, d.count < 65_536 { found = UpdateLogic.sha256(forFile: name, inSums: String(decoding: d, as: UTF8.self)) }
            }
            if found == nil { found = UpdateLogic.sha256(inNotes: notes) }
            guard let sha = found else { phase = .failed("La release \(tag) non riporta l'impronta SHA-256 del DMG: non la installo."); return }
            phase = .available(AppRelease(version: tag.hasPrefix("v") ? String(tag.dropFirst()) : tag, notes: notes, sha256: sha, assetURL: api, size: size))
        } catch {
            phase = .failed("Controllo non riuscito: \(error.localizedDescription)")
        }
    }

    /// Downloads, verifies (size, SHA-256, signature, identity, version), swaps the app and relaunches it.
    func install() async {
        guard case .available(let rel) = phase else { return }
        let token = UpdateToken.read()
        let app = Bundle.main.bundleURL
        guard app.pathExtension == "app", FileManager.default.isWritableFile(atPath: app.deletingLastPathComponent().path), !app.path.contains("/AppTranslocation/"), !app.path.hasPrefix("/Volumes/")
        else {
            phase = .failed("Non posso sostituire l'app da qui: spostala in Applicazioni e riaprila."); return
        }
        let myID = Bundle.main.bundleIdentifier
        let fm = FileManager.default
        let work = fm.temporaryDirectory.appendingPathComponent("jarvis-update-\(UUID().uuidString.prefix(8))")
        phase = .working("Scarico JARVIS \(rel.version)…")
        let result: Result<URL, Error> = await Task.detached {
            do {
                try fm.createDirectory(at: work, withIntermediateDirectories: true)
                let session = URLSession(configuration: .ephemeral, delegate: StripAuthOnRedirect(), delegateQueue: nil)
                var r = URLRequest(url: rel.assetURL, timeoutInterval: 600)
                if let token { r.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
                r.setValue("application/octet-stream", forHTTPHeaderField: "Accept")
                r.setValue("JARVIS-updater", forHTTPHeaderField: "User-Agent")
                let (tmp, resp) = try await session.download(for: r)
                guard (resp as? HTTPURLResponse)?.statusCode == 200 else { throw UpdateError("il download è stato rifiutato") }
                let dmg = work.appendingPathComponent("update.dmg")
                try fm.moveItem(at: tmp, to: dmg)
                let attrs = try fm.attributesOfItem(atPath: dmg.path)
                guard (attrs[.size] as? Int) == rel.size else { throw UpdateError("la dimensione del file non corrisponde") }
                guard try Self.sha256(of: dmg) == rel.sha256 else { throw UpdateError("l'impronta SHA-256 non corrisponde: file scartato") }
                return .success(dmg)
            } catch { return .failure(error) }
        }.value
        switch result {
        case .failure(let e): cleanup(work); phase = .failed("Aggiornamento non riuscito: \(e.localizedDescription)"); return
        case .success(let dmg):
            phase = .working("Verifico e installo…")
            let r: Result<URL, Error> = await Task.detached { Result { try Self.stage(dmg: dmg, work: work, over: app, expectID: myID, expectVersion: rel.version) } }.value
            switch r {
            case .failure(let e): cleanup(work); phase = .failed("Aggiornamento non riuscito: \(e.localizedDescription)")
            case .success(let staged):
                do { try Self.swapAndRelaunch(staged: staged, app: app, work: work) } catch { cleanup(work); phase = .failed("Aggiornamento non riuscito: \(error.localizedDescription)"); return }
                phase = .working("Riavvio…")
                NSApplication.shared.terminate(nil)
            }
        }
    }

    private func cleanup(_ d: URL) { try? FileManager.default.removeItem(at: d) }

    struct UpdateError: LocalizedError { let m: String; init(_ m: String) { self.m = m }; var errorDescription: String? { m } }

    nonisolated static func sha256(of url: URL) throws -> String {
        let h = try FileHandle(forReadingFrom: url); defer { try? h.close() }
        var hasher = SHA256()
        while let d = try h.read(upToCount: 1 << 20), !d.isEmpty { hasher.update(data: d) }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    @discardableResult
    nonisolated private static func tool(_ path: String, _ args: [String]) throws -> String {
        let p = Process(); p.executableURL = URL(fileURLWithPath: path); p.arguments = args
        let o = Pipe(); p.standardOutput = o; p.standardError = o
        try p.run(); let d = o.fileHandleForReading.readDataToEndOfFile(); p.waitUntilExit()
        let t = String(decoding: d, as: UTF8.self)
        guard p.terminationStatus == 0 else { throw UpdateError("\(URL(fileURLWithPath: path).lastPathComponent): \(t.suffix(200))") }
        return t
    }

    /// Mounts the verified DMG, copies the app next to the installed one (same volume, so the swap is a rename) and checks it.
    nonisolated static func stage(dmg: URL, work: URL, over app: URL, expectID: String?, expectVersion: String) throws -> URL {
        let mount = work.appendingPathComponent("mnt")
        try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: true)
        try tool("/usr/bin/hdiutil", ["attach", "-nobrowse", "-readonly", "-noverify", "-mountpoint", mount.path, dmg.path])
        defer { _ = try? tool("/usr/bin/hdiutil", ["detach", "-force", mount.path]) }
        let apps = try FileManager.default.contentsOfDirectory(atPath: mount.path).filter { $0.hasSuffix(".app") }
        guard apps.count == 1 else { throw UpdateError("il DMG non contiene esattamente un'app") }
        let staged = app.deletingLastPathComponent().appendingPathComponent(".JARVIS-update.app")
        try? FileManager.default.removeItem(at: staged)
        try tool("/usr/bin/ditto", [mount.appendingPathComponent(apps[0]).path, staged.path])
        do {
            try tool("/usr/bin/codesign", ["--verify", "--deep", "--strict", staged.path])
            let plist = try PropertyListSerialization.propertyList(from: Data(contentsOf: staged.appendingPathComponent("Contents/Info.plist")), format: nil) as? [String: Any]
            guard plist?["CFBundleIdentifier"] as? String == expectID else { throw UpdateError("l'identità dell'app non corrisponde") }
            guard plist?["CFBundleShortVersionString"] as? String == expectVersion else { throw UpdateError("la versione dentro il DMG non è \(expectVersion)") }
        } catch { try? FileManager.default.removeItem(at: staged); throw error }
        return staged
    }

    /// A tiny script waits for this process to exit, swaps the bundles (rolling back on failure) and opens the new app.
    nonisolated private static func swapAndRelaunch(staged: URL, app: URL, work: URL) throws {
        let script = work.appendingPathComponent("swap.sh")
        let sh = """
            #!/bin/sh
            while kill -0 \(getpid()) 2>/dev/null; do sleep 0.3; done
            APP="$1"; NEW="$2"; BAK="$APP.previous"
            rm -rf "$BAK"
            if mv "$APP" "$BAK" && mv "$NEW" "$APP"; then
              /usr/bin/xattr -dr com.apple.quarantine "$APP" 2>/dev/null
              rm -rf "$BAK"
            else
              [ -d "$BAK" ] && [ ! -d "$APP" ] && mv "$BAK" "$APP"
            fi
            /usr/bin/open "$APP"
            rm -rf "$2.dir" "$0"
            """
        try sh.write(to: script, atomically: true, encoding: .utf8)
        let p = Process(); p.executableURL = URL(fileURLWithPath: "/bin/sh"); p.arguments = [script.path, app.path, staged.path]
        p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice; p.standardInput = FileHandle.nullDevice
        try p.run()
    }
}

/// `JARVIS --update-selftest <dmg> <expected-version>`: runs the real verification path of the updater on a real DMG
/// without touching the installed app (version rules, SHA-256, mount, copy, signature, identity, version).
enum UpdateSelfTest {
    static func run(dmg: URL, version: String) -> Int32 {
        var failed = 0
        func check(_ ok: Bool, _ what: String) { print("selftest: \(ok ? "ok" : "FAILED") - \(what)"); if !ok { failed += 1 } }
        check(
            UpdateLogic.isNewer("v0.4.10", than: "0.4.9") && !UpdateLogic.isNewer("0.4.7", than: "0.4.7") && !UpdateLogic.isNewer("v0.4.6", than: "0.4.7") && UpdateLogic.isNewer("1.0", than: "0.9.9"),
            "version order is numeric")
        check(!UpdateLogic.isNewer("latest", than: "0.4.7") && !UpdateLogic.isNewer("v1.0.0-rc1", than: "0.4.7"), "a non-numeric tag is never an update")
        let hex = String(repeating: "ab", count: 32)
        check(
            UpdateLogic.sha256(inNotes: "x\n\nSHA-256 del DMG: \(hex)\n") == hex && UpdateLogic.sha256(inNotes: "SHA-256 del DMG: \(hex.uppercased())") == nil
                && UpdateLogic.sha256(inNotes: "no hash") == nil, "the notes hash is read strictly")
        let work = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-uselftest-\(UUID().uuidString.prefix(6))")
        defer { try? FileManager.default.removeItem(at: work) }
        do {
            try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
            let fake = work.appendingPathComponent("JARVIS.app")
            let digest = try UpdateModel.sha256(of: dmg)
            if let want = try? String(contentsOf: URL(fileURLWithPath: dmg.path + ".sha256"), encoding: .utf8).split(separator: " ").first {
                check(digest == String(want), "SHA-256 of the DMG matches its .sha256 file")
            }
            let staged = try UpdateModel.stage(dmg: dmg, work: work, over: fake, expectID: "invalid.jarvis.dashboard", expectVersion: version)
            check(FileManager.default.fileExists(atPath: staged.appendingPathComponent("Contents/MacOS").path), "the app was mounted, copied and passed codesign, identity and version checks")
            var refused = false
            do { _ = try UpdateModel.stage(dmg: dmg, work: work, over: fake, expectID: "someone.else", expectVersion: version) } catch { refused = true }
            check(refused, "an app with a different identity is refused and nothing is left staged")
            check(!FileManager.default.fileExists(atPath: staged.path), "a refused app is removed")
            refused = false
            do { _ = try UpdateModel.stage(dmg: dmg, work: work, over: fake, expectID: "invalid.jarvis.dashboard", expectVersion: "9.9.9") } catch { refused = true }
            check(refused, "a DMG with another version than the release says is refused")
        } catch { check(false, "stage: \(error.localizedDescription)") }
        return failed == 0 ? 0 : 1
    }
}
