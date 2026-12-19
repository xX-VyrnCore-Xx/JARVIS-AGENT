import AVFoundation
import Foundation
import Testing

@testable import JarvisClientKit

private let t0 = Date(timeIntervalSince1970: 1_000_000)

@Suite struct ConnectionTests {
    @Test func theWakeWordIsFoundEvenWhenTheRecognizerMisspellsIt() {
        #expect(WakeWord.match("Jarvis, che ore sono?")?.command == "che ore sono")
        #expect(WakeWord.match("ehi Giarvis leggi le mie mail")?.command == "leggi le mie mail")
        #expect(WakeWord.match("Jarvis")?.command == "")
        #expect(WakeWord.match("Garvis apri il calendario")?.command == "apri il calendario")
        #expect(WakeWord.match("che ore sono") == nil)
        #expect(WakeWord.match("tavolo marvin servizio") == nil)
    }

    @Test func xttsConfigNeedsATokenAndARealPort() {
        #expect(XttsConfig.parse(Data(#"{"token":"abc","port":9000}"#.utf8)) == XttsConfig(port: 9000, token: "abc"))
        #expect(XttsConfig.parse(Data(#"{"token":"abc"}"#.utf8))?.port == 8765)
        #expect(XttsConfig.parse(Data(#"{"token":""}"#.utf8)) == nil)
        #expect(XttsConfig.parse(Data(#"{"token":"abc","port":80}"#.utf8)) == nil)
        #expect(XttsConfig.parse(Data("no".utf8)) == nil)
    }

    @Test func speechDefaultsToItalianUnlessTheTextIsClearlyEnglish() {
        #expect(LocalSpeech.language(of: "Ok.") == "it")
        #expect(LocalSpeech.language(of: "Sono le dieci e mezza.") == "it")
        #expect(LocalSpeech.language(of: "The meeting starts at ten and I will bring the report with me.") == "en")
    }

    @Test func longRepliesAreSplitIntoSentencesSoTheFirstOneCanStartAtOnce() {
        let parts = LocalSpeech.sentences("Ciao Mattia. Oggi hai tre mail! Vuoi che le legga?")
        #expect(parts == ["Ciao Mattia.", "Oggi hai tre mail!", "Vuoi che le legga?"])
        #expect(LocalSpeech.sentences("Uno solo") == ["Uno solo"])
    }

    @Test func opensAsConnectingNeverOnline() {
        var m = ConnectionModel()
        m.tick(at: t0)
        #expect(m.state == .connecting)
        #expect(!m.allowsCommands)
    }

    @Test func onlyAConfirmedReadyIsOnlineAndItGoesStaleThenOffline() {
        var m = ConnectionModel(staleAfter: 10, offlineAfter: 30)
        m.confirmed(at: t0)
        #expect(m.state == .online && m.allowsCommands)
        m.tick(at: t0 + 9); #expect(m.state == .online)
        m.tick(at: t0 + 10); #expect(m.state == .stale(since: t0 + 10))
        #expect(!m.allowsCommands)
        m.tick(at: t0 + 31); #expect(m.state == .offline(since: t0 + 30))
        m.confirmed(at: t0 + 40); #expect(m.state == .online)
    }

    @Test func transportFailureIsOfflineImmediately() {
        var m = ConnectionModel()
        m.confirmed(at: t0)
        m.failed(at: t0 + 1)
        #expect(m.state == .offline(since: t0 + 1))
        m.tick(at: t0 + 2)
        #expect(m.state == .offline(since: t0 + 1))
    }

    @Test func everyLinkStateHasAGlyphAndLabelNotJustAColour() {
        for s in [LinkState.connecting, .online, .stale(since: t0), .offline(since: t0)] {
            #expect(!s.status.glyph.isEmpty && !s.status.label.isEmpty)
        }
        #expect(Set(Status.allCases.map(\.glyph)).count == Status.allCases.count)
        #expect(Set(Status.allCases.map { ColorToken.forStatus($0) }).count == Status.allCases.count)
    }
}

