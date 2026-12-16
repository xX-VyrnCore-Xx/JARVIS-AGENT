import Foundation

/// Finds the wake word "JARVIS" in what the local recognizer heard. Speech recognizers often misspell a proper
/// name, so a word within edit distance 2 of it counts. Pure text logic: nothing here touches audio.
public enum WakeWord {
    public struct Match: Equatable, Sendable {
        /// What the owner said after the wake word (empty when only the name was said).
        public let command: String
    }

    public static let name = "jarvis"

    /// `nil` when the text does not contain the wake word.
    public static func match(_ text: String) -> Match? {
        let words = text.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        for (i, w) in words.enumerated() {
            let token = w.lowercased().filter { $0.isLetter }
            guard token.count >= 4, token.count <= 9, distance(token, name) <= 2 || token.hasSuffix("arvis") else { continue }
            // Do not take ordinary words as the name: the first letter must be a sound that can open it.
            guard let first = token.first, "jgyic".contains(first) else { continue }
            let rest = words.dropFirst(i + 1).joined(separator: " ")
            let command = rest.trimmingCharacters(in: CharacterSet.whitespaces.union(.punctuationCharacters))
            return Match(command: command)
        }
        return nil
    }

    static func distance(_ a: String, _ b: String) -> Int {
        let a = Array(a), b = Array(b)
        var prev = Array(0...b.count)
        for i in 1...max(a.count, 1) where !a.isEmpty {
            var cur = [i] + Array(repeating: 0, count: b.count)
            for j in 1...b.count {
                cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] == b[j - 1] ? 0 : 1))
            }
            prev = cur
        }
        return prev[b.count]
    }
}
