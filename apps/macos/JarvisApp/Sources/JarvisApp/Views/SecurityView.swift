import SwiftUI

/// What the owner needs to trust the machine: the audit chain re-verified by the Core on every visit, open incidents, the
/// devices bound to the Core and the state of autonomy.
struct SecurityView: View {
    let model: DashboardViewModel
    @State private var revoking: DeviceRow?

    var body: some View {
        GlassPanel(title: "Sicurezza e dispositivi", symbol: "lock.shield") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    if let n = model.panelNote { Text(n).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                    audit
                    Text("Incidenti aperti").font(DS.Typeface.title)
                    if model.incidentRows.isEmpty { Text("Nessun incidente aperto.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary) }
                    ForEach(model.incidentRows) { i in KeyValueRow(key: i.severity, value: i.state, tone: .warning) }
                    Text("Dispositivi").font(DS.Typeface.title).padding(.top, DS.Space.s)
                    Text("Questo Mac parla con il Core tramite il socket locale e non compare qui. Qui vedi gli altri dispositivi abbinati.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    if model.deviceRows.isEmpty { Text("Nessun altro dispositivo abbinato.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary) }
                    ForEach(model.deviceRows) { d in device(d) }
                    if let a = model.autonomyInfo {
                        Text("Autonomia").font(DS.Typeface.title).padding(.top, DS.Space.s)
                        KeyValueRow(key: "Stato", value: a.suspended ? "sospesa" : "attiva", tone: a.suspended ? .failure : .ok)
                        KeyValueRow(key: "Limite giornaliero", value: "\(a.maxPerDay) avvii")
                        KeyValueRow(key: "Durata massima di un avvio", value: "\(a.maxSeconds / 60) min")
                    }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 820, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadSecurity() }
        .confirmationDialog("Revocare il dispositivo?", isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } })) {
            Button("Revoca", role: .destructive) { if let d = revoking { Task { await model.revoke(device: d) } } }
        } message: {
            Text("Non potrà più parlare con il Core finché non lo abbini di nuovo.")
        }
    }

    private var audit: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let a = model.auditInfo {
                HStack(spacing: 8) {
                    StatusDot(tone: a.intact ? .ok : .failure)
                    Text(a.intact ? "Registro di audit integro" : "Registro di audit ALTERATO").font(DS.Typeface.title)
                }
                Text(
                    a.intact
                        ? "Il Core ha rifatto il calcolo di tutta la catena di hash: \(a.records) record, nessuna modifica."
                        : "Il Core ha trovato: \(a.problem). Non fidarti dei dati e contatta chi gestisce questo Mac."
                )
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                ForEach(a.tail.prefix(12)) { l in
                    HStack {
                        Text(Date(timeIntervalSince1970: TimeInterval(l.at)).formatted(date: .omitted, time: .standard)).font(DS.Typeface.metric).foregroundStyle(DS.Palette.textSecondary)
                        Text(l.action).font(DS.Typeface.body)
                        Spacer()
                        Text(l.outcome).font(DS.Typeface.caption).foregroundStyle(l.outcome == "ok" ? DS.Palette.textSecondary : DS.Palette.warning)
                    }
                }
            } else {
                Text("Verifica del registro in corso…").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            }
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private func device(_ d: DeviceRow) -> some View {
        HStack {
            StatusDot(tone: d.revokedAt > 0 ? .unavailable : .ok)
            VStack(alignment: .leading, spacing: 2) {
                Text(d.principal).font(DS.Typeface.body)
                Text("impronta \(d.short)… · abbinato " + Date(timeIntervalSince1970: TimeInterval(d.pairedAt)).formatted(date: .abbreviated, time: .omitted) + (d.revokedAt > 0 ? " · revocato" : ""))
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            Spacer()
            if d.revokedAt == 0 { Button("Revoca…") { revoking = d } }
        }
        .padding(DS.Space.s)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }
}
