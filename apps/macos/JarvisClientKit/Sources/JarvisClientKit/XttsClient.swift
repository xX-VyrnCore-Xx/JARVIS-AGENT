import AVFoundation
import Foundation

/// Optional local XTTS v2 voice (services/xtts). Configured by `xtts.json` ({"port": 8765, "token": "…"}) in the app's
/// support folder; absent or unreachable means "not available" and the system voice is used. Loopback only.
public struct XttsConfig: Equatable, Sendable {
    public let port: Int
    public let token: String

    public init(port: Int, token: String) { self.port = port; self.token = token }

    /// Parses the file contents; nil unless the token is non-empty and the port is a real one.
    public static func parse(_ data: Data) -> XttsConfig? {
        guard let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let token = o["token"] as? String, !token.isEmpty,
            let port = (o["port"] as? Int) ?? Optional(8765), (1024...65535).contains(port)
        else { return nil }
        return XttsConfig(port: port, token: token)
    }
}

public enum XttsClient {
    /// The WAV bytes for `text`, or nil when XTTS is not set up, not running, or refuses (the caller falls back).
    public static func synthesize(_ text: String, language: String, config: XttsConfig) async -> Data? {
        guard let url = URL(string: "http://127.0.0.1:\(config.port)/tts") else { return nil }
        var req = URLRequest(url: url, timeoutInterval: 60)
        req.httpMethod = "POST"
        req.setValue("Bearer \(config.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: ["text": text, "language": language])
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
            (resp as? HTTPURLResponse)?.statusCode == 200, !data.isEmpty
        else { return nil }
        return data
    }

    /// Decodes WAV bytes into PCM buffers.
    public static func buffers(fromWAV data: Data) -> [AVAudioPCMBuffer]? {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-xtts-\(UUID().uuidString).wav")
        defer { try? FileManager.default.removeItem(at: tmp) }
        guard (try? data.write(to: tmp, options: .atomic)) != nil, let f = try? AVAudioFile(forReading: tmp),
            let b = AVAudioPCMBuffer(pcmFormat: f.processingFormat, frameCapacity: AVAudioFrameCount(f.length)),
            (try? f.read(into: b)) != nil, b.frameLength > 0
        else { return nil }
        return [b]
    }
}
