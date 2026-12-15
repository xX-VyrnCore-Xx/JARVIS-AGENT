import Foundation

/// What the user is told about the Core link. "online" is only ever produced from a confirmed
/// `Ready` answer that is still fresh; a socket that merely opened proves nothing (REQ-UX-004).
public enum LinkState: Sendable, Equatable {
    case connecting
    case online
    case stale(since: Date)
    case offline(since: Date)
}

/// Pure state machine for the Core link; time is injected so it is deterministic under test.
public struct ConnectionModel: Sendable {
    public private(set) var state: LinkState = .connecting
    public let staleAfter: TimeInterval
    public let offlineAfter: TimeInterval
    private var lastConfirmed: Date?

    public init(staleAfter: TimeInterval = 10, offlineAfter: TimeInterval = 30) {
        precondition(staleAfter > 0 && offlineAfter > staleAfter)
        self.staleAfter = staleAfter
        self.offlineAfter = offlineAfter
    }

    /// The Core answered `Ready{ready: true}` or delivered any event.
    public mutating func confirmed(at now: Date) {
        lastConfirmed = now
        state = .online
    }

    /// The transport failed or the Core said it is not ready.
    public mutating func failed(at now: Date) {
        if case .offline = state { return }
        state = .offline(since: now)
    }

    /// Re-evaluates freshness; call on a timer and before rendering.
    public mutating func tick(at now: Date) {
        guard let last = lastConfirmed else { return }
        if case .offline = state { return }
        let age = now.timeIntervalSince(last)
        if age >= offlineAfter {
            state = .offline(since: last.addingTimeInterval(offlineAfter))
        } else if age >= staleAfter {
            if case .stale = state { return }
            state = .stale(since: last.addingTimeInterval(staleAfter))
        }
    }

    /// Whether the UI may enable actions that change state. Offline and stale views are read-only.
    public var allowsCommands: Bool { state == .online }
}
