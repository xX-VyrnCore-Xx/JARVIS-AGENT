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
                    evaluationSection
                    Text("Costi, token e confronti fra modelli non sono ancora registrati dal Core: non li mostro per non inventarli.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadEvaluation() }
    }

    private static func pct(_ v: Double?) -> String { v.map { String(format: "%.0f%%", $0 * 100) } ?? "—" }

    @ViewBuilder private var evaluationSection: some View {
        Text("Valutazione dataset").font(DS.Typeface.title)
        if let e = model.evaluation, e.available {
            KeyValueRow(key: "Dataset", value: "\(e.datasetName) \(e.datasetVersion)")
            KeyValueRow(key: "Hash contenuto", value: String(e.contentHash.prefix(12)))
            KeyValueRow(key: "Valutazioni registrate", value: "\(e.evaluationsRecorded)")
            ForEach(e.regressions, id: \.self) { KeyValueRow(key: "Regressione", value: $0, tone: .warning) }
            if e.regressions.isEmpty { KeyValueRow(key: "Regressioni", value: "nessuna") }
            Text("Dominio · base · regole · addestrato (tetto) · test").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            ForEach(e.domains) { d in
                if d.status == "NO_ENGINE" {
                    KeyValueRow(key: d.domain, value: "nessun motore")
                } else {
                    KeyValueRow(key: d.domain, value: "\(Self.pct(d.baseline)) · \(Self.pct(d.rules)) · \(Self.pct(d.trained)) (\(Self.pct(d.trainedCeiling))) · \(Self.pct(d.testRules))")
                }
                ForEach(d.errors.prefix(3), id: \.self) { Text($0).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            }
            Text(e.fineTuning).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        } else {
            Text(model.evaluation?.reason ?? "Il Core non ha riportato valutazioni.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        }
    }
}
