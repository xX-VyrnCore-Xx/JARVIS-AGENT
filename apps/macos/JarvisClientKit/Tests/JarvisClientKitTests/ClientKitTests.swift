import Foundation
import Testing
@testable import JarvisClientKit

private let t0 = Date(timeIntervalSince1970: 1_000_000)

@Suite struct ConnectionTests {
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
        #expect(Capabilities.availability(of: .conversations) == .available)
        #expect(Capabilities.availability(of: .goals) != .available)
        #expect(Section.allCases.count == 16)
    }
}
