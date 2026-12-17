import AVFoundation
import Foundation
import JarvisClientKit

/// Local speech to text: whisper.cpp (bundled in the app) with a Whisper model the owner downloaded in Settings.
/// Nothing leaves the Mac. If the engine or a model is missing, `Failure` says exactly which.
struct WhisperEngine: Sendable {
    enum Failure: Error, Equatable, CustomStringConvertible {
        case engineMissing, modelMissing, failed(String), nothingHeard
        var description: String {
            switch self {
            case .engineMissing: "motore di riconoscimento non incluso in questa build"
            case .modelMissing: "nessun modello vocale: scaricane uno da Impostazioni → Modelli locali"
            case .failed(let m): "riconoscimento fallito: \(m)"
            case .nothingHeard: "non ho sentito nulla"
            }
        }
    }

    let cli: URL
    let model: URL

    /// Bundled binary first (`JARVIS_WHISPER_CLI` overrides, for tests), then the first installed catalog model in preference order.
    static func locate(models: URL = RuntimePaths.standard().support.appendingPathComponent("models", isDirectory: true)) throws -> WhisperEngine {
        let env = ProcessInfo.processInfo.environment["JARVIS_WHISPER_CLI"]
        let bundled = Bundle.main.resourceURL?.appendingPathComponent("bin/whisper-cli")
        guard let cli = [env.map { URL(fileURLWithPath: $0) }, bundled].compactMap({ $0 }).first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else {
            throw Failure.engineMissing
        }
        let order = ModelCatalog.speech.sorted { ($0.recommended ? 0 : 1, $0.bytes) < ($1.recommended ? 0 : 1, $1.bytes) }
        for spec in order {
            let p = models.appendingPathComponent(spec.file)
            if let size = (try? FileManager.default.attributesOfItem(atPath: p.path)[.size]) as? Int64, size == spec.bytes { return WhisperEngine(cli: cli, model: p) }
        }
        throw Failure.modelMissing
    }

    /// Transcribes 16 kHz mono samples. `language` is "it" or "en" (nil = detect).
    func transcribe(_ samples: [Float], language: String?) async throws -> String {
        guard samples.count > 16_000 / 4 else { throw Failure.nothingHeard }
        let wav = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-\(UUID().uuidString).wav")
        defer { try? FileManager.default.removeItem(at: wav) }
        try Self.wav(samples).write(to: wav, options: .atomic)
        let cli = cli, model = model
        return try await Task.detached(priority: .userInitiated) {
            let p = Process()
            p.executableURL = cli
            p.arguments = ["-m", model.path, "-f", wav.path, "-l", language ?? "auto", "-nt", "-np", "-t", "4"]
            let out = Pipe()
            // stderr is not used: leaving it on a pipe nobody reads can fill the buffer and hang the process.
            p.standardOutput = out; p.standardError = FileHandle.nullDevice
            do { try p.run() } catch { throw Failure.failed("\(error.localizedDescription)") }
            // A recognizer that hangs must not freeze the always-listening loop: stop it after a generous multiple of the audio length.
            let watchdog = ProcessWatchdog(p)
            watchdog.arm(after: max(30, Double(samples.count) / 16_000 * 8))
            let data = out.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            watchdog.disarm()
            if watchdog.fired { throw Failure.failed("tempo scaduto") }
            guard p.terminationStatus == 0 else { throw Failure.failed("codice \(p.terminationStatus)") }
            guard let text = Transcript.clean(String(decoding: data, as: UTF8.self)) else { throw Failure.nothingHeard }
            return text
        }.value
    }

    /// 16-bit PCM WAV, 16 kHz mono.
    static func wav(_ samples: [Float]) -> Data {
        var d = Data()
        func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        let bytes = UInt32(samples.count * 2)
        d.append("RIFF".data(using: .ascii)!); u32(36 + bytes); d.append("WAVEfmt ".data(using: .ascii)!)
        u32(16); u16(1); u16(1); u32(16_000); u32(32_000); u16(2); u16(16)
        d.append("data".data(using: .ascii)!); u32(bytes)
        for s in samples { u16(UInt16(bitPattern: Int16(max(-1, min(1, s)) * 32767))) }
        return d
    }

