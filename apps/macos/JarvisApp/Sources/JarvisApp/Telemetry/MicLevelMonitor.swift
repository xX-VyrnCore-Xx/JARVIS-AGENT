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
    private var smoothed = 0.0

    static var access: MicAccess {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: AVCaptureDevice.default(for: .audio) == nil ? .noInputDevice : .authorized
        case .denied: .denied
        case .restricted: .restricted
        default: .notDetermined
        }
    }

    func start() async -> MicAccess {
        if Self.access == .notDetermined {
            _ = await AVCaptureDevice.requestAccess(for: .audio)
        }
        let a = Self.access
        guard a == .authorized, !capturing else { return a }
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0 else { return .noInputDevice }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            guard let ch = buffer.floatChannelData?[0] else { return }
            let n = Int(buffer.frameLength)
            var sum: Float = 0
            for i in 0..<n { sum += ch[i] * ch[i] }
            let rms = Double((sum / Float(max(1, n))).squareRoot())
            let level = min(1, rms * 8)
            Task { @MainActor in self?.push(level) }
        }
        do {
            try engine.start()
            capturing = true
            return .authorized
        } catch {
            input.removeTap(onBus: 0)
            return .noInputDevice
        }
    }

    func stop() {
        guard capturing else { return }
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