@Suite struct ReplicaTests {
    private func turn(_ n: UInt64) -> Turn {
        Turn(id: "t\(n)", seq: n, role: n % 2 == 1 ? "user" : "assistant", content: "c\(n)", status: "final")
    }

    @Test func replaysOverlapsAndShuffledPagesLeaveOneOrderedCopy() {
        var r = ConversationReplica()
        r.merge([turn(3), turn(1), turn(2)])
        r.merge([turn(2), turn(3), turn(4)])
        r.merge([turn(1)])
        #expect(r.turns.map(\.seq) == [1, 2, 3, 4])
        #expect(r.cursor == 4 && !r.hasGap)
    }

    @Test func aMissingPageIsDetectedAsAGap() {
        var r = ConversationReplica()
        r.merge([turn(1), turn(2), turn(5)])
        #expect(r.hasGap)
        r.merge([turn(3), turn(4)])
        #expect(!r.hasGap)
    }

    @Test func aRetriedMessageKeepsItsClientTurnIdSoReconnectCannotDuplicateIt() {
        var r = ConversationReplica()
        let m = r.enqueue("che ore sono?")
        // Connection drops: the outbox still holds the very same id for the retry.
        #expect(r.outbox == [m])
        let again = r.outbox[0]
        #expect(again.clientTurnId == m.clientTurnId)
        r.acknowledged(clientTurnId: again.clientTurnId)
        #expect(r.outbox.isEmpty)
    }

    @Test func eachNewMessageGetsADistinctId() {
        var r = ConversationReplica()
        let a = r.enqueue("a"), b = r.enqueue("a")
        #expect(a.clientTurnId != b.clientTurnId)
    }
}

@Suite struct SectionTests {
    @Test func everySectionIsClassifiedAndUnimplementedOnesSayWhy() {
        for s in Section.allCases {
            switch Capabilities.availability(of: s) {
            case .available: break
            case .unavailable(let reason): #expect(!reason.isEmpty, "\(s)")
            }
        }
        #expect(Capabilities.availability(of: .overview) == .available)
        #expect(Capabilities.availability(of: .conversations) == .available)
        #expect(Capabilities.availability(of: .tasks) != .available)
        #expect(Section.allCases.count == 16)
    }
}

@Suite struct PresenceTests {
    private func inputs(_ edit: (inout PresenceInputs) -> Void) -> PresenceInputs {
        var i = PresenceInputs(); i.link = .online; i.phase = .ready; edit(&i); return i
    }

    @Test func anUnreachableCoreIsAlwaysOfflineWhateverElseIsClaimed() {
        var i = inputs {
            $0.micCapturing = true; $0.workloadActive = true; $0.speechPlaying = true
        }
        i.link = .offline(since: t0)
        #expect(Presence.derive(i) == .offline)
        i.link = .connecting
        #expect(Presence.derive(i) == .offline)
    }

    @Test func idleCoreIsStandbyNeverThinking() {
        #expect(Presence.derive(inputs { _ in }) == .standby)
    }

    @Test func eachRealSignalMapsToItsState() {
        #expect(Presence.derive(inputs { $0.workloadActive = true }) == .executing)
        #expect(Presence.derive(inputs { $0.modelRequestInFlight = true }) == .thinking)
        #expect(Presence.derive(inputs { $0.micCapturing = true }) == .listening)
        #expect(Presence.derive(inputs { $0.speechPlaying = true }) == .speaking)
        #expect(Presence.derive(inputs { $0.awaitingApproval = true }) == .awaitingApproval)
        #expect(Presence.derive(inputs { $0.anyDependencyFailed = true }) == .error)
    }

