import SwiftUI
import UniformTypeIdentifiers

/// Google connector as the Core reports it. Sign-in happens in the system browser; the app never
/// sees a token. Tools appear only for scopes actually granted and only while CONNECTED.
struct ConnectorsView: View {
    let model: DashboardViewModel
    @State private var importing = false
    @State private var confirmDisconnect = false

    var body: some View {
        GlassPanel(title: "Connettori", symbol: "link") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    if let g = model.google {
                        HStack(spacing: 8) {
                            StatusDot(tone: tone(g.state))
                            Text("Google — \(label(g.state))").font(DS.Typeface.title)
                        }
                        if !g.detail.isEmpty { Text(g.detail).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                        KeyValueRow(key: "Client OAuth importato", value: g.hasClient ? "sì" : "no", tone: g.hasClient ? .ok : .unavailable)
                        KeyValueRow(key: "Operazioni disponibili", value: g.operations.isEmpty ? "nessuna" : g.operations.joined(separator: ", "), tone: g.operations.isEmpty ? .unavailable : .ok)
                        if !g.missing.isEmpty {
                            KeyValueRow(key: "Permessi non concessi", value: g.missing.map { $0.split(separator: "/").last.map(String.init) ?? $0 }.joined(separator: ", "), tone: .warning)
                        }
                        actions(g)
                    } else {
                        Text("Il Core non è raggiungibile.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    if let m = model.connectorMessage { Text(m).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
                    Text(
                        "Prerequisiti a carico tuo: un progetto Google Cloud, il consenso OAuth e un client di tipo «Desktop». JARVIS non crea account e non vede mai password o token: l'accesso avviene nel browser di sistema."
                    )
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json]) { r in
            guard case .success(let url) = r else { return }
            let scoped = url.startAccessingSecurityScopedResource(); defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            guard let data = try? Data(contentsOf: url), data.count <= 8192, let text = String(data: data, encoding: .utf8) else { return }
            Task { await model.importGoogleClient(json: text) }
        }
        .confirmationDialog("Scollegare Google?", isPresented: $confirmDisconnect) {
            Button("Scollega e revoca l'accesso") { Task { await model.disconnectGoogle(forgetClient: false) } }
            Button("Scollega e dimentica anche il client", role: .destructive) { Task { await model.disconnectGoogle(forgetClient: true) } }
        } message: {
            Text("I token vengono eliminati dal Core e l'accesso viene revocato presso Google se raggiungibile.")
        }
    }

    @ViewBuilder private func actions(_ g: ConnectorInfo) -> some View {
        HStack(spacing: DS.Space.s) {
            if g.state == "UNCONFIGURED" || g.state == "DISCONNECTED" || g.state == "REVOKED" || g.state == "REAUTH_REQUIRED" {
                Button("Importa client JSON…") { importing = true }
            }
            if g.hasClient && ["DISCONNECTED", "REVOKED", "REAUTH_REQUIRED", "AUTHORIZING"].contains(g.state) {
                Button(g.state == "AUTHORIZING" ? "Riapri l'accesso" : "Collega con Google") { Task { await model.connectGoogle() } }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
            }
            if g.state == "CONNECTED" || g.state == "DEGRADED" {
                Button("Verifica token") { Task { await model.refreshGoogle() } }
                Button("Scollega…") { confirmDisconnect = true }
            }
        }
    }

    private func tone(_ s: String) -> DS.Tone {
        switch s {
        case "CONNECTED": .ok;
        case "AUTHORIZING": .working;
        case "DEGRADED", "REAUTH_REQUIRED": .warning;
        case "REVOKED": .failure;
        default: .unavailable
        }
    }
    private func label(_ s: String) -> String {
        switch s {
        case "UNCONFIGURED": "non configurato";
        case "AUTHORIZING": "in attesa del browser";
        case "CONNECTED": "connesso"
        case "DEGRADED": "degradato";
        case "REAUTH_REQUIRED": "serve un nuovo accesso";
        case "DISCONNECTED": "scollegato"
        case "REVOKED": "revocato";
        default: s
        }
    }
}
