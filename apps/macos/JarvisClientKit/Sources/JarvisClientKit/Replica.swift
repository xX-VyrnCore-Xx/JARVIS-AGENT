import Foundation

public struct Turn: Sendable, Equatable, Identifiable {
    public let id: String
    public let seq: UInt64
    public let role: String
    public let content: String
    public let status: String
    public init(id: String, seq: UInt64, role: String, content: String, status: String) {
        self.id = id; self.seq = seq; self.role = role; self.content = content; self.status = status
    }
}

/// A message the user typed that the Core has not yet acknowledged. Its `clientTurnId` is created
/// once and reused for every retry, so a reconnect can never create a second user turn.
public struct PendingMessage: Sendable, Equatable, Identifiable {
    public let clientTurnId: String
    public let text: String
    public var id: String { clientTurnId }
}

/// Local, read-only copy of one conversation (offline cache) plus the outbox of unsent messages.
public struct ConversationReplica: Sendable {
    public private(set) var turns: [Turn] = []
    public private(set) var outbox: [PendingMessage] = []
    public var cursor: UInt64 { turns.last?.seq ?? 0 }

    public init() {}

    /// Queues a message and returns it; the id is stable across retries.
    public mutating func enqueue(_ text: String, makeId: () -> String = { UUID().uuidString }) -> PendingMessage {
        let m = PendingMessage(clientTurnId: makeId(), text: text)
        outbox.append(m)
        return m
    }

    /// Merges turns from `List`/`Ask`. Idempotent: replays, overlaps and out-of-order pages leave
    /// exactly one copy of each `seq`, ordered.
    public mutating func merge(_ incoming: [Turn]) {
        var bySeq = Dictionary(uniqueKeysWithValues: turns.map { ($0.seq, $0) })
        for t in incoming { bySeq[t.seq] = t }
        turns = bySeq.values.sorted { $0.seq < $1.seq }
    }

    /// The Core acknowledged this message (it holds the user turn).
    public mutating func acknowledged(clientTurnId: String) {
        outbox.removeAll { $0.clientTurnId == clientTurnId }
    }

    /// True when turns are missing between the cached ones (a gap needs a resync from `cursor`).
    public var hasGap: Bool {
        guard let first = turns.first else { return false }
        return first.seq != 1 || turns.enumerated().contains { $0.element.seq != UInt64($0.offset) + 1 }
    }
}
