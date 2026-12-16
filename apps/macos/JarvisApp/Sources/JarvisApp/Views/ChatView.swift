import SwiftUI

/// Native conversation view over the Core ledger. Replies are exactly what the Core stored:
/// a model answer, a deterministic one, or an honest "unavailable".
struct ChatView: View {
    let model: DashboardViewModel
    @State private var draft = ""
    @FocusState private var focused: Bool
    @State private var renaming = false
    @State private var newTitle = ""

    var body: some View {
        GlassPanel(title: "Chat", symbol: "bubble.left.and.bubble.right") {
            VStack(spacing: DS.Space.s) {
                historyBar
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: DS.Space.s) {
                            if model.chatTurns.isEmpty {
                                Text(emptyText).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                            }
                            ForEach(model.chatTurns) { t in
                                VStack(alignment: .leading, spacing: 4) {
                                    Bubble(turn: t)
                                    if !t.runID.isEmpty, t.role == "assistant" { RunCard(model: model, runID: t.runID) }
                                }.id(t.id)
                            }
                            if model.chatBusy {
                                HStack(spacing: 6) {
                                    ProgressView().controlSize(.small); Text("In attesa del Core…").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                                }
                                .id("busy")
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .onChange(of: model.chatTurns.count) { _, _ in withAnimation { proxy.scrollTo(model.chatTurns.last?.id) } }
                }
                if let e = model.chatError {
                    Text(e).font(DS.Typeface.caption).foregroundStyle(DS.Palette.error).frame(maxWidth: .infinity, alignment: .leading)
                }
                HStack(spacing: DS.Space.s) {
                    TextField(placeholder, text: $draft, axis: .vertical)
                        .textFieldStyle(.plain).lineLimit(1...4).focused($focused)
                        .padding(10).background(DS.Palette.elevated.opacity(0.7), in: RoundedRectangle(cornerRadius: 8))
                        .onSubmit(send)
                        .disabled(!canSend)
                    Button(action: send) { Image(systemName: "arrow.up.circle.fill").font(.title2) }
                        .buttonStyle(.plain).foregroundStyle(DS.Palette.cyan)
                        .disabled(!canSend || draft.trimmingCharacters(in: .whitespaces).isEmpty || model.chatBusy)
                        .keyboardShortcut(.return, modifiers: .command)
                }
            }
        }
        .frame(maxWidth: 760, maxHeight: .infinity)
        .frame(maxWidth: .infinity)
        .task {
            await model.loadChat(); focused = true
        }
    }

    /// History held by the Core: the same on every paired device.
    private var historyBar: some View {
        HStack {
            Menu {
                ForEach(model.conversations) { c in
                    Button {
                        Task { await model.openConversation(c.id) }
                    } label: {
                        Text(
                            "\(c.id == model.currentConversationID ? "✓ " : "")\(c.archived ? "[archiviata] " : "")\(c.title) · \(c.lastActivity.map { $0.formatted(date: .abbreviated, time: .shortened) } ?? "—")"
                        )
                    }
                }
            } label: {
                Label("Cronologia (\(model.conversations.count))", systemImage: "clock.arrow.circlepath")
            }
            .menuStyle(.borderlessButton).fixedSize().disabled(model.conversations.isEmpty)
            Button("Rinomina", systemImage: "pencil") {
                newTitle = model.conversations.first { $0.id == model.currentConversationID }?.title ?? ""
                renaming = true
            }
            .buttonStyle(.plain).foregroundStyle(DS.Palette.cyan).disabled(model.currentConversationID == nil)
            Button("Archivia", systemImage: "archivebox") {
                if let id = model.currentConversationID { Task { await model.archiveConversation(id, archived: true) } }
            }
            .buttonStyle(.plain).foregroundStyle(DS.Palette.cyan).disabled(model.currentConversationID == nil)
            Toggle(
                "Archiviate",
                isOn: Binding(
                    get: { model.showArchived },
                    set: { v in
                        model.showArchived = v; Task { await model.loadChat() }
                    })
            )
            .toggleStyle(.switch).controlSize(.mini)
            Spacer()
            Button("Nuova", systemImage: "plus") { model.startNewConversation() }
                .buttonStyle(.plain).foregroundStyle(DS.Palette.cyan)
        }
        .font(DS.Typeface.caption)
        .alert("Rinomina conversazione", isPresented: $renaming) {
            TextField("Titolo", text: $newTitle)
            Button("Annulla", role: .cancel) {}
            Button("Salva") {
                if let id = model.currentConversationID { Task { await model.renameConversation(id, to: newTitle) } }
            }
        }
    }

    private var canSend: Bool { model.linkState == .online }
    private var placeholder: String { canSend ? "Scrivi a JARVIS…" : "Core non raggiungibile" }
    private var emptyText: String {
        if model.linkState != .online { return "Il Core non è raggiungibile: la chat è disattivata." }
        if model.overview?.configured != true {
            return "Nessun modello configurato nel Core: JARVIS risponderà solo alle domande che sa risolvere senza modello (ora, data) e dirà chiaramente quando non può rispondere."
        }
        return "Conversazione vuota. Scrivi un messaggio."
    }

    private func send() {
        let t = draft; draft = ""
        Task { await model.sendChat(t) }
    }
}

private struct Bubble: View {
    let turn: ChatTurn
    var body: some View {
        let mine = turn.role == "user"
        VStack(alignment: mine ? .trailing : .leading, spacing: 2) {
            Text(turn.content).font(DS.Typeface.body).textSelection(.enabled)
                .padding(10)
                .background((mine ? DS.Palette.blue : DS.Palette.surface).opacity(0.55), in: RoundedRectangle(cornerRadius: 10))
                .foregroundStyle(turn.status == "unavailable" ? DS.Palette.warning : DS.Palette.textPrimary)
            if !mine { Text(caption).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
        }
        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
    }
    private var caption: String {
        switch turn.path {
        case "model": "\(turn.provider) · \(turn.modelID)"
        case "deterministic": "risposta deterministica del Core"
        default: "nessuna risposta disponibile"
        }
    }
}

/// Approve / reject card for a proposal; it only appears while the Core says the run waits.
private struct RunCard: View {
    let model: DashboardViewModel
    let runID: String
    var body: some View {
        let state = model.runStates[runID]
        HStack(spacing: DS.Space.s) {
            if state == "WAITING_APPROVAL" {
                Button("Approva") { Task { await model.decide(run: runID, approve: true) } }
                    .buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
                Button("Rifiuta") { Task { await model.decide(run: runID, approve: false) } }
                    .buttonStyle(.bordered)
                Text("Nulla è stato modificato finché non approvi.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            } else if let state {
                StatusDot(tone: tone(state))
                Text(label(state)).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                if let note = model.runNotes[runID], !note.isEmpty { Text(note).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
            }
        }
    }
    private func tone(_ s: String) -> DS.Tone { s == "SUCCEEDED" ? .ok : (s == "FAILED" || s == "UNKNOWN_EFFECT") ? .failure : .unavailable }
    private func label(_ s: String) -> String {
        switch s {
        case "SUCCEEDED": "Eseguito e verificato"
        case "FAILED": "Non eseguito"
        case "CANCELLED": "Rifiutato"
        case "UNKNOWN_EFFECT": "Esito sconosciuto"
        case "READY", "RUNNING", "VERIFYING": "In corso"
        default: s
        }
    }
}