    /// Reads a WAV file back into 16 kHz mono samples (any source rate/channels), for tests and self-tests.
    static func load(_ url: URL) throws -> [Float] {
        let f = try AVAudioFile(forReading: url)
        let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
        guard let r = Resampler(from: f.processingFormat, to: target) else { throw Failure.failed("formato audio non supportato") }
        return try r.convertAll(file: f)
    }
}

/// Terminates a child process that runs too long. Used from a background thread, hence the lock.
final class ProcessWatchdog: @unchecked Sendable {
    private let process: Process
    private let lock = NSLock()
    private var item: DispatchWorkItem?
    private var didFire = false
    init(_ process: Process) { self.process = process }

    var fired: Bool { lock.lock(); defer { lock.unlock() }; return didFire }

    func arm(after seconds: Double) {
        let w = DispatchWorkItem { [self] in
            lock.lock(); didFire = true; lock.unlock()
            if process.isRunning { process.terminate() }
        }
        lock.lock(); item = w; lock.unlock()
        DispatchQueue.global().asyncAfter(deadline: .now() + seconds, execute: w)
    }

    func disarm() { lock.lock(); item?.cancel(); item = nil; lock.unlock() }
}

/// Converts audio to 16 kHz mono. Not isolated: it is used from the audio thread.
final class Resampler: @unchecked Sendable {
    private let converter: AVAudioConverter
    private let target: AVAudioFormat
    init?(from: AVAudioFormat, to: AVAudioFormat) {
        guard let c = AVAudioConverter(from: from, to: to) else { return nil }
        converter = c; target = to
    }

    func convert(_ buffer: AVAudioPCMBuffer) -> [Float] {
        let ratio = target.sampleRate / buffer.format.sampleRate
        guard let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 64) else { return [] }
        var fed = false
        var err: NSError?
        converter.convert(to: out, error: &err) { _, status in
            if fed { status.pointee = .noDataNow; return nil }
            fed = true; status.pointee = .haveData; return buffer
        }
        guard err == nil, let ch = out.floatChannelData?[0] else { return [] }
        return Array(UnsafeBufferPointer(start: ch, count: Int(out.frameLength)))
    }

    func convertAll(file: AVAudioFile) throws -> [Float] {
        var all: [Float] = []
        while file.framePosition < file.length {
            guard let b = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 16_384) else { break }
            try file.read(into: b)
            all += convert(b)
        }
        return all
    }
}

/// Collects what the microphone hears, decides when the sentence has ended and hands over the samples.
final class UtteranceRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var samples: [Float] = []
    private var endpointer = Endpointer()
    private var finished = false
    private let resampler: Resampler
    private let onEnd: @Sendable (Endpointer.Decision, [Float]) -> Void

    init?(format: AVAudioFormat, onEnd: @escaping @Sendable (Endpointer.Decision, [Float]) -> Void) {
        let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
        guard let r = Resampler(from: format, to: target) else { return nil }
        resampler = r; self.onEnd = onEnd
    }

    /// Audio-thread entry point.
    func feed(_ buffer: AVAudioPCMBuffer) {
        let chunk = resampler.convert(buffer)
        guard !chunk.isEmpty else { return }
        var sum: Float = 0
        for v in chunk { sum += v * v }
        let rms = Double((sum / Float(chunk.count)).squareRoot())
        lock.lock()
        if finished { lock.unlock(); return }
        samples += chunk
        let d = endpointer.feed(rms: rms, seconds: Double(chunk.count) / 16_000)
        var result: [Float]?
        if d != .listening { finished = true; result = samples }
        lock.unlock()
        if let result { onEnd(d, result) }
    }
}
