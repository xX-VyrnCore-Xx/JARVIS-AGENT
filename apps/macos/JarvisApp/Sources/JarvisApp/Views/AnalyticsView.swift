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
                    DomainBars(domain: d)
                }
                ForEach(d.errors.prefix(3), id: \.self) { Text($0).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            }
            Text(e.fineTuning).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        } else {
            Text(model.evaluation?.reason ?? "Il Core non ha riportato valutazioni.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        }
    }
}

/// One thin bar per figure the Core reported (baseline, rules, test). A missing figure draws no bar and reads "—": it is never drawn as 0 %.
private struct DomainBars: View {
    let domain: EvaluationDomainRow

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(domain.domain).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            bar("base", domain.baseline, DS.Palette.neutral)
            bar("regole (validazione)", domain.rules, DS.Palette.cyan)
            bar("test", domain.testRules, DS.Palette.gold)
        }
        .accessibilityElement(children: .combine)
    }

    private func bar(_ label: String, _ value: Double?, _ colour: Color) -> some View {
        HStack(spacing: DS.Space.s) {
            Text(label).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).frame(width: 130, alignment: .leading)
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 3).fill(DS.Palette.elevated)
                    if let v = value {
                        RoundedRectangle(cornerRadius: 3).fill(colour).frame(width: max(0, min(1, v)) * g.size.width)
                    }
                }
            }
            .frame(height: 6)
            Text(value.map { String(format: "%.0f%%", $0 * 100) } ?? "—").font(DS.Typeface.metric).foregroundStyle(DS.Palette.textPrimary).frame(width: 44, alignment: .trailing)
        }
    }
}
