import Foundation

/// `JARVIS --backup-selftest`: the "new Mac" proof. Runs the real bundled engine in a throwaway home, stores a memory, makes a
/// portable backup, then restores it into a second, empty home and checks the memory is there. Also checks that a wrong
/// password, a tampered file and a non-empty install are refused.
enum BackupSelfTest {
    static func run() -> Int32 {
        let failures = FailureList()
        let done = DispatchSemaphore(value: 0)
        let base = URL(fileURLWithPath: "/private/tmp/jbk.\(UUID().uuidString.prefix(6))")
        func rt(_ name: String) -> LocalRuntime {
            LocalRuntime(paths: RuntimePaths(support: base.appendingPathComponent("\(name)/support"), run: base.appendingPathComponent("\(name)/run")))
        }
        func check(_ ok: Bool, _ what: String) { if ok { print("selftest: ok - \(what)") } else { failures.add(what); print("selftest: FAILED - \(what)") } }
        // A setup file from an older version (fewer fields) must still load as completed: it used to be discarded, which
        // sent the owner back to the setup wizard after every update.
        let old = Data(#"{"completed":true,"version":1,"nimEnabled":true,"nimModel":"m"}"#.utf8)
        let loaded = try? JSONDecoder().decode(SetupState.self, from: old)
        check(loaded?.completed == true && loaded?.nimEnabled == true && loaded?.remotePort == 7443, "an older setup file still loads")
        let a = rt("a"), b = rt("b")
        guard a.isBundled else { print("selftest: FAILED - run it from the bundled app"); return 1 }
        defer {
            b.stop(); a.stop(); if ProcessInfo.processInfo.environment["JARVIS_SELFTEST_KEEP"] == nil { try? FileManager.default.removeItem(at: base) } else { print("selftest: kept \(base.path)") }
        }
        let marker = "marker-\(UUID().uuidString.prefix(8))"
        let file = base.appendingPathComponent("portable.jarvisbackup")
        let pass = "una-password-lunga-123"

        Task.detached {
            defer { done.signal() }
            do {
                try a.start(SetupState())
                let ca = try CoreConnection(socketPath: a.paths.coreSocket.path)
                await ca.start()
                _ = try await ca.remember("Il codice di prova è \(marker)")
                await ca.stop()
                try a.createPortableBackup(to: file, passphrase: pass, state: SetupState())
                check(FileManager.default.fileExists(atPath: file.path), "portable backup written")
                let raw = try Data(contentsOf: file)
                check(raw.range(of: Data(marker.utf8)) == nil, "backup file does not contain the memory in clear")
                do { try a.createPortableBackup(to: base.appendingPathComponent("w"), passphrase: "short", state: SetupState()); check(false, "short passphrase refused") } catch {
                    check(true, "short passphrase refused")
                }
                a.stop()

                check(b.isFreshInstall, "second home starts empty")
                do { _ = try b.restorePortableBackup(from: file, passphrase: "password-sbagliata", state: SetupState()); check(false, "wrong password refused") } catch {
                    check(b.isFreshInstall, "wrong password refused and nothing written")
                }
                var bad = raw; bad[bad.count - 5] ^= 0xFF
                let badFile = base.appendingPathComponent("bad.jarvisbackup"); try bad.write(to: badFile)
                do { _ = try b.restorePortableBackup(from: badFile, passphrase: pass, state: SetupState()); check(false, "tampered file refused") } catch {
                    check(b.isFreshInstall, "tampered file refused and nothing written")
                }

                let state = try b.restorePortableBackup(from: file, passphrase: pass, state: SetupState())
                check(state.database == PortableBackup.databaseAfterRestore, "restore selects the restored database")
                try b.start(state)
                let cb = try CoreConnection(socketPath: b.paths.coreSocket.path)
                await cb.start()
                let found = try await cb.searchMemory(marker)
                check(found.items.contains { $0.content.contains(marker) }, "memory survived the move to a fresh home")
                await cb.stop()
                b.stop()
                do { _ = try b.restorePortableBackup(from: file, passphrase: pass, state: state); check(false, "restore over existing data refused") } catch {
                    check(true, "restore over existing data refused")
                }
            } catch { failures.add("\(error)"); print("selftest: FAILED - \(error)") }
        }
        done.wait()
        for f in failures.all { print("selftest: FAILED \(f)") }
        return failures.all.isEmpty ? 0 : 1
    }
}
