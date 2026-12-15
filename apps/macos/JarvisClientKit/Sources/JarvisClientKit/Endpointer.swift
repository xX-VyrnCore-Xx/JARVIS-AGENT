import Foundation

/// Decides when a spoken request has ended (REQ-VOICE-102 endpointing). Pure: it sees only the loudness of consecutive audio
/// slices and the time each covers, so it behaves the same on a live microphone and on a recording.
public struct Endpointer: Sendable {
    public enum Decision: Sendable, Equatable {
        /// Keep listening.
        case listening
        /// Speech was heard and then stopped: transcribe now.
        case finished
        /// Nothing was said for too long.
        case gaveUp
        /// The utterance hit the hard length limit.
        case tooLong
    }

    public var speechThreshold: Double
    public var trailingSilence: Double
    public var waitForSpeech: Double
    public var maxLength: Double
    public private(set) var heardSpeech = false
    public private(set) var elapsed = 0.0
    private var silence = 0.0
    private var noiseFloor: Double?

    public init(speechThreshold: Double = 0.02, trailingSilence: Double = 1.1, waitForSpeech: Double = 8, maxLength: Double = 30) {
        self.speechThreshold = speechThreshold
        self.trailingSilence = trailingSilence
        self.waitForSpeech = waitForSpeech
        self.maxLength = maxLength
    }

    /// Feeds one slice (`rms` of its samples, `seconds` of audio). The room's own noise, measured on the first slices, raises the
    /// bar so a fan or street noise is not taken for speech.
    public mutating func feed(rms: Double, seconds: Double) -> Decision {
        elapsed += seconds
        if elapsed <= 0.3 { noiseFloor = max(noiseFloor ?? 0, rms) }
        let bar = max(speechThreshold, (noiseFloor ?? 0) * 3)
        if rms >= bar {
            heardSpeech = true
            silence = 0
        } else if heardSpeech {
            silence += seconds
        }
        if elapsed >= maxLength { return .tooLong }
        if heardSpeech, silence >= trailingSilence { return .finished }
        if !heardSpeech, elapsed >= waitForSpeech { return .gaveUp }
        return .listening
    }
}

/// Cleans what a speech engine returned. Whisper marks silence and noise with bracketed tokens such as `[BLANK_AUDIO]`;
/// those are not something the owner said.
public enum Transcript {
    public static func clean(_ raw: String) -> String? {
        var t = raw.replacingOccurrences(of: "\\[[^\\]]*\\]|\\([^)]*\\)", with: " ", options: .regularExpression)
        t = t.split(whereSeparator: \.isWhitespace).joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
        return t.contains(where: \.isLetter) ? t : nil
    }

    /// Share of the expected words found in the recognized text (case, accents and punctuation ignored).
    public static func wordRecall(expected: String, got: String) -> Double {
        func words(_ s: String) -> [String] {
            s.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: nil)
                .components(separatedBy: CharacterSet.alphanumerics.inverted).filter { !$0.isEmpty }
        }
        let e = words(expected), g = Set(words(got))
        guard !e.isEmpty else { return 0 }
        return Double(e.filter(g.contains).count) / Double(e.count)
    }
}
