import Foundation

/// `JARVIS --models-selftest`: exercises the catalog policy and the verify-then-install path without any network.
enum ModelSelfTest {
    static func run() -> Int32 {
        var failures: [String] = []
        func check(_ ok: Bool, _ what: String) { if ok { print("selftest: ok - \(what)") } else { failures.append(what); print("selftest: FAILED - \(what)") } }

        for m in ModelCatalog.all {
            check(ModelCatalog.allows(m.url) && m.sha256.count == 64 && m.sha256.allSatisfy(\.isHexDigit) && m.bytes > 0, "catalog entry \(m.id) is https, allow-listed, hash pinned")
        }
        check(!ModelCatalog.allows(URL(string: "http://huggingface.co/x")!), "plain http refused")
        check(!ModelCatalog.allows(URL(string: "https://evilhuggingface.co/x")!), "look-alike host refused")
        check(!ModelCatalog.allows(URL(string: "https://example.com/x")!), "foreign host refused")
        check(ModelCatalog.allows(URL(string: "https://us.aws.cdn.hf.co/x")!), "publisher CDN accepted")

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-models-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let payload = Data("jarvis model self-test payload".utf8)
        let good = ModelSpec(
            id: "t", title: "t", purpose: "t", file: "t.bin", url: URL(string: "https://huggingface.co/t")!, bytes: Int64(payload.count),
            sha256: "", note: "")
        func spec(hash: String, bytes: Int64) -> ModelSpec { ModelSpec(id: good.id, title: "t", purpose: "t", file: good.file, url: good.url, bytes: bytes, sha256: hash, note: "") }
        func temp() -> URL { let u = dir.appendingPathComponent("dl-\(UUID().uuidString)"); try? payload.write(to: u); return u }
        let t0 = temp()
        let digest = (try? ModelStore.sha256(of: t0)) ?? ""
        let abc = dir.appendingPathComponent("abc"); try? Data("abc".utf8).write(to: abc)
        check((try? ModelStore.sha256(of: abc)) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "sha256 matches the standard test vector")
        let dest = dir.appendingPathComponent("models/t.bin")
        check(ModelStore.install(t0, as: spec(hash: digest, bytes: Int64(payload.count)), to: dest) == nil && FileManager.default.fileExists(atPath: dest.path), "matching file installed")
        let bad = temp()
        let dest2 = dir.appendingPathComponent("models/bad.bin")
        check(
            ModelStore.install(bad, as: spec(hash: String(repeating: "0", count: 64), bytes: Int64(payload.count)), to: dest2) != nil && !FileManager.default.fileExists(atPath: dest2.path)
                && !FileManager.default.fileExists(atPath: bad.path), "wrong hash refused and discarded")
        let short = temp()
        check(ModelStore.install(short, as: spec(hash: digest, bytes: Int64(payload.count) + 1), to: dest2) != nil && !FileManager.default.fileExists(atPath: dest2.path), "wrong size refused")
        return failures.isEmpty ? 0 : 1
    }
}
