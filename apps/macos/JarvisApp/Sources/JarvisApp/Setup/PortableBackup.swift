import CommonCrypto
import CryptoKit
import Foundation

enum BackupError: LocalizedError {
    case weakPassphrase, notFreshInstall, badFile, wrongPassphrase, engineDown, step(String)
    var errorDescription: String? {
        switch self {
        case .weakPassphrase: "La password deve avere almeno 10 caratteri."
        case .notFreshInstall: "Questa copia di JARVIS contiene già dei dati. Il ripristino è possibile solo su un'installazione nuova: elimina prima i dati da Impostazioni → Dati e privacy."
        case .badFile: "Il file non è un backup di JARVIS valido o è danneggiato."
        case .wrongPassphrase: "Password errata o file alterato."
        case .engineDown: "Il motore locale non è in esecuzione."
        case .step(let m): m
        }
    }
}

/// A single self-contained file that carries everything needed to continue on another Mac: the encrypted database dump and
/// the encryption keys. The file is sealed with a key derived from the owner's passphrase (PBKDF2-HMAC-SHA256, AES-256-GCM),
/// so the keys never sit next to the data in the clear. The passphrase is never stored anywhere.
enum PortableBackup {
    static let magic = Data("JARVISBK1".utf8)
    static let iterations: UInt32 = 600_000
    static let databaseAfterRestore = "jarvis"

    // MARK: Container (pure, unit-testable)

    static func deriveKey(_ passphrase: String, salt: Data, iterations: UInt32) -> SymmetricKey {
        var out = [UInt8](repeating: 0, count: 32)
        let pw = Array(passphrase.utf8)
        _ = salt.withUnsafeBytes { saltBytes in
            CCKeyDerivationPBKDF(
                CCPBKDFAlgorithm(kCCPBKDF2), pw.map { Int8(bitPattern: $0) }, pw.count,
                saltBytes.bindMemory(to: UInt8.self).baseAddress, salt.count,
                CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), iterations, &out, out.count)
        }
        return SymmetricKey(data: out)
    }

    static func pack(_ entries: [(String, Data)]) -> Data {
        var d = Data()
        for (name, data) in entries {
            let n = Data(name.utf8)
            d.append(contentsOf: withUnsafeBytes(of: UInt32(n.count).bigEndian, Array.init)); d.append(n)
            d.append(contentsOf: withUnsafeBytes(of: UInt64(data.count).bigEndian, Array.init)); d.append(data)
        }
        return d
    }

    static func unpack(_ d: Data) -> [String: Data]? {
        var out: [String: Data] = [:]
        var i = d.startIndex
        func take(_ n: Int) -> Data? { guard n >= 0, d.distance(from: i, to: d.endIndex) >= n else { return nil }; defer { i = d.index(i, offsetBy: n) }; return d[i..<d.index(i, offsetBy: n)] }
        while i < d.endIndex {
            guard let nl = take(4), let nlen = Optional(nl.reduce(0) { ($0 << 8) | Int($1) }), let name = take(nlen),
                let dl = take(8), let dlen = Optional(dl.reduce(UInt64(0)) { ($0 << 8) | UInt64($1) }), dlen < UInt64(Int.max), let data = take(Int(dlen))
            else { return nil }
            out[String(decoding: name, as: UTF8.self)] = Data(data)
        }
        return out
    }

    static func seal(_ entries: [(String, Data)], passphrase: String) throws -> Data {
        guard passphrase.count >= 10 else { throw BackupError.weakPassphrase }
        var salt = Data(count: 16)
        _ = salt.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 16, $0.baseAddress!) }
        let key = deriveKey(passphrase, salt: salt, iterations: iterations)
        var header = magic
        header.append(salt)
        header.append(contentsOf: withUnsafeBytes(of: iterations.bigEndian, Array.init))
        let box = try AES.GCM.seal(pack(entries), using: key, authenticating: header)
        return header + box.combined!
    }

    static func open(_ file: Data, passphrase: String) throws -> [String: Data] {
        let hl = magic.count + 16 + 4
        guard file.count > hl + 28, file.prefix(magic.count) == magic else { throw BackupError.badFile }
        let header = file.prefix(hl)
        let salt = file.subdata(in: magic.count..<magic.count + 16)
        let iters = file.subdata(in: magic.count + 16..<hl).reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
        guard iters >= 100_000, iters <= 10_000_000 else { throw BackupError.badFile }
        let key = deriveKey(passphrase, salt: salt, iterations: iters)
        guard let box = try? AES.GCM.SealedBox(combined: file.subdata(in: hl..<file.count)),
            let plain = try? AES.GCM.open(box, using: key, authenticating: header)
        else { throw BackupError.wrongPassphrase }
        guard let entries = unpack(plain), entries["keys"] != nil, entries["dump"] != nil else { throw BackupError.badFile }
        return entries
    }
}

