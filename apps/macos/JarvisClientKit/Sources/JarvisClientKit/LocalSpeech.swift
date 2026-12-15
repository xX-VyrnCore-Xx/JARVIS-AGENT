import AVFoundation
import Foundation
import NaturalLanguage

/// Local, no-fee text to speech with the voices installed in macOS (REQ-VOC-003). Nothing leaves the
/// machine and no model is downloaded: if no voice exists for the language the result says so.
private final class Collected: @unchecked Sendable { var out: [AVAudioPCMBuffer] = []; var done = false }

public enum LocalSpeech {
    public enum Failure: Error, Equatable { case noVoice(language: String), emptyText, silent }

    /// "it" or "en", from the text itself. Anything else falls back to the system language.
    public static func language(of text: String) -> String {
        let r = NLLanguageRecognizer()
        r.languageConstraints = [.italian, .english]
        r.processString(text)
        return r.dominantLanguage == .english ? "en" : "it"
    }

    /// Best installed voice for the language: highest quality tier, then a stable name order.
    /// English prefers a calm British male system voice (the butler register), then any en-GB voice, then the rest.
    /// This is a generic style, not an imitation of any real person.
    public static let preferredEnglish = ["Daniel", "Oliver", "Arthur"]

    public static func voice(language: String, from voices: [AVSpeechSynthesisVoice] = AVSpeechSynthesisVoice.speechVoices()) -> AVSpeechSynthesisVoice? {
        func rank(_ v: AVSpeechSynthesisVoice) -> Int {
            guard language == "en" else { return 0 }
            if let i = preferredEnglish.firstIndex(where: { v.name.hasPrefix($0) }), v.language == "en-GB" { return 100 - i }
            return v.language == "en-GB" ? 10 : 0
        }
        return voices.filter { $0.language.hasPrefix(language) }
            .sorted { (rank($0), $0.quality.rawValue, $1.name) > (rank($1), $1.quality.rawValue, $0.name) }
            .first
    }

    /// Synthesizes into PCM buffers without playing anything.
    @MainActor public static func render(_ text: String) async throws -> (buffers: [AVAudioPCMBuffer], voice: AVSpeechSynthesisVoice) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { throw Failure.emptyText }
        let lang = language(of: clean)
        guard let voice = voice(language: lang) else { throw Failure.noVoice(language: lang) }
        let u = AVSpeechUtterance(string: clean)
        u.voice = voice
        if lang == "en" { u.pitchMultiplier = 0.92; u.rate = AVSpeechUtteranceDefaultSpeechRate * 0.95 }
        let synth = AVSpeechSynthesizer()
        let box = Collected()
        synth.write(u) { b in
            guard let pcm = b as? AVAudioPCMBuffer else { return }
            if pcm.frameLength == 0 { box.done = true } else { box.out.append(pcm) }
        }
        // The synthesizer calls back on its own schedule: wait for its end marker, or for it to go
        // quiet after producing audio, and give up after 20 s rather than hang.
        var waited = 0, lastCount = -1, idle = 0
        while !box.done, waited < 200 {
            try? await Task.sleep(for: .milliseconds(100))
            waited += 1
            if box.out.count == lastCount, !box.out.isEmpty { idle += 1 } else { idle = 0; lastCount = box.out.count }
            if idle >= 10 { break }
        }
        let buffers = box.out
        withExtendedLifetime(synth) {}
        guard buffers.contains(where: { rms($0) > 0.0005 }) else { throw Failure.silent }
        return (buffers, voice)
    }

    /// Root mean square of the first channel: the real amplitude of what will be played.
    public static func rms(_ b: AVAudioPCMBuffer) -> Double {
        let n = Int(b.frameLength)
        guard n > 0 else { return 0 }
        var sum = 0.0
        if let f = b.floatChannelData?[0] {
            for i in 0..<n { sum += Double(f[i]) * Double(f[i]) }
        } else if let s = b.int16ChannelData?[0] {
            for i in 0..<n { let v = Double(s[i]) / 32768; sum += v * v }
        } else {
            return 0
        }
        return (sum / Double(n)).squareRoot()
    }

    /// Characters of `text` that were heard when `played` of `total` samples reached the output.
    public static func deliveredChars(text: String, playedSamples: Int, totalSamples: Int) -> Int {
        guard totalSamples > 0 else { return 0 }
        let f = min(1, max(0, Double(playedSamples) / Double(totalSamples)))
        return Int((Double(text.count) * f).rounded(.down))
    }
}

/// Plays rendered speech and reports what is really happening to the presence layer. One reply at a
/// time; a barge-in stops the output at once and reports the heard boundary.
@MainActor public final class SpeechPlayer {
    public private(set) var gate = PlaybackGate()
    public private(set) var text = ""
    public var onChange: (() -> Void)?
    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    private var totalSamples = 0
    private var attached = false

    public init() {}

    public var speaking: Bool { gate.speaking }
    public var amplitude: Double { gate.amplitude }
    public var muted: Bool { gate.muted }
    public func setMuted(_ m: Bool) { gate.setMuted(m); node.volume = m ? 0 : 1; onChange?() }

    /// Speaks `text`. Returns after playback started; throws when there is nothing honest to play.
    public func speak(_ text: String) async throws {
        _ = bargeIn()
        let (buffers, _) = try await LocalSpeech.render(text)
        guard let format = buffers.first?.format else { throw LocalSpeech.Failure.silent }
        if !attached { engine.attach(node); attached = true }
        engine.disconnectNodeOutput(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        if !engine.isRunning { try engine.start() }
        self.text = text
        totalSamples = buffers.reduce(0) { $0 + Int($1.frameLength) }
        let generation = gate.generation
        for b in buffers { gate.enqueue(.init(generation: generation, samples: Int(b.frameLength), rms: LocalSpeech.rms(b))) }
        let last = buffers.count - 1
        for (i, b) in buffers.enumerated() {
            node.scheduleBuffer(b, completionCallbackType: .dataPlayedBack) { [weak self] _ in
                Task { @MainActor in
                    guard let self, self.gate.generation == generation else { return }
                    if i == last { self.gate.finish() } else { _ = self.gate.playNext() }
                    self.onChange?()
                }
            }
        }
        node.volume = gate.muted ? 0 : 1
        node.play()
        _ = gate.playNext()
        onChange?()
    }

    /// Stops now. Returns the characters of the current reply that were actually heard, or nil when
    /// nothing was playing.
    @discardableResult public func bargeIn() -> Int? {
        let was = gate.speaking || !gate.queue.isEmpty
        let samples = gate.playedSamples
        let spoken = text
        node.stop()
        _ = gate.bargeIn()
        onChange?()
        guard was else { return nil }
        return LocalSpeech.deliveredChars(text: spoken, playedSamples: samples, totalSamples: totalSamples)
    }
}
