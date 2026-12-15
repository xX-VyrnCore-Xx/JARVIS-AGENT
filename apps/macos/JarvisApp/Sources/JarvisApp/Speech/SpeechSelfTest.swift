import AVFoundation
import Foundation
import JarvisClientKit

/// `JARVIS --speech-selftest`: the voice loop without a microphone or a screen. The system voice speaks a sentence, the audio goes
/// through the same resampler, endpointer and Whisper engine the microphone path uses, and the recognized text must match.
/// A real microphone and the permission prompt are not exercised here.
enum SpeechSelfTest {
    static func run() -> Int32 {
        let failures = FailureList()
        let done = DispatchSemaphore(value: 0)
        func check(_ ok: Bool, _ what: String) { if ok { print("selftest: ok - \(what)") } else { failures.add(what); print("selftest: FAILED - \(what)") } }
        let cases: [(lang: String, text: String)] = [
            ("it", "Jarvis, apri il file delle note e dimmi che ore sono."),
            ("en", "Jarvis, please read the project notes and summarise them."),
        ]
        Task { @MainActor in
            defer { done.signal() }
            let engine: WhisperEngine
            do { engine = try WhisperEngine.locate() } catch { check(false, "engine and model available: \(error)"); return }
            check(true, "engine and model found (\(engine.model.lastPathComponent))")
            for c in cases {
                do {
                    let (buffers, voice) = try await LocalSpeech.render(c.text)
                    let fmt = buffers[0].format
                    let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
                    guard let rs = Resampler(from: fmt, to: target) else { check(false, "\(c.lang): resampler"); continue }
                    // Quiet lead-in and tail, as in a room, then the sentence: the endpointer must end it on its own.
                    var samples = [Float](repeating: 0, count: 8_000)
                    for b in buffers { samples += rs.convert(b) }
                    samples += [Float](repeating: 0, count: 24_000)
                    var ep = Endpointer()
                    var decision = Endpointer.Decision.listening
                    var at = 0
                    for start in stride(from: 0, to: samples.count, by: 1_600) {
                        let slice = samples[start..<min(start + 1_600, samples.count)]
                        var sum: Float = 0
                        for v in slice { sum += v * v }
                        decision = ep.feed(rms: Double((sum / Float(slice.count)).squareRoot()), seconds: Double(slice.count) / 16_000)
                        at = start
                        if decision != .listening { break }
                    }
                    check(decision == .finished, "\(c.lang): the endpointer ends the sentence on its own (at \(Double(at) / 16_000) s)")
                    let t0 = Date()
                    let text = try await engine.transcribe(samples, language: c.lang)
                    let recall = Transcript.wordRecall(expected: c.text, got: text)
                    print("selftest: \(c.lang) voice \(voice.name) -> \"\(text)\" in \(String(format: "%.2f", Date().timeIntervalSince(t0))) s")
                    check(recall >= 0.7, "\(c.lang): recognized text matches (\(Int(recall * 100))% of the words)")
                } catch { check(false, "\(c.lang): \(error)") }
            }
            // Silence must never produce text.
            do { _ = try await engine.transcribe([Float](repeating: 0, count: 32_000), language: "it"); check(false, "silence gives no text") } catch { check(true, "silence gives no text") }
        }
        // The work runs on the main actor, so the main thread must keep servicing its run loop while it waits.
        while done.wait(timeout: .now() + 0.05) == .timedOut { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        for f in failures.all { print("selftest: FAILED \(f)") }
        return failures.all.isEmpty ? 0 : 1
    }
}
