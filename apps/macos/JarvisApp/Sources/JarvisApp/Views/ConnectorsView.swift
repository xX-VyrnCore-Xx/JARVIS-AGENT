import SwiftUI
import UniformTypeIdentifiers

/// Google connector as the Core reports it. Sign-in happens in the system browser; the app never
/// sees a token. Tools appear only for scopes actually granted and only while CONNECTED.
struct ConnectorsView: View {
    let model: DashboardViewModel
    @State private var importing = false
    @State private var dropping = false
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
                        if g.state == "CONNECTED" { tryItOut(g) }
                    } else {
                        Text("Il Core non è raggiungibile.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    if let m = model.connectorMessage { Text(m).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
                    Text(
                        "Trascina qui il file JSON del client OAuth «Desktop» (o sceglilo): JARVIS lo conserva cifrato e apre subito l'accesso Google nel browser di sistema. Servono un progetto Google Cloud con le API Gmail e Calendar abilitate e il tuo account tra gli utenti di test. JARVIS non vede mai password o token."
                    )
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json]) { r in
            guard case .success(let url) = r else { return }
            Task { await model.importGoogleClient(file: url) }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first else { return false }
            Task { await model.importGoogleClient(file: url) }
            return true
        } isTargeted: {
            dropping = $0
        }
        .overlay {
            if dropping {
                RoundedRectangle(cornerRadius: DS.Radius.panel).stroke(DS.Palette.cyan, style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
                    .background(DS.Palette.cyan.opacity(0.08)).allowsHitTesting(false)
            }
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
                Button("Scegli il file JSON…") { importing = true }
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

    /// Lets the owner see, right here, that mail and calendar really arrive. Nothing is stored by the app.
    @ViewBuilder private func tryItOut(_ g: ConnectorInfo) -> some View {
        Divider().overlay(DS.Palette.textSecondary.opacity(0.3))
        Text("Prova").font(DS.Typeface.title)
        Text("Legge solo l'intestazione delle ultime email e i prossimi eventi; il Core usa il token, l'app non lo vede.")
            .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        probe(g, op: "gmail.messages.list", title: "Ultime email", symbol: "envelope", empty: "Nessuna email nella posta in arrivo.")
        probe(g, op: "calendar.events.list", title: "Prossimi eventi", symbol: "calendar", empty: "Nessun evento in programma.")
    }

    @ViewBuilder private func probe(_ g: ConnectorInfo, op: String, title: String, symbol: String, empty: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if g.operations.contains(op) {
                HStack {
                    Button {
                        Task { await model.readGoogle(op) }
                    } label: {
                        Label(title, systemImage: symbol)
                    }
                    .disabled(model.googleReading != nil)
                    if model.googleReading == op { ProgressView().controlSize(.small) }
                }
                if let e = model.googleReadError[op] { Text(e).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                if let items = model.googleResults[op] {
                    if items.isEmpty { Text(empty).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
                    ForEach(items) { i in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(i.title).font(DS.Typeface.body).foregroundStyle(DS.Palette.textPrimary)
                            Text([i.subtitle, i.when].filter { !$0.isEmpty }.joined(separator: " · ")).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                            if !i.detail.isEmpty { Text(i.detail).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).lineLimit(2) }
                        }
                    }
                }
            } else {
                KeyValueRow(key: title, value: "permesso non concesso: scollega e ricollega l'account", tone: .unavailable)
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
