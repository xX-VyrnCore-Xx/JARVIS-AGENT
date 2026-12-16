import SwiftUI

/// What the Core actually counted. No estimate is shown as a measurement: a figure the Core does not report is absent.
struct AnalyticsView: View {
    let model: DashboardViewModel

    var body: some View {
        GlassPanel(title: "AI Analytics", symbol: "chart.xyaxis.line") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    if let o = model.overview {
                        Text("Modello").font(DS.Typeface.title)
                        KeyValueRow(key: "Provider", value: o.configured ? "\(o.provider) · \(o.modelID)" : "non configurato", tone: o.configured ? .ok : .unavailable)
                        KeyValueRow(key: "Richieste totali", value: "\(o.requestsTotal)")
                        KeyValueRow(key: "Ultimo minuto", value: "\(o.requestsLastMinute)")
                        KeyValueRow(key: "In corso", value: "\(o.inFlight)")
                        KeyValueRow(key: "Approvazioni in attesa", value: "\(o.pendingApprovals)")
                        if let b = o.databaseBytes { KeyValueRow(key: "Database", value: ByteCountFormatter.string(fromByteCount: Int64(b), countStyle: .file)) }
                    } else {
                        Text("Il Core non ha ancora risposto.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    if let c = model.core {
                        let counters = c.counters.sorted { $0.key < $1.key }
                        Text("Contatori del Core").font(DS.Typeface.title)
                        if counters.isEmpty { Text("Nessun evento contato dall'avvio.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
                        ForEach(counters, id: \.key) { KeyValueRow(key: $0.key, value: "\($0.value)") }
                    }
                    Text("Costi, token e confronti fra modelli non sono ancora registrati dal Core: non li mostro per non inventarli.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
    }
}
