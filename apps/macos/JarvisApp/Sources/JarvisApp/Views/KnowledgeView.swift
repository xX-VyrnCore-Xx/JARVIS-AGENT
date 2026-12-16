import SwiftUI

/// One search over what JARVIS can really look into: the memories the owner asked it to keep and the text of the files in the
/// workspace. It is a word search: no embedding model is configured, so the same idea in different words is not found.
struct KnowledgeView: View {
    let model: DashboardViewModel
    @State private var query = ""

    var body: some View {
        GlassPanel(title: "Conoscenza", symbol: "books.vertical") {
            VStack(alignment: .leading, spacing: DS.Space.m) {
                HStack {
                    TextField("Cerca nei ricordi e nei file…", text: $query).textFieldStyle(.roundedBorder).onSubmit { run() }
                    Button("Cerca") { run() }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan).disabled(model.knowledgeBusy)
                }
                Text(
                    "Ricerca per parole nei tuoi ricordi e nel testo dei file della cartella di lavoro. Nessun modello di embedding è configurato: non trova frasi con lo stesso significato ma parole diverse, e non indicizza in anticipo (ogni ricerca legge i file al momento)."
                )
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                if let n = model.knowledgeNote { Text(n).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary) }
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(model.knowledgeHits.enumerated()), id: \.offset) { _, h in
                            Text(h).font(DS.Typeface.body).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                                .padding(DS.Space.s).background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
                        }
                    }
                }
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity).frame(maxWidth: .infinity)
    }

    private func run() { Task { await model.searchKnowledge(query) } }
}
