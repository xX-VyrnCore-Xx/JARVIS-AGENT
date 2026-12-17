import AVFoundation
import Foundation

enum MicAccess: Sendable, Equatable { case notDetermined, denied, restricted, authorized, noInputDevice }

/// Real microphone level metering through AVFoundation. It measures loudness only: there is no
/// speech recognition behind it yet, and the UI says so.
@MainActor
final class MicLevelMonitor {
    private let engine = AVAudioEngine()
    private(set) var capturing = false
    var onLevel: (@MainActor (Double) -> Void)?
    /// Called after the engine was stopped by the system (headphones plugged in, input device changed, sleep): the owner of this
    /// monitor must start it again, otherwise it would keep believing it is listening.
    var onInterrupted: (@MainActor () -> Void)?
    private var smoothed = 0.0
    private var configObserver: NSObjectProtocol?

    static var access: MicAccess {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: AVCaptureDevice.default(for: .audio) == nil ? .noInputDevice : .authorized
        case .denied: .denied
        case .restricted: .restricted
        default: .notDetermined
        }
    }

    /// Starts metering and, when `utterance` is given, also records the speech that follows (see `UtteranceRecorder`).
    func start(recordingTo recorder: ((AVAudioFormat) -> UtteranceRecorder?)? = nil) async -> MicAccess {
        if Self.access == .notDetermined {
            _ = await AVCaptureDevice.requestAccess(for: .audio)
        }
        let a = Self.access
        guard a == .authorized, !capturing else { return a }
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0 else { return .noInputDevice }
        // The tap runs on a realtime audio thread: it must be built outside the main actor, or the Swift 6
        // runtime traps on the isolation check (this was the microphone crash).
        let sink = LevelSink { [weak self] level in Task { @MainActor in self?.push(level) } }
        let rec = recorder?(format)
        Self.installLevelTap(on: input, format: format, sink: sink, recorder: rec)
        do {
            try engine.start()
            capturing = true
            configObserver = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.interrupted() }
            }
            return .authorized
        } catch {
            input.removeTap(onBus: 0)
            return .noInputDevice
        }
    }

    nonisolated static func installLevelTap(on input: AVAudioNode, format: AVAudioFormat, sink: LevelSink, recorder: UtteranceRecorder? = nil) {
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            recorder?.feed(buffer)
            guard let ch = buffer.floatChannelData?[0] else { return }
            let n = Int(buffer.frameLength)
            var sum: Float = 0
            for i in 0..<n { sum += ch[i] * ch[i] }
            let rms = Double((sum / Float(max(1, n))).squareRoot())
            sink.send(min(1, rms * 8))
        }
    }

    private func interrupted() {
        guard capturing else { return }
        stop()
        onInterrupted?()
    }

    func stop() {
        guard capturing else { return }
        if let o = configObserver { NotificationCenter.default.removeObserver(o); configObserver = nil }
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        capturing = false
        smoothed = 0
        onLevel?(0)
    }

    private func push(_ level: Double) {
        smoothed = smoothed * 0.6 + level * 0.4
        onLevel?(smoothed)
    }
}

/// Carries a level from the audio thread to the main actor without any actor isolation of its own.
final class LevelSink: @unchecked Sendable {
    private let handler: @Sendable (Double) -> Void
    init(_ handler: @escaping @Sendable (Double) -> Void) { self.handler = handler }
    func send(_ level: Double) { handler(level) }
}

/// `JARVIS --mic-selftest`: drives the very same tap code from a manual-rendering engine with a synthetic tone
/// (no microphone, no permission), proving the audio-thread callback no longer trips the actor isolation check.
enum MicSelfTest {
    static func run() -> Int32 {
        let engine = AVAudioEngine()
        let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1)!
        var phase = 0.0
        let src = AVAudioSourceNode(format: format) { _, _, frames, abl in
            let buf = UnsafeMutableAudioBufferListPointer(abl)
            for i in 0..<Int(frames) {
                phase += 2 * .pi * 440 / 48_000
                (buf[0].mData!.assumingMemoryBound(to: Float.self))[i] = Float(sin(phase)) * 0.5
            }
            return noErr
        }
        engine.attach(src); engine.connect(src, to: engine.mainMixerNode, format: format)
        do { try engine.enableManualRenderingMode(.offline, format: format, maximumFrameCount: 4096) } catch { print("selftest: FAILED \(error)"); return 1 }
        let got = LockedDouble()
        MicLevelMonitor.installLevelTap(on: engine.mainMixerNode, format: format, sink: LevelSink { got.max($0) })
        do { try engine.start() } catch { print("selftest: FAILED \(error)"); return 1 }
        let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4096)!
        for _ in 0..<30 { _ = try? engine.renderOffline(4096, to: out) }
        Thread.sleep(forTimeInterval: 0.3)
        engine.stop()
        print("selftest: tap delivered level \(got.value)")
        return got.value > 0.01 ? 0 : 1
    }
}

final class LockedDouble: @unchecked Sendable {
    private let lock = NSLock(); private var v = 0.0
    func max(_ x: Double) { lock.lock(); v = Swift.max(v, x); lock.unlock() }
    var value: Double { lock.lock(); defer { lock.unlock() }; return v }
}
