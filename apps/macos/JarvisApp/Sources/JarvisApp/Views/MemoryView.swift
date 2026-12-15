import SwiftUI

/// The owner's memory as the Core holds it: provenance, scope and classification are shown for every
/// record, search is lexical (the Core reports that no semantic index exists), and deleting removes
/// the record for good.
struct MemoryView: View {
    let model: DashboardViewModel
    @State private var query = ""
    @State private var pendingDelete: MemoryItem?

    var body: some View {
        GlassPanel(title: "Memoria", symbol: "externaldrive") {
            VStack(alignment: .leading, spacing: DS.Space.s) {
                HStack(spacing: DS.Space.s) {
                    Image(systemName: "magnifyingglass").foregroundStyle(DS.Palette.textSecondary)
                    TextField("Cerca nelle memorie…", text: $query).textFieldStyle(.plain).onSubmit { Task { await model.loadMemories(query: query) } }
                    if !query.isEmpty {
                        Button("Azzera") {
                            query = ""; Task { await model.loadMemories() }
                        }.buttonStyle(.plain).foregroundStyle(DS.Palette.cyan)
                    }
                }
                .padding(10).background(DS.Palette.elevated.opacity(0.7), in: RoundedRectangle(cornerRadius: 8))
                if !model.memoryNote.isEmpty {
                    Text("Ricerca lessicale — \(model.memoryNote)").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
                if let e = model.memoryError { Text(e).font(DS.Typeface.caption).foregroundStyle(DS.Palette.error) }
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: DS.Space.s) {
                        if model.memories.isEmpty && model.memoryError == nil {
                            Text(model.memorySearched ? "Nessun risultato." : "Nessuna memoria. Scrivi in chat «Ricorda che …» per salvarne una.")
                                .font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                        }
                        ForEach(model.memories) { m in row(m) }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadMemories() }
        .confirmationDialog("Eliminare questa memoria?", isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }), presenting: pendingDelete) { m in
            Button("Elimina definitivamente", role: .destructive) { Task { await model.forget(memory: m.id, query: query) } }
        } message: { m in
            Text("«\(m.content.prefix(80))» verrà rimossa dal Core. Le copie già esportate o nei backup precedenti non sono sotto il suo controllo.")
        }
    }

    private func row(_ m: MemoryItem) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(m.content).font(DS.Typeface.body).foregroundStyle(DS.Palette.textPrimary).textSelection(.enabled)
            HStack(spacing: 8) {
                Text(m.type); Text(m.scope); Text(m.classification)
                Text(m.confirmed ? "confermata" : "dedotta")
                Text("fonte: \(m.sourceKind) · \(m.sourceRef)").lineLimit(1)
                if m.revision > 1 { Text("rev. \(m.revision)") }
                if let s = m.score { Text(String(format: "punteggio %.2f", s)) }
                Spacer()
                Button("Elimina") { pendingDelete = m }.buttonStyle(.plain).foregroundStyle(DS.Palette.error)
            }
            .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        }
        .padding(10).background(DS.Palette.elevated.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
    }
}
