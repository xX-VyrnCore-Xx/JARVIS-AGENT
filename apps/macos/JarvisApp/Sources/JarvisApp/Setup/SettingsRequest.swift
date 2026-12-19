import Foundation

/// A setting that a paired device (the Windows client) asked this Mac to change (ADR-048). The Core only leaves the request in the inbox;
/// nothing happens until the owner approves it here. The token, when present, is never shown.
struct SettingsRequest: Identifiable, Equatable, Sendable {
    let id: String
    let kind: String
    let workspace: String
    let token: String
    let telegramIDs: String
    let githubUser: String
    let enabled: Bool

    /// Reads one request file; nil unless it is well formed (the host never trusts the file beyond what it checks again when applying).
    static func parse(_ data: Data) -> SettingsRequest? {
        guard let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let id = o["id"] as? String, UUID(uuidString: id) != nil,
            let kind = o["kind"] as? String, ["workspace", "telegram", "github", "weather"].contains(kind)
        else { return nil }
        func s(_ k: String) -> String { (o[k] as? String) ?? "" }
        return SettingsRequest(
            id: id, kind: kind, workspace: s("workspace"), token: s("token"), telegramIDs: s("telegram_ids"), githubUser: s("github_user"),
            enabled: (o["enabled"] as? Bool) ?? false)
    }

    /// What the owner is asked to approve, in words (never the token).
    var summary: String {
        switch kind {
        case "workspace": return "Impostare la cartella di lavoro su «\(workspace)»"
        case "telegram":
            return enabled
                ? "Attivare il bot Telegram per gli ID \(telegramIDs)" + (token.isEmpty ? "" : " con un nuovo token")
                : "Mettere in pausa il bot Telegram"
        case "github":
            return enabled
                ? "Collegare GitHub per l'account «\(githubUser)»" + (token.isEmpty ? "" : " con un nuovo token")
                : "Scollegare GitHub (il token resta salvato)"
        default: return enabled ? "Attivare il meteo (Open-Meteo)" : "Disattivare il meteo"
        }
    }
}
