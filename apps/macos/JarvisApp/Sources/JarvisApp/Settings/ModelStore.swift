import CryptoKit
import Foundation
import Observation

enum ModelState: Equatable {
    case absent
    case downloading(received: Int64, total: Int64)
    case verifying
    case installed
    case failed(String)
}

/// Downloads local models only when the owner asks, from an allow-listed https host, verifies size and SHA-256 and
/// installs atomically. Nothing is fetched at launch or in the background.
@MainActor @Observable
final class ModelStore: NSObject {
    private(set) var states: [String: ModelState] = [:]
    let directory: URL

    @ObservationIgnored private var session: URLSession!
    @ObservationIgnored private var tasks: [Int: String] = [:]  // task id -> spec id
    @ObservationIgnored private var running: [String: URLSessionDownloadTask] = [:]
    @ObservationIgnored private var resume: [String: Data] = [:]

    init(directory: URL = RuntimePaths.standard().support.appendingPathComponent("models", isDirectory: true)) {
        self.directory = directory
        super.init()
        session = URLSession(configuration: .ephemeral, delegate: self, delegateQueue: nil)
        refresh()
    }

    func path(of spec: ModelSpec) -> URL { directory.appendingPathComponent(spec.file) }
    func state(_ spec: ModelSpec) -> ModelState { states[spec.id] ?? .absent }
    var installedBytes: Int64 { ModelCatalog.all.filter { state($0) == .installed }.reduce(0) { $0 + $1.bytes } }

    /// A file counts as installed only if it has exactly the expected size (full hash check ran at install time).
    func refresh() {
        for spec in ModelCatalog.all {
            if case .downloading = states[spec.id] { continue }
            if case .verifying = states[spec.id] { continue }
            let size = (try? FileManager.default.attributesOfItem(atPath: path(of: spec).path)[.size] as? Int64) ?? nil
            states[spec.id] = size == spec.bytes ? .installed : .absent
        }
    }

    func download(_ spec: ModelSpec) {
        guard ModelCatalog.allows(spec.url), running[spec.id] == nil, state(spec) != .installed else { return }
        let free = (try? directory.deletingLastPathComponent().resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]).volumeAvailableCapacityForImportantUsage) ?? nil
        if let free, free < spec.bytes * 2 { states[spec.id] = .failed("Spazio libero insufficiente."); return }
        let task: URLSessionDownloadTask
        if let data = resume[spec.id] { task = session.downloadTask(withResumeData: data) } else { task = session.downloadTask(with: spec.url) }
        resume[spec.id] = nil
        tasks[task.taskIdentifier] = spec.id
        running[spec.id] = task
        states[spec.id] = .downloading(received: 0, total: spec.bytes)
        task.resume()
    }

    /// Stops a download; the partial data is kept in memory so "Riprendi" continues where it stopped.
    func pause(_ spec: ModelSpec) {
        guard let task = running[spec.id] else { return }
        task.cancel(byProducingResumeData: { [weak self] data in
            Task { @MainActor in
                self?.resume[spec.id] = data
                self?.running[spec.id] = nil
                self?.states[spec.id] = .absent
            }
        })
    }

    func cancel(_ spec: ModelSpec) {
        running[spec.id]?.cancel(); running[spec.id] = nil; resume[spec.id] = nil
        states[spec.id] = .absent
    }

    func remove(_ spec: ModelSpec) {
        try? FileManager.default.removeItem(at: path(of: spec))
        states[spec.id] = .absent
    }

    // MARK: Verification (also used by the self-test)

    nonisolated static func sha256(of url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try handle.read(upToCount: 1 << 20), !chunk.isEmpty { hasher.update(data: chunk) }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    /// Checks size and hash of `temp`, then moves it to `destination` atomically. The temp file is deleted on any failure.
    nonisolated static func install(_ temp: URL, as spec: ModelSpec, to destination: URL) -> String? {
        defer { try? FileManager.default.removeItem(at: temp) }
        let size = (try? FileManager.default.attributesOfItem(atPath: temp.path)[.size] as? Int64) ?? nil
        guard size == spec.bytes else { return "Dimensione diversa da quella attesa: file scartato." }
        guard let digest = try? sha256(of: temp) else { return "Impossibile leggere il file scaricato." }
        guard digest == spec.sha256 else { return "Impronta SHA-256 diversa da quella pubblicata: file scartato." }
        do {
            try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
            let staged = destination.deletingLastPathComponent().appendingPathComponent(".\(spec.file).part")
            try? FileManager.default.removeItem(at: staged)
            try FileManager.default.copyItem(at: temp, to: staged)
            _ = try FileManager.default.replaceItemAt(destination, withItemAt: staged)
            return nil
        } catch { return "Salvataggio non riuscito: \(error.localizedDescription)" }
    }
}

extension ModelStore: URLSessionDownloadDelegate {
    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData _: Int64, totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64) {
        let id = downloadTask.taskIdentifier
        Task { @MainActor in
            guard let spec = self.tasks[id] else { return }
            self.states[spec] = .downloading(received: totalBytesWritten, total: totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : (ModelCatalog.all.first { $0.id == spec }?.bytes ?? 0))
        }
    }

    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        // The system deletes `location` when this returns, so take it over synchronously.
        let kept = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-model-\(UUID().uuidString)")
        let ok = (try? FileManager.default.moveItem(at: location, to: kept)) != nil
        let status = (downloadTask.response as? HTTPURLResponse)?.statusCode ?? 0
        let id = downloadTask.taskIdentifier
        Task { @MainActor in
            guard let specID = self.tasks[id], let spec = ModelCatalog.all.first(where: { $0.id == specID }) else { try? FileManager.default.removeItem(at: kept); return }
            self.tasks[id] = nil; self.running[specID] = nil
            guard ok, (200..<300).contains(status) else {
                try? FileManager.default.removeItem(at: kept)
                self.states[specID] = .failed("Il server ha risposto \(status).")
                return
            }
            self.states[specID] = .verifying
            let dest = self.path(of: spec)
            let err = await Task.detached { Self.install(kept, as: spec, to: dest) }.value
            self.states[specID] = err.map { .failed($0) } ?? .installed
        }
    }

    nonisolated func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error, (error as NSError).code != NSURLErrorCancelled else { return }
        let id = task.taskIdentifier
        let resumeData = (error as NSError).userInfo[NSURLSessionDownloadTaskResumeData] as? Data
        Task { @MainActor in
            guard let spec = self.tasks[id] else { return }
            self.tasks[id] = nil; self.running[spec] = nil
            self.resume[spec] = resumeData
            self.states[spec] = .failed(resumeData == nil ? "Download interrotto: \(error.localizedDescription)" : "Connessione interrotta: puoi riprendere.")
        }
    }

    /// Refuses any redirect that leaves the allow-list or drops to plain http.
    nonisolated func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(request.url.map(ModelCatalog.allows) == true ? request : nil)
    }
}
