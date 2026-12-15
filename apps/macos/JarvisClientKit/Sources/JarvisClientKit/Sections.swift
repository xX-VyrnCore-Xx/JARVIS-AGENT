import Foundation

/// Navigation sections of the Experience Architecture (REQ-UX-002).
public enum Section: String, CaseIterable, Sendable {
    case overview, conversations, workspace, agents, tasks, goals, automations, memory
    case knowledge, tools, integrations, intelligence, devices, security, system, settings
}

public enum Availability: Sendable, Equatable {
    case available
    case unavailable(reason: String)
}

/// Single source of truth for what is actually implemented in this client build. A section not
/// listed here renders as visibly unavailable with its reason, never with placeholder data.
public enum Capabilities {
    public static func availability(of s: Section) -> Availability {
        switch s {
        case .overview: return .available
        case .conversations: return .unavailable(reason: "Il ledger delle conversazioni esiste nel Core; la vista di chat nativa arriva con il client di conversazione.")
        case .system: return .available
        case .tasks: return .unavailable(reason: "Task and run views arrive with the task protocol (M04).")
        case .memory, .knowledge: return .unavailable(reason: "Memory and knowledge arrive in M05.")
        default: return .unavailable(reason: "Not implemented in this release.")
        }
    }
}