    @Test func failuresOutrankActivityAndApprovalOutranksSpeech() {
        #expect(
            Presence.derive(
                inputs {
                    $0.anyDependencyFailed = true; $0.workloadActive = true
                }) == .error)
        #expect(
            Presence.derive(
                inputs {
                    $0.awaitingApproval = true; $0.speechPlaying = true
                }) == .awaitingApproval)
    }

    @Test func styleBlendingConvergesWithoutOvershoot() {
        var s = VisualStyle.of(.offline)
        let target = VisualStyle.of(.thinking)
        for _ in 0..<600 { s = s.approaching(target, dt: 1.0 / 60) }
        #expect(abs(s.rotation - target.rotation) < 0.001 && abs(s.brightness - target.brightness) < 0.001)
        var mid = VisualStyle.of(.offline)
        mid = mid.approaching(target, dt: 0.1)
        #expect(mid.rotation > VisualStyle.of(.offline).rotation && mid.rotation < target.rotation)
    }

    @Test func offlineIsDimmerAndSlowerThanEveryLiveState() {
        let off = VisualStyle.of(.offline)
        for s in CoreVisualState.allCases where s != .offline {
            #expect(off.brightness < VisualStyle.of(s).brightness && off.rotation < VisualStyle.of(s).rotation)
        }
    }

    @Test func particleBudgetShrinksUnderPowerPressureAndReduceMotion() {
        let full = ParticleBudget.count(base: 8000, share: 1, pixels: 4_000_000, lowPower: false, thermalPressure: false, reduceMotion: false)
        #expect(full == 8000)
        #expect(ParticleBudget.count(base: 8000, share: 1, pixels: 4_000_000, lowPower: true, thermalPressure: false, reduceMotion: false) < full)
        #expect(ParticleBudget.count(base: 8000, share: 1, pixels: 4_000_000, lowPower: false, thermalPressure: false, reduceMotion: true) < full)
        #expect(ParticleBudget.count(base: 8000, share: 0, pixels: 100, lowPower: true, thermalPressure: true, reduceMotion: true) >= 64)
    }
}

@Suite struct PresenceStatesTests {
    private func inputs(_ edit: (inout PresenceInputs) -> Void) -> PresenceInputs {
        var i = PresenceInputs(); i.link = .online; i.phase = .ready; edit(&i); return i
    }

    @Test func securityAlertAndSuspensionAreDerivedAndOutrankDecoration() {
        #expect(
            Presence.derive(
                inputs {
                    $0.securityAlert = true; $0.speechPlaying = true; $0.awaitingApproval = true
                }) == .securityAlert)
        #expect(
            Presence.derive(
                inputs {
                    $0.phase = .suspended; $0.workloadActive = true
                }) == .suspended)
        #expect(
            Presence.derive(
                inputs {
                    $0.anyDependencyFailed = true; $0.phase = .suspended
                }) == .error)
        var i = inputs { $0.securityAlert = true }
        i.link = .offline(since: t0)
        #expect(Presence.derive(i) == .offline, "a disconnected Core never looks alerted or online")
    }

    @Test func degradedShowsOnlyWhenNothingMoreImportantIsHappening() {
        #expect(Presence.derive(inputs { $0.anyDependencyDegraded = true }) == .degraded)
        #expect(Presence.derive(inputs { $0.phase = .safeMode }) == .degraded)
        #expect(
            Presence.derive(
                inputs {
                    $0.anyDependencyDegraded = true; $0.workloadActive = true
                }) == .executing)
    }

    @Test func everyStateHasADistinctStyleAndAlertsAreVisiblyLouder() {
        let styles = CoreVisualState.allCases.map { VisualStyle.of($0) }
        #expect(Set(styles.map { "\($0.rotation)-\($0.pulseRate)-\($0.alert)-\($0.amber)" }).count == CoreVisualState.allCases.count)
        #expect(VisualStyle.of(.securityAlert).pulseRate > VisualStyle.of(.speaking).pulseRate)
        #expect(VisualStyle.of(.securityAlert).alert == 1 && VisualStyle.of(.standby).alert == 0)
    }
}

@Suite struct PlaybackGateTests {
    private func chunk(_ g: Int, rms: Double = 0.4) -> PlaybackGate.Chunk { .init(generation: g, samples: 480, rms: rms) }

    @Test func mutedPlaybackNeverShowsSpeakingOrAmplitude() {
        var g = PlaybackGate()
        g.enqueue(chunk(0)); g.enqueue(chunk(0))
        g.setMuted(true)
        let none = g.playNext()
        #expect(none == nil && !g.speaking && g.amplitude == 0 && g.playedSamples == 0)
        #expect(g.queue.count == 2, "muted output consumes nothing")
        g.setMuted(false)
        let some = g.playNext()
        #expect(some != nil && g.speaking && g.amplitude == 0.4)
    }

