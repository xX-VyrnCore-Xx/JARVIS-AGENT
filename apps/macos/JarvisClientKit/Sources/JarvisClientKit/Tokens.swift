import Foundation

/// Semantic status. Colour is never the only carrier: every status has a glyph and a label (REQ-DS-004).
public enum Status: String, Sendable, CaseIterable {
    case ok, working, warning, failure, unavailable

    public var glyph: String {
        switch self {
        case .ok: return "checkmark.circle"
        case .working: return "arrow.triangle.2.circlepath"
        case .warning: return "exclamationmark.triangle"
        case .failure: return "xmark.octagon"
        case .unavailable: return "minus.circle"
        }
    }
    public var label: String {
        switch self {
        case .ok: return "OK"
        case .working: return "In progress"
        case .warning: return "Attention"
        case .failure: return "Failed"
        case .unavailable: return "Unavailable"
        }
    }
}

/// Token names only; the values live in the app's asset catalog so a change propagates to every
/// component without a hardcoded colour (REQ-DS-001).
public enum ColorToken: String, Sendable, CaseIterable {
    case textPrimary = "text.primary", textSecondary = "text.secondary"
    case surfaceBase = "surface.base", surfaceRaised = "surface.raised"
    case accent, focus
    case statusOk = "status.ok", statusWorking = "status.working", statusWarning = "status.warning"
    case statusFailure = "status.failure", statusUnavailable = "status.unavailable"

    public static func forStatus(_ s: Status) -> ColorToken {
        switch s {
        case .ok: return .statusOk
        case .working: return .statusWorking
        case .warning: return .statusWarning
        case .failure: return .statusFailure
        case .unavailable: return .statusUnavailable
        }
    }
}

public extension LinkState {
    var status: Status {
        switch self {
        case .connecting: return .working
        case .online: return .ok
        case .stale: return .warning
        case .offline: return .failure
        }
    }
}
