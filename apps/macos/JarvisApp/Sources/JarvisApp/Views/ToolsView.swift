import SwiftUI

/// File tools inside the workspace. Reading runs at once; a write shows its diff and waits for the owner's approval.
struct ToolsView: View {
    let model: DashboardViewModel
    @State private var tool = "fs.list"
    @State private var path = "."
    @State private var query = ""
    @State private var content = ""
    @State private var expected = "absent"

    private static let tools: [(id: String, title: String, hint: String)] = [
        ("fs.list", "Elenca cartella", "Contenuto di una cartella"),
        ("fs.tree", "Albero", "Cartelle e file sotto un percorso"),
        ("fs.stat", "Info file", "Tipo, dimensione, data e impronta"),
        ("fs.read", "Leggi file", "Contenuto di un file di testo"),
        ("fs.search", "Cerca", "Testo nei nomi e nei file"),
        ("fs.write", "Scrivi file", "Richiede la tua approvazione sul cambiamento esatto"),
    ]

    var body: some View {
        GlassPanel(title: "Strumenti", symbol: "wrench.and.screwdriver") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    Text("Lavorano solo dentro la cartella di lavoro di JARVIS, non seguono collegamenti simbolici e nascondono i segreti nell'output.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    form
                    if let p = model.proposal { review(p) }
                    if let o = model.toolOutcome { outcome(o) }
                    if let n = model.toolNote { Text(n).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                    history
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadToolRuns() }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 6) {
            Picker("Strumento", selection: $tool) {
                ForEach(Self.tools, id: \.id) { Text($0.title).tag($0.id) }
            }
            .pickerStyle(.menu).frame(maxWidth: 280)
            Text(Self.tools.first { $0.id == tool }?.hint ?? "").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            TextField("Percorso relativo (es. note/todo.txt, . per la radice)", text: $path).textFieldStyle(.roundedBorder)
            if tool == "fs.search" { TextField("Testo da cercare", text: $query).textFieldStyle(.roundedBorder) }
            if tool == "fs.write" {
                TextField("Contenuto", text: $content, axis: .vertical).lineLimit(3...8).textFieldStyle(.roundedBorder)
                TextField("Stato atteso: «absent» se il file è nuovo, altrimenti l'impronta (Info file)", text: $expected).textFieldStyle(.roundedBorder)
            }
            Button(tool == "fs.write" ? "Prepara la modifica" : "Esegui") { Task { await propose() } }
                .buttonStyle(.borderedProminent).tint(DS.Palette.cyan).disabled(model.toolBusy)
        }
    }

    private func propose() async {
        var args: [(String, String)] = [("path", path.trimmingCharacters(in: .whitespaces))]
        if tool == "fs.search" { args.append(("query", query)) }
        if tool == "fs.write" { args += [("content", content), ("expected", expected.trimmingCharacters(in: .whitespaces))] }
        await model.proposeTool(tool, args: args)
        if let p = model.proposal, !p.requiresApproval { await model.runProposal() }
    }

    private func review(_ p: ProposalInfo) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                StatusDot(tone: .warning); Text("Da approvare · rischio \(p.risk)").font(DS.Typeface.title)
            }
            KeyValueRow(key: "Bersaglio", value: p.target)
            if !p.diff.isEmpty {
                Text(p.diff).font(DS.Typeface.metric).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(8).background(DS.Palette.background.opacity(0.7))
            }
            HStack {
                Button("Annulla") { Task { await model.discardProposal() } }
                Button("Approva ed esegui") { Task { await model.runProposal() } }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan).disabled(model.toolBusy)
            }
        }
    }

    private func outcome(_ o: RunOutcome) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                StatusDot(tone: o.state == "SUCCEEDED" ? .ok : .failure); Text(o.state == "SUCCEEDED" ? "Completato" : "Non completato: \(o.state)").font(DS.Typeface.title)
            }
            if !o.detail.isEmpty { Text(o.detail).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            if o.output.isEmpty && o.state == "SUCCEEDED" { Text("Nessun risultato.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            if !o.output.isEmpty {
                Text(o.output).font(DS.Typeface.metric).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(8).background(DS.Palette.background.opacity(0.7))
                if o.truncated { Text("Risultato troncato: restringi il percorso o la ricerca.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
            }
        }
    }

    private var history: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Esecuzioni recenti").font(DS.Typeface.title)
            if model.toolRuns.isEmpty { Text("Nessuna ancora.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            ForEach(model.toolRuns.prefix(12)) { r in
                KeyValueRow(
                    key: "\(r.tool) · \(r.target)", value: r.state.lowercased().replacingOccurrences(of: "_", with: " "),
                    tone: r.state == "SUCCEEDED" ? .ok : (r.state == "FAILED" ? .failure : .working))
            }
        }
    }
}