    @Test func amplitudeComesOnlyFromPlayedChunksAndSilenceEndsSpeaking() {
        var g = PlaybackGate()
        #expect(!g.speaking && g.amplitude == 0)
        g.enqueue(chunk(0, rms: 0.9))
        #expect(!g.speaking, "queued is not speaking")
        _ = g.playNext()
        #expect(g.speaking && g.amplitude == 0.9)
        let dry = g.playNext()
        #expect(dry == nil && !g.speaking && g.amplitude == 0, "queue ran dry")
    }

    @Test func bargeInDropsQueuedAudioRefusesStaleChunksAndReportsTheHeardBoundary() {
        var g = PlaybackGate()
        for _ in 0..<5 { g.enqueue(chunk(0)) }
        _ = g.playNext(); _ = g.playNext()
        let heard = g.bargeIn()
        #expect(heard == 960 && g.queue.isEmpty && !g.speaking && g.amplitude == 0)
        let late = g.enqueue(chunk(0))
        #expect(!late, "a late chunk of the cancelled response is refused")
        let nothing = g.playNext()
        #expect(g.refused == 1 && nothing == nil)
        let fresh = g.enqueue(chunk(1))
        let played = g.playNext()
        #expect(fresh && played != nil, "the new response plays")
        let again = g.bargeIn()
        #expect(again == 480, "the boundary restarts with each generation")
    }
}

@Suite struct FramePacerTests {
    @Test func slowFramesStepTheTierDownAndSustainedSpeedRecoversSlowly() {
        var p = FramePacer(targetFPS: 60)
        for _ in 0..<8 { p.record(frameMs: 30, ceiling: .full) }
        #expect(p.tier == .standard)
        for _ in 0..<16 { p.record(frameMs: 30, ceiling: .full) }
        #expect(p.tier == .minimal)
        for _ in 0..<100 { p.record(frameMs: 8, ceiling: .full) }
        #expect(p.tier == .minimal, "recovery is deliberately slow")
        for _ in 0..<300 { p.record(frameMs: 8, ceiling: .full) }
        #expect(p.tier == .reduced)
        #expect(p.slowFrames == 24 && p.worstMs == 30)
    }

    @Test func theEnvironmentCapsTheTierWhateverTheSpeed() {
        #expect(FramePacer.ceiling(reduceMotion: true, lowPower: false, thermalPressure: false, gpuAvailable: true) == .reduced)
        #expect(FramePacer.ceiling(reduceMotion: false, lowPower: true, thermalPressure: false, gpuAvailable: true) == .standard)
        #expect(FramePacer.ceiling(reduceMotion: false, lowPower: false, thermalPressure: true, gpuAvailable: true) == .standard)
        #expect(FramePacer.ceiling(reduceMotion: true, lowPower: false, thermalPressure: false, gpuAvailable: false) == .minimal, "no GPU: a flat fallback")
        var p = FramePacer()
        for _ in 0..<5 { p.record(frameMs: 5, ceiling: .reduced) }
        #expect(p.tier == .reduced)
    }

    @Test func p95IsReportedOnlyOnEnoughSamples() {
        var p = FramePacer()
        for _ in 0..<19 { p.record(frameMs: 10, ceiling: .full) }
        #expect(p.p95Ms == nil)
        for i in 0..<81 { p.record(frameMs: i < 76 ? 10 : 40, ceiling: .full) }
        #expect(p.p95Ms == 40)
    }
}

@Suite struct LocalSpeechTests {
    @Test func languageIsDetectedFromTheText() {
        #expect(LocalSpeech.language(of: "Ciao, ho trovato tre file nella cartella.") == "it")
        #expect(LocalSpeech.language(of: "Hello, I found three files in the folder.") == "en")
    }

