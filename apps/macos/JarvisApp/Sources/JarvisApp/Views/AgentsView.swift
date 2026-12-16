import SwiftUI

/// The sub-agents the Core proposed. Nothing runs until the owner approves the exact manifest shown here: the approval
/// names its digest, so a manifest changed after this screen was drawn is refused by the Core.
struct AgentsView: View {
    let model: DashboardViewModel
    @State private var revoking: AgentRow?

    var body: some View {
        GlassPanel(title: "Agenti", symbol: "person.2.wave.2") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    Text("Il coordinatore assegna ogni passo di un piano all'agente con meno permessi che può eseguirlo. Ogni agente resta fermo finché non approvi il suo manifest.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    if let n = model.agentNote { Text(n).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                    if model.agentRows.isEmpty, model.agentNote == nil {
                        Text("Nessun agente registrato: il Core li propone all'avvio.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    ForEach(model.agentRows) { a in card(a) }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadAgents() }
        .confirmationDialog("Revocare l'agente?", isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } })) {
            Button("Revoca e ferma le esecuzioni in corso", role: .destructive) {
                if let a = revoking { Task { await model.decide(agent: a, decision: "revoke") } }
            }
        } message: {
            Text("L'agente non potrà più essere usato; un'altra versione dovrà essere approvata di nuovo.")
        }
    }

    private func card(_ a: AgentRow) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                StatusDot(tone: tone(a.state))
                Text("\(a.agent) · v\(a.version)").font(DS.Typeface.title)
                Text(label(a.state)).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                Spacer()
                if a.state == "PROPOSED" {
                    Button("Rifiuta") { Task { await model.decide(agent: a, decision: "reject") } }
                    Button("Approva") { Task { await model.decide(agent: a, decision: "approve") } }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
                } else if a.state == "APPROVED" {
                    Button("Revoca…") { revoking = a }
                }
            }
            Text(a.purpose).font(DS.Typeface.body)
            KeyValueRow(key: "Strumenti", value: a.tools.isEmpty ? "nessuno" : a.tools.joined(separator: ", "))
            KeyValueRow(key: "Dati", value: a.scopes.isEmpty ? "nessuno" : a.scopes.joined(separator: ", "))
            KeyValueRow(key: "Modello", value: modelLabel(a.model))
            KeyValueRow(key: "Limiti", value: "\(a.maxToolCalls) chiamate · \(a.maxSeconds / 60) min")
            KeyValueRow(key: "Risponde a", value: a.supervisor == "owner" ? "te" : a.supervisor)
            Text("impronta \(a.digest.prefix(16))…").font(DS.Typeface.metric).foregroundStyle(DS.Palette.textSecondary)
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private func tone(_ s: String) -> DS.Tone {
        switch s {
        case "APPROVED": .ok
        case "PROPOSED": .working
        case "REVOKED": .failure
        default: .unavailable
        }
    }
    private func label(_ s: String) -> String {
        switch s {
        case "APPROVED": "approvato"
        case "PROPOSED": "in attesa di approvazione"
        case "REJECTED": "rifiutato"
        case "REVOKED": "revocato"
        default: s
        }
    }
    private func modelLabel(_ m: String) -> String {
        switch m {
        case "deterministic": "nessun modello (regole fisse)"
        case "local": "solo locale"
        case "remote_ok": "anche remoto"
        default: m
        }
    }
}