extension LocalRuntime {
    private func coreTool(_ verb: String, file: URL, db: String, extra: [String] = []) throws {
        guard let coreBin, let pgBin else { throw RuntimeError.missingBundle }
        _ = try run(
            coreBin,
            [verb, file.path, "--backup-keys", paths.keys.path, "--pg-bin", pgBin.path, "--pg-socket-dir", paths.pgSocketDir.path, "--pg-user", "jarvis", "--pg-db", db] + extra,
            step: verb == "backup" ? "Backup" : "Ripristino")
    }

    /// Writes one portable file. The database must be running (the engine is).
    func createPortableBackup(to destination: URL, passphrase: String, state: SetupState) throws {
        guard passphrase.count >= 10 else { throw BackupError.weakPassphrase }
        guard coreIsUp() else { throw BackupError.engineDown }
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-bk-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: tmp) }
        let dump = tmp.appendingPathComponent("dump")
        try coreTool("backup", file: dump, db: state.database ?? "postgres")
        var entries: [(String, Data)] = [("keys", try Data(contentsOf: paths.keys)), ("dump", try Data(contentsOf: dump))]
        let tombs = URL(fileURLWithPath: dump.path + ".tombstones")
        if let t = try? Data(contentsOf: tombs) { entries.append(("tombstones", t)) }
        let sealed = try PortableBackup.seal(entries, passphrase: passphrase)
        try sealed.write(to: destination, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: destination.path)
    }

    /// True when nothing of the owner's exists here yet (no database cluster, no keys).
    var isFreshInstall: Bool {
        !FileManager.default.fileExists(atPath: paths.pgdata.appendingPathComponent("PG_VERSION").path) && !FileManager.default.fileExists(atPath: paths.keys.path)
    }

    /// Restores a portable backup into a brand-new installation and returns the state to persist (database name).
    func restorePortableBackup(from file: URL, passphrase: String, state: SetupState) throws -> SetupState {
        guard isFreshInstall else { throw BackupError.notFreshInstall }
        let entries = try PortableBackup.open(try Data(contentsOf: file), passphrase: passphrase)
        try ensure(paths.support)
        let work = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-rs-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: work) }
        do {
            // Keys first: provisioning then sees them and never mints new ones.
            try entries["keys"]!.write(to: paths.keys, options: .atomic)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: paths.keys.path)
            try provision()
            try startDatabase()
            let dump = work.appendingPathComponent("dump")
            try entries["dump"]!.write(to: dump)
            if let t = entries["tombstones"] { try t.write(to: URL(fileURLWithPath: dump.path + ".tombstones")) }
            try coreTool("restore", file: dump, db: "postgres", extra: ["--target-db", PortableBackup.databaseAfterRestore])
        } catch {
            // Leave nothing half-restored: a failed restore must not look like a usable install.
            stop()
            try? FileManager.default.removeItem(at: paths.pgdata)
            try? FileManager.default.removeItem(at: paths.keys)
            throw error
        }
        var next = state
        next.database = PortableBackup.databaseAfterRestore
        return next
    }
}
