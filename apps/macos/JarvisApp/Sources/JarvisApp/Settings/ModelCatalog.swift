import Foundation

/// A downloadable local model. Everything the owner needs to decide is here: source, exact size and the SHA-256
/// the file must match (taken from the publisher's own Git LFS pointer, so a tampered or truncated file is refused).
struct ModelSpec: Identifiable, Sendable, Equatable {
    let id: String
    let title: String
    let purpose: String
    let file: String
    let url: URL
    let bytes: Int64
    let sha256: String
    let note: String
    var recommended = false
}

enum ModelCatalog {
    /// Hosts a model download may touch, including CDN redirects. Anything else is refused.
    static let allowedHostSuffixes = ["huggingface.co", "hf.co"]

    static func allows(_ url: URL) -> Bool {
        guard url.scheme == "https", let host = url.host?.lowercased() else { return false }
        return allowedHostSuffixes.contains { host == $0 || host.hasSuffix("." + $0) }
    }

    private static func whisper(_ file: String) -> URL {
        URL(string: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/\(file)")!
    }

    /// Whisper speech-to-text models for `whisper.cpp` (the local baseline of REQ-VOC-002).
    static let speech: [ModelSpec] = [
        .init(
            id: "whisper-tiny", title: "Whisper tiny", purpose: "Riconoscimento vocale", file: "ggml-tiny.bin", url: whisper("ggml-tiny.bin"),
            bytes: 77_691_713, sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
            note: "Il più veloce, poco preciso in italiano."),
        .init(
            id: "whisper-base", title: "Whisper base", purpose: "Riconoscimento vocale", file: "ggml-base.bin", url: whisper("ggml-base.bin"),
            bytes: 147_951_465, sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
            note: "Accettabile in inglese, mediocre in italiano."),
        .init(
            id: "whisper-small-q5_1", title: "Whisper small (compresso)", purpose: "Riconoscimento vocale", file: "ggml-small-q5_1.bin", url: whisper("ggml-small-q5_1.bin"),
            bytes: 190_085_487, sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
            note: "Buon compromesso per italiano e inglese.", recommended: true),
        .init(
            id: "whisper-medium-q5_0", title: "Whisper medium (compresso)", purpose: "Riconoscimento vocale", file: "ggml-medium-q5_0.bin", url: whisper("ggml-medium-q5_0.bin"),
            bytes: 539_212_467, sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
            note: "Più accurato, più lento."),
        .init(
            id: "whisper-large-v3-turbo-q5_0", title: "Whisper large v3 turbo (compresso)", purpose: "Riconoscimento vocale", file: "ggml-large-v3-turbo-q5_0.bin",
            url: whisper("ggml-large-v3-turbo-q5_0.bin"),
            bytes: 574_041_195, sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            note: "Il più accurato, il più pesante."),
    ]

    static var all: [ModelSpec] { speech }
    static let sourceLabel = "huggingface.co/ggerganov/whisper.cpp"
}