    @Test func deliveredBoundaryIsProportionalAndBounded() {
        #expect(LocalSpeech.deliveredChars(text: "abcdefghij", playedSamples: 500, totalSamples: 1000) == 5)
        #expect(LocalSpeech.deliveredChars(text: "abcdefghij", playedSamples: 5000, totalSamples: 1000) == 10)
        #expect(LocalSpeech.deliveredChars(text: "abcdefghij", playedSamples: 0, totalSamples: 0) == 0)
    }

    @MainActor @Test(.timeLimit(.minutes(1))) func theSystemVoiceProducesRealNonSilentAudioWithoutPlayingIt() async throws {
        guard LocalSpeech.voice(language: "it") != nil else { return }
        let (buffers, voice) = try await LocalSpeech.render("Ciao, sono JARVIS.")
        #expect(voice.language.hasPrefix("it"))
        #expect(buffers.reduce(0) { $0 + Int($1.frameLength) } > 4000)
        #expect(buffers.contains { LocalSpeech.rms($0) > 0.001 })
    }

    @MainActor @Test(.timeLimit(.minutes(1))) func emptyTextIsRefusedNotSynthesizedAsSilence() async {
        await #expect(throws: LocalSpeech.Failure.emptyText) { _ = try await LocalSpeech.render("   ") }
    }
}

@Suite("Endpointing and transcripts")
struct EndpointerTests {
    private func run(_ levels: [Double], slice: Double = 0.1) -> Endpointer.Decision {
        var e = Endpointer()
        var last = Endpointer.Decision.listening
        for l in levels {
            last = e.feed(rms: l, seconds: slice)
            if last != .listening { break }
        }
        return last
    }

    @Test func aSentenceEndsAfterTheTrailingSilence() {
        let speech = [Double](repeating: 0.2, count: 20), quiet = [Double](repeating: 0.001, count: 8)
        #expect(run([0.001, 0.001, 0.001] + speech + quiet.prefix(5)) == .listening)
        #expect(run([0.001, 0.001, 0.001] + speech + quiet + quiet) == .finished)
    }

    @Test func silenceAloneGivesUpAndNeverTranscribes() {
        #expect(run([Double](repeating: 0.001, count: 100)) == .gaveUp)
    }

    @Test func steadyNoiseIsNotTakenForSpeech() {
        // A fan at 0.03 is above the fixed threshold but is the room's floor: it must not count as speech.
        #expect(run([Double](repeating: 0.03, count: 100)) == .gaveUp)
    }

    @Test func aNeverEndingUtteranceIsCutAtTheLimit() {
        #expect(run([0.001, 0.001, 0.001] + [Double](repeating: 0.3, count: 400)) == .tooLong)
    }

    @Test func pausesInsideASentenceDoNotEndIt() {
        let burst = [Double](repeating: 0.2, count: 10), pause = [Double](repeating: 0.001, count: 6)
        #expect(run([0.001, 0.001, 0.001] + burst + pause + burst + pause + burst) == .listening)
    }

    @Test func noiseTokensAreNotSpeech() {
        #expect(Transcript.clean(" [BLANK_AUDIO] ") == nil)
        #expect(Transcript.clean("(musica)") == nil)
        #expect(Transcript.clean(" [MUSIC]  Apri   le note. ") == "Apri le note.")
        #expect(Transcript.wordRecall(expected: "Apri il file delle note", got: "apri il file, delle NOTE!") == 1)
        #expect(Transcript.wordRecall(expected: "uno due tre quattro", got: "uno due") == 0.5)
    }
}

@Suite("English voice choice")
struct EnglishVoiceTests {
    @Test func aBritishMaleSystemVoiceIsPreferredWhenInstalled() {
        let all = AVSpeechSynthesisVoice.speechVoices()
        let preferred = LocalSpeech.preferredEnglish
        func isPreferred(_ v: AVSpeechSynthesisVoice) -> Bool { v.language == "en-GB" && preferred.contains(where: { v.name.hasPrefix($0) }) }
        guard all.contains(where: isPreferred) else { return }
        let chosen = LocalSpeech.voice(language: "en")
        #expect(chosen.map(isPreferred) == true)
    }
}
