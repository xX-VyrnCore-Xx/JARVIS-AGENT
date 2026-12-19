import AppKit
import JarvisClientKit
import JarvisCoreAPI
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

/// `ImageRenderer` cannot draw a ScrollView's content, so the offscreen render path skips it.
enum OffscreenRender { nonisolated(unsafe) static var active = false }

struct Scroller<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        if OffscreenRender.active { content.frame(maxHeight: .infinity, alignment: .top) } else { ScrollView { content } }
    }
}

private enum Pane: String, CaseIterable, Identifiable {
    case general, sections, permissions, core, remote, model, voice, models, data, about
    var id: String { rawValue }
    var title: String {
        switch self {
        case .general: "Generale"
        case .sections: "Sezioni"
        case .permissions: "Permessi"
        case .core: "Core e controlli"
        case .remote: "Dispositivi remoti"
        case .model: "Modello"
        case .voice: "Voce"
        case .models: "Modelli locali"
        case .data: "Dati e privacy"
        case .about: "Informazioni"
        }
    }
    var symbol: String {
        switch self {
        case .general: "slider.horizontal.3"
        case .sections: "square.grid.2x2"
        case .permissions: "hand.raised"
        case .core: "cpu"
        case .remote: "iphone.and.arrow.forward"
        case .model: "sparkles"
        case .voice: "waveform"
        case .models: "square.and.arrow.down"
        case .data: "lock.shield"
        case .about: "info.circle"
        }
    }
}

/// The settings window (⌘,). Every control acts on the real Core or the real engine process; when something
/// cannot be done the message says so instead of pretending.
struct SettingsView: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel
    @State private var pane: Pane
    @State private var models = ModelStore()

    init(setup: SetupModel, model: DashboardViewModel, initialPane: String = "general") {
        self.setup = setup; self.model = model
        _pane = State(initialValue: Pane(rawValue: initialPane) ?? .general)
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            Rectangle().fill(DS.Palette.cyan.opacity(0.12)).frame(width: 1)
            Scroller {
                VStack(alignment: .leading, spacing: DS.Space.l) {
                    Text(pane.title).font(.system(size: 22, weight: .light)).foregroundStyle(DS.Palette.textPrimary)
                    switch pane {
                    case .general: GeneralPane(setup: setup, model: model)
                    case .sections: SectionsPane(model: model)
                    case .permissions: PermissionsPane(setup: setup, model: model)
                    case .core: CorePane(setup: setup, model: model)
                    case .remote: RemotePane(setup: setup, model: model)
                    case .model: ModelPane(setup: setup, model: model)
                    case .voice: VoicePane(model: model)
                    case .models: ModelsPane(store: models)
                    case .data: DataPane(setup: setup, model: model)
                    case .about: AboutPane(model: model)
                    }
                }
                .padding(DS.Space.xl)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(width: 820, height: 600)
        .background(DS.Palette.background)
        .preferredColorScheme(.dark)
        .onAppear { setup.loadSettings() }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 10) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 34, height: 34)
                VStack(alignment: .leading, spacing: 0) {
                    Text("JARVIS").font(.system(size: 14, weight: .semibold)).foregroundStyle(DS.Palette.cyan)
                    Text("Impostazioni").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
            }
            .padding(.bottom, DS.Space.l)
            ForEach(Pane.allCases) { p in
                Button {
                    pane = p
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: p.symbol).frame(width: 20)
                        Text(p.title)
                        Spacer(minLength: 0)
                    }
                    .font(.system(size: 13, weight: pane == p ? .semibold : .regular))
                    .foregroundStyle(pane == p ? DS.Palette.cyan : DS.Palette.textPrimary)
                    .padding(.horizontal, 10).padding(.vertical, 8)
                    .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(pane == p ? DS.Palette.cyan.opacity(0.12) : .clear))
                    .overlay(RoundedRectangle(cornerRadius: DS.Radius.control).stroke(pane == p ? DS.Palette.cyan.opacity(0.35) : .clear, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(p.title)
            }
            Spacer()
        }
        .padding(DS.Space.l)
        .frame(width: 210)
        .background(DS.Palette.surface.opacity(0.6))
    }
}

// MARK: - Building blocks

private struct Card<Content: View>: View {
    let title: String
    var footer: String?
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            Text(title.uppercased()).font(.system(size: 10, weight: .semibold)).tracking(1.4).foregroundStyle(DS.Palette.textSecondary)
            VStack(alignment: .leading, spacing: DS.Space.m) { content }
                .padding(DS.Space.l)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: DS.Radius.panel).fill(DS.Palette.surface.opacity(0.85)))
                .overlay(RoundedRectangle(cornerRadius: DS.Radius.panel).stroke(DS.Palette.cyan.opacity(0.14), lineWidth: 1))
            if let footer { Text(footer).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).fixedSize(horizontal: false, vertical: true) }
        }
    }
}

private struct Line: View {
    let label: String
    let value: String
    var tone: DS.Tone? = nil
    var body: some View {
        HStack {
            Text(label).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            Spacer()
            if let tone { StatusDot(tone: tone) }
            Text(value).font(DS.Typeface.metric).foregroundStyle(DS.Palette.textPrimary).textSelection(.enabled)
        }
    }
}

private struct Note: View {
    let text: String?
    var body: some View {
        if let text, !text.isEmpty {
            Label(text, systemImage: "info.circle").font(DS.Typeface.caption).foregroundStyle(DS.Palette.cyan).fixedSize(horizontal: false, vertical: true)
        }
    }
}

private func fmtBytes(_ b: UInt64) -> String { ByteCountFormatter.string(fromByteCount: Int64(b), countStyle: .file) }

// MARK: - Panes

/// Every section that is not the dashboard or the chat, in one ordered place (the header bar keeps only those two).
private struct SectionsPane: View {
    @Bindable var model: DashboardViewModel

    var body: some View {
        Card(title: "Sezioni di JARVIS", footer: "Si aprono nella finestra principale. Esc torna alla dashboard; ⌘K cerca ovunque.") {
            ForEach(NavItem.settingsItems) { item in
                Button {
                    model.selected = item
                    for w in NSApp.windows where w.canBecomeMain { w.makeKeyAndOrderFront(nil) }
                    NSApp.activate(ignoringOtherApps: true)
                } label: {
                    HStack {
                        Label(item.title, systemImage: item.symbol)
                        Spacer()
                        Image(systemName: "chevron.right").foregroundStyle(DS.Palette.textSecondary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }
}

private struct GeneralPane: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel
    @State private var login = SMAppService.mainApp.status == .enabled
    @State private var loginNote: String?
    @State private var awake = AlwaysOn.keepAwake
    @State private var restart = AlwaysOn.restartInstalled
    @State private var alwaysNote: String?

    var body: some View {
        Card(title: "Aspetto", footer: "Se «Riduci movimento» è attivo in macOS, le animazioni sono ridotte comunque.") {
            Toggle("Riduci animazioni del nucleo", isOn: $model.reduceMotionOverride)
        }
        Card(
            title: "Workspace",
            footer: "La cartella in cui JARVIS può lavorare sui progetti: creare, spostare e cestinare cartelle e file. "
                + "Fuori da qui non tocca nulla; ogni modifica chiede la tua approvazione e «elimina» sposta nel cestino della cartella. "
                + "Cambiandola il Core viene riavviato."
        ) {
            Line(label: "Cartella", value: setup.workspaceLabel, tone: .ok)
            HStack {
                Button("Scegli cartella…") { pickWorkspace() }
                    .disabled(setup.engineBusy || !setup.runtime.isBundled)
                Button("Ripristina predefinita") {
                    Task {
                        await setup.chooseWorkspace(nil)
                        model.reconnect()
                    }
                }
                .disabled(setup.engineBusy || !setup.runtime.isBundled || setup.state.workspacePath == nil)
            }
        }
        Card(title: "Avvio") {
            Toggle("Apri JARVIS all'accesso", isOn: Binding(get: { login }, set: { setLogin($0) }))
            Note(text: loginNote)
            Button("Ripeti la configurazione guidata") { setup.repeatSetup() }
                .disabled(!setup.runtime.isBundled)
        }
        Card(title: "Sempre acceso (24h)", footer: "Il Mac deve restare alimentato: a schermo chiuso con la batteria, da spento o senza corrente JARVIS si ferma.") {
            Toggle("Tieni il Mac sveglio finché JARVIS è aperto", isOn: Binding(get: { awake }, set: { setAwake($0) }))
            Toggle("Riavvia JARVIS se si chiude per un errore e aprilo all'accesso", isOn: Binding(get: { restart }, set: { setRestart($0) }))
            Note(text: alwaysNote)
        }
    }

    private func pickWorkspace() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.prompt = "Usa come workspace"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task {
            await setup.chooseWorkspace(url)
            model.reconnect()
        }
    }

    private func setAwake(_ on: Bool) {
        AlwaysOn.setKeepAwake(on)
        awake = AlwaysOn.keepAwake
    }

    private func setRestart(_ on: Bool) {
        do {
            try AlwaysOn.setRestart(on)
            restart = AlwaysOn.restartInstalled
            if on {
                // The job also opens the app at login: the plain login item would start a second copy.
                try? SMAppService.mainApp.unregister()
                login = SMAppService.mainApp.status == .enabled
                alwaysNote = "Attivo dal prossimo accesso. Se chiudi JARVIS dal menu resta chiuso; si riapre solo dopo un errore."
            } else {
                alwaysNote = nil
            }
        } catch {
            restart = AlwaysOn.restartInstalled
            alwaysNote = "Non riuscito: \(error.localizedDescription)"
        }
    }

    private func setLogin(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            login = SMAppService.mainApp.status == .enabled
            loginNote = on && !login ? "macOS richiede l'approvazione in Impostazioni di Sistema → Generali → Elementi di login." : nil
        } catch {
            login = SMAppService.mainApp.status == .enabled
            loginNote = "Non riuscito: \(error.localizedDescription)"
        }
    }
}

private struct CorePane: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel
    @State private var confirmStop = false

    private var phase: String {
        guard let c = model.core else { return "non raggiungibile" }
        return "\(c.phase)"
    }

    var body: some View {
        Card(title: "Stato") {
            Line(label: "Collegamento", value: "\(model.linkState)".components(separatedBy: "(").first ?? "", tone: model.core?.ready == true ? .ok : .failure)
            Line(label: "Fase del Core", value: phase)
            Line(label: "Rete in uscita", value: model.core.map { $0.connectivityOnline ? "attiva" : "isolata" } ?? "—")
            if let c = model.core { Line(label: "Latenza", value: String(format: "%.0f ms", c.roundTrip * 1000)) }
            if let d = model.overview?.databaseBytes { Line(label: "Database", value: fmtBytes(d)) }
            if let o = model.overview { Line(label: "Approvazioni in attesa", value: "\(o.pendingApprovals)") }
            Line(label: "Socket", value: model.socketPath)
        }
        Card(title: "Controlli del proprietario", footer: "Agiscono sul Core reale e restano disponibili anche se database o modello non rispondono. Il Core risponde con la fase raggiunta.") {
            HStack {
                Button("Sospendi") { Task { await model.control(.suspend, reason: "settings") } }
                Button("Riprendi") { Task { await model.control(.resume, reason: "settings") } }
                Button("Modalità sicura") { Task { await model.control(.safeMode, reason: "settings") } }
                Button("Esci dalla modalità sicura") { Task { await model.control(.exitSafeMode, reason: "settings") } }
            }
            HStack {
                Button("Isola la rete") { Task { await model.control(.isolateNetwork, reason: "settings") } }
                Button("Ripristina la rete") { Task { await model.control(.restoreNetwork, reason: "settings") } }
                Spacer()
                Button("Arresto di emergenza…", role: .destructive) { confirmStop = true }
            }
            Note(text: model.controlNote)
        }
        .confirmationDialog("Arrestare subito il Core?", isPresented: $confirmStop) {
            Button("Arresto di emergenza", role: .destructive) { Task { await model.control(.emergencyStop, reason: "settings") } }
        } message: {
            Text("Il Core si ferma subito. Gli effetti in corso vengono segnati come incerti e verificati al riavvio.")
        }

        Card(
            title: "Motore locale", footer: setup.runtime.isBundled ? "Il Core e il database girano dentro l'app e si fermano quando la chiudi." : "Build di sviluppo: il Core non è gestito dall'app."
        ) {
            HStack {
                Button {
                    Task {
                        await setup.restartEngine(); model.reconnect()
                    }
                } label: {
                    if setup.engineBusy { ProgressView().controlSize(.small) } else { Text("Riavvia il motore") }
                }
                .disabled(!setup.runtime.isBundled || setup.engineBusy)
                Button("Mostra i log") { NSWorkspace.shared.open(setup.runtime.paths.logs) }
                    .disabled(!setup.runtime.isBundled)
            }
            Note(text: setup.settingsNote)
        }
    }
}

private struct ModelPane: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel

    private func applyWebSearch() {
        Task {
            await setup.applyWebSearch()
            model.reconnect()
        }
    }

    private func removeWebSearch() {
        Task {
            await setup.removeWebSearch()
            model.reconnect()
        }
    }

    private func applyGithub() {
        Task {
            await setup.applyGithub()
            model.reconnect()
        }
    }

    private func removeGithub() {
        Task {
            await setup.removeGithub()
            model.reconnect()
        }
    }

    private func applyWeather(_ on: Bool) {
        Task {
            await setup.setWeather(on)
            model.reconnect()
        }
    }

    var body: some View {
        Card(title: "Stato del modello") {
            if let o = model.overview {
                Line(label: "Provider", value: o.configured ? o.provider : "non configurato", tone: o.configured ? .ok : .unavailable)
                if o.configured { Line(label: "Modello", value: o.modelID) }
                Line(label: "Richieste (ultimo minuto / totali)", value: "\(o.requestsLastMinute) / \(o.requestsTotal)")
                Line(label: "In corso", value: "\(o.inFlight)")
            } else {
                Text("Il Core non ha ancora risposto.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            }
        }
        Card(title: "NVIDIA NIM", footer: "La chiave è salvata in un file privato (permessi 0600) e passata al Core all'avvio; non compare nei log. Salvando, il Core viene riavviato.") {
            Line(label: "Chiave salvata", value: setup.hasProviderKey ? "sì" : "no", tone: setup.hasProviderKey ? .ok : .unavailable)
            SecureField(setup.hasProviderKey ? "Nuova chiave (lascia vuoto per tenere quella attuale)" : "Chiave API NVIDIA NIM", text: $setup.providerKey).textFieldStyle(.roundedBorder)
            TextField("Modello", text: $setup.providerModel).textFieldStyle(.roundedBorder)
            Toggle(isOn: $setup.providerAccepted) {
                Text("Capisco che le richieste inviate al modello escono dal mio Mac e sono soggette all'informativa del provider. Sono ridotte al minimo e non includono dati sensibili.")
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            HStack {
                Button {
                    Task {
                        await setup.applyProvider(); model.reconnect()
                    }
                } label: {
                    if setup.engineBusy { ProgressView().controlSize(.small) } else { Text("Salva e applica") }
                }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue)
                .disabled(setup.engineBusy || !setup.runtime.isBundled)
                Button("Rimuovi la chiave", role: .destructive) {
                    Task {
                        await setup.removeProvider(); model.reconnect()
                    }
                }
                .disabled(setup.engineBusy || !setup.hasProviderKey)
            }
            Note(text: setup.settingsNote)
        }
        Card(
            title: "Meteo",
            footer: "Open-Meteo è gratuito e senza account. Escono dal Mac solo il luogo e le coordinate arrotondate (circa 1 km); ogni richiesta è nell'audit. Il Core viene riavviato."
        ) {
            Toggle("Consenti a JARVIS di leggere il meteo", isOn: Binding(get: { setup.state.weatherEnabled }, set: { applyWeather($0) }))
                .disabled(setup.engineBusy || !setup.runtime.isBundled)
        }
        Card(
            title: "Ricerca web",
            footer: "Usa Tavily (account con piano gratuito): la chiave resta in un file privato (0600) su questo Mac e viaggia solo verso il servizio. "
                + "Escono dal Mac solo la frase cercata e il tuo indirizzo IP; ogni richiesta è nell'audit. I risultati sono testo di terzi, non verificato. Salvando, il Core viene riavviato."
        ) {
            Line(label: "Chiave salvata", value: setup.hasWebSearchKey ? "sì" : "no", tone: setup.hasWebSearchKey ? .ok : .unavailable)
            SecureField(setup.hasWebSearchKey ? "Nuova chiave (lascia vuoto per tenere quella attuale)" : "Chiave API Tavily", text: $setup.webSearchKey).textFieldStyle(.roundedBorder)
            HStack {
                Button {
                    applyWebSearch()
                } label: {
                    if setup.engineBusy { ProgressView().controlSize(.small) } else { Text("Attiva la ricerca web") }
                }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue)
                .disabled(setup.engineBusy || !setup.runtime.isBundled)
                Button("Disattiva e cancella la chiave", role: .destructive) {
                    removeWebSearch()
                }
                .disabled(setup.engineBusy || !setup.hasWebSearchKey)
            }
        }
        Card(
            title: "GitHub",
            footer: "Il token resta in un file privato (0600) su questo Mac. JARVIS agisce solo sui repository del tuo utente, può creare repository (privati se non dici diversamente), "
                + "aprire, commentare e chiudere issue e chiudere pull request, sempre dopo la tua approvazione. Non può cancellare, unire né fare push. "
                + "Usa un token con permessi minimi (fine-grained: Issues, Pull requests e, per creare repository, Administration). Salvando, il Core viene riavviato."
        ) {
            Line(label: "Token salvato", value: setup.hasGithubToken ? "sì" : "no", tone: setup.hasGithubToken ? .ok : .unavailable)
            SecureField(setup.hasGithubToken ? "Nuovo token (lascia vuoto per tenere quello attuale)" : "Token di accesso GitHub", text: $setup.githubToken).textFieldStyle(.roundedBorder)
            TextField("Il tuo nome utente GitHub", text: $setup.githubUser).textFieldStyle(.roundedBorder)
            HStack {
                Button {
                    applyGithub()
                } label: {
                    if setup.engineBusy { ProgressView().controlSize(.small) } else { Text("Collega GitHub") }
                }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue)
                .disabled(setup.engineBusy || !setup.runtime.isBundled)
                Button("Scollega e cancella il token", role: .destructive) {
                    removeGithub()
                }
                .disabled(setup.engineBusy || !setup.hasGithubToken)
            }
        }
        Card(
            title: "Telegram",
            footer: "Il token del bot (da @BotFather) resta in un file privato (0600) su questo Mac: non passa dal repository né dai log. "
                + "Il bot risponde solo agli ID autorizzati, in chat privata, senza file né connettori. Salvando, il Core viene riavviato."
        ) {
            Line(label: "Token salvato", value: setup.hasTelegramToken ? "sì" : "no", tone: setup.hasTelegramToken ? .ok : .unavailable)
            Line(label: "Bot", value: setup.telegramActive ? "attivo" : "non attivo", tone: setup.telegramActive ? .ok : .unavailable)
            SecureField(setup.hasTelegramToken ? "Nuovo token (lascia vuoto per tenere quello attuale)" : "Token del bot Telegram", text: $setup.telegramToken).textFieldStyle(.roundedBorder)
            TextField("Il tuo ID Telegram numerico (più ID separati da virgola)", text: $setup.telegramIDs).textFieldStyle(.roundedBorder)
            Toggle("Riepilogo del mattino su Telegram (agenda di oggi)", isOn: $setup.briefOn)
            if setup.briefOn { TextField("Ora, formato HH:MM", text: $setup.briefAt).textFieldStyle(.roundedBorder).frame(maxWidth: 160) }
            Toggle("Avviso prima di ogni evento del calendario", isOn: $setup.remindOn)
            if setup.remindOn { Stepper("Minuti prima: \(setup.remindMinutes)", value: $setup.remindMinutes, in: 1...240).frame(maxWidth: 240) }
            Toggle("Avvisami se cambia qualcosa nella sicurezza (nuovi dispositivi, incidenti, audit)", isOn: $setup.securityOn)
            Toggle("Suggeriscimi miglioramenti quando uno strumento fallisce spesso (li approvi tu)", isOn: $setup.learnOn)
            Text(
                "Gli avvisi usano il calendario di Google (sola lettura), rispettano le ore di silenzio e l'interruttore di arresto, "
                    + "e arrivano solo agli ID autorizzati. Servono il bot collegato e Google Calendar collegato."
            )
            .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            HStack {
                Button {
                    Task {
                        await setup.applyTelegram(); model.reconnect()
                    }
                } label: {
                    if setup.engineBusy { ProgressView().controlSize(.small) } else { Text("Collega il bot") }
                }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue)
                .disabled(setup.engineBusy || !setup.runtime.isBundled)
                Button(setup.telegramActive ? "Metti in pausa" : "Attiva il bot") {
                    Task {
                        await setup.setTelegramActive(!setup.telegramActive); model.reconnect()
                    }
                }
                .disabled(setup.engineBusy || !setup.hasTelegramToken || !setup.runtime.isBundled)
                Button("Scollega e cancella il token", role: .destructive) {
                    Task {
                        await setup.removeTelegram(); model.reconnect()
                    }
                }
                .disabled(setup.engineBusy || !setup.hasTelegramToken)
            }
        }
    }
}

private struct PermissionsPane: View {
    let setup: SetupModel
    @Bindable var model: DashboardViewModel

    var body: some View {
        Card(title: "Permessi di macOS", footer: "JARVIS chiede al sistema soltanto il microfono, e solo quando premi il pulsante. Non usa fotocamera, contatti, posizione né accesso al disco intero.")
        {
            switch model.micAccess {
            case .authorized: Line(label: "Microfono", value: "consentito", tone: .ok)
            case .denied: Line(label: "Microfono", value: "negato", tone: .failure)
            case .restricted: Line(label: "Microfono", value: "limitato dal sistema", tone: .failure)
            case .noInputDevice: Line(label: "Microfono", value: "nessun ingresso audio", tone: .warning)
            case .notDetermined: Line(label: "Microfono", value: "non ancora richiesto", tone: .unavailable)
            }
            HStack {
                if model.micAccess == .notDetermined { Button("Consenti il microfono") { Task { await model.requestMicAccess() } } }
                Button("Apri Impostazioni di Sistema…") {
                    if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") { NSWorkspace.shared.open(u) }
                }
            }
        }
        Card(title: "Cosa JARVIS può fare da solo", footer: "Ogni limite qui sotto è applicato dal Core, non dall'interfaccia: una richiesta fuori limite viene rifiutata e registrata.") {
            Line(label: "Leggere file", value: "solo nella cartella di lavoro", tone: .ok)
            Line(label: "Scrivere file", value: "solo dopo la tua approvazione", tone: .ok)
            Line(label: "Seguire collegamenti simbolici", value: "mai", tone: .ok)
            Line(label: "Sotto-agenti", value: "fermi finché non approvi il loro manifest", tone: .ok)
            Line(label: "Gmail e Calendar", value: "sola lettura, solo se concessi a Google", tone: .ok)
            Line(label: "Rete", value: model.core?.connectivityOnline == false ? "isolata" : "solo verso i servizi dichiarati", tone: model.core?.connectivityOnline == false ? .warning : .ok)
            Line(label: "Approvazioni in attesa", value: "\(model.overview?.pendingApprovals ?? 0)")
        }
        Card(title: "Cartella di lavoro", footer: "È l'unico posto in cui gli strumenti possono leggere e scrivere. Si cambia in Generale → Workspace.") {
            Line(label: "Percorso", value: setup.workspaceLabel)
            Button("Mostra nel Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: setup.workspaceLabel)]) }
        }
    }
}

private struct VoicePane: View {
    @Bindable var model: DashboardViewModel
    @State private var xttsToken = ""
    @State private var xttsPort = "8765"
    @State private var xttsNote: String?
    var body: some View {
        Card(
            title: "Voce XTTS v2 (locale)",
            footer: "Facoltativa. Avvia sul Mac il server in services/xtts con un token e una registrazione di riferimento scelta da te (resta sul tuo Mac, mai nel repository). "
                + "Qui salvi solo porta e token (file privato 0600); se il server non risponde JARVIS usa la voce di sistema."
        ) {
            Line(label: "Configurata", value: LocalSpeech.xttsConfig == nil ? "no" : "sì", tone: LocalSpeech.xttsConfig == nil ? .unavailable : .ok)
            TextField("Porta (default 8765)", text: $xttsPort).textFieldStyle(.roundedBorder).frame(maxWidth: 200)
            SecureField("Token del server XTTS", text: $xttsToken).textFieldStyle(.roundedBorder)
            HStack {
                Button("Salva") { saveXtts() }.disabled(xttsToken.trimmingCharacters(in: .whitespaces).isEmpty)
                Button("Rimuovi", role: .destructive) { removeXtts() }.disabled(LocalSpeech.xttsConfig == nil)
            }
            Note(text: xttsNote)
        }
        Card(
            title: "Microfono",
            footer:
                "Premi il microfono e parla: JARVIS ascolta finché fai una pausa, riconosce la frase sul Mac con il modello scaricato in «Modelli locali» e la invia in chat. L'audio non viene salvato né inviato."
        ) {
            switch model.micAccess {
            case .authorized: Line(label: "Accesso", value: "autorizzato", tone: .ok)
            case .denied: Line(label: "Accesso", value: "negato", tone: .failure)
            case .restricted: Line(label: "Accesso", value: "limitato dal sistema", tone: .failure)
            case .noInputDevice: Line(label: "Accesso", value: "nessun microfono", tone: .warning)
            case .notDetermined: Line(label: "Accesso", value: "non ancora richiesto", tone: .unavailable)
            }
            Toggle("Parola di attivazione «JARVIS» (sempre in ascolto)", isOn: Binding(get: { model.wakeWordOn }, set: { model.setWakeWord($0) }))
            Note(
                text:
                    "Il microfono resta aperto: tutto viene riconosciuto sul Mac e scartato, tranne le frasi che iniziano con «JARVIS». Non viene salvato né inviato nulla. Serve un modello vocale scaricato."
            )
            HStack {
                Button(model.micCapturing ? "Spegni il microfono" : "Accendi il microfono") { Task { await model.toggleMic() } }
                Button("Impostazioni di Sistema…") {
                    if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") { NSWorkspace.shared.open(u) }
                }
            }
        }
        Card(title: "Risposte vocali", footer: "Sintesi vocale locale di macOS: nessun testo lascia il Mac. Parlare sopra la voce la interrompe e il Core registra quanto è stato ascoltato.") {
            Toggle("Leggi ad alta voce le risposte", isOn: Binding(get: { model.speakReplies }, set: { model.setSpeakReplies($0) }))
            if let n = model.speechNote { Note(text: n) }
        }
    }
}

private struct ModelsPane: View {
    let store: ModelStore

    var body: some View {
        Card(
            title: "Riconoscimento vocale (Whisper)",
            footer:
                "Nulla viene scaricato da solo: ogni download parte da un tuo clic, da \(ModelCatalog.sourceLabel). Dimensione e impronta SHA-256 sono fissate in JARVIS: un file diverso viene scartato. I modelli restano sul tuo Mac in \(store.directory.path). Per ora sono solo scaricati: il riconoscimento vocale non è ancora collegato."
        ) {
            ForEach(ModelCatalog.speech) { spec in
                ModelRow(store: store, spec: spec)
                if spec.id != ModelCatalog.speech.last?.id { Divider().overlay(DS.Palette.cyan.opacity(0.1)) }
            }
        }
        Card(title: "Spazio") {
            Line(label: "Modelli installati", value: ByteCountFormatter.string(fromByteCount: store.installedBytes, countStyle: .file))
            Button("Mostra nel Finder") {
                try? FileManager.default.createDirectory(at: store.directory, withIntermediateDirectories: true)
                NSWorkspace.shared.activateFileViewerSelecting([store.directory])
            }
        }
    }
}

private struct ModelRow: View {
    let store: ModelStore
    let spec: ModelSpec

    var body: some View {
        let st = store.state(spec)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(spec.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(DS.Palette.textPrimary)
                if spec.recommended { Text("consigliato").font(DS.Typeface.caption).foregroundStyle(DS.Palette.cyan) }
                Spacer()
                Text(ByteCountFormatter.string(fromByteCount: spec.bytes, countStyle: .file)).font(DS.Typeface.metric).foregroundStyle(DS.Palette.textSecondary)
            }
            Text(spec.note + " · " + spec.file).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            switch st {
            case .absent:
                Button("Scarica") { store.download(spec) }
            case .downloading(let got, let total):
                ProgressView(value: Double(got), total: Double(max(total, 1)))
                HStack {
                    Text("\(ByteCountFormatter.string(fromByteCount: got, countStyle: .file)) di \(ByteCountFormatter.string(fromByteCount: total, countStyle: .file))")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    Spacer()
                    Button("Pausa") { store.pause(spec) }
                    Button("Annulla", role: .destructive) { store.cancel(spec) }
                }
            case .verifying:
                HStack {
                    ProgressView().controlSize(.small); Text("Verifica dell'impronta SHA-256…").font(DS.Typeface.caption)
                }
            case .installed:
                HStack {
                    Label("Installato e verificato", systemImage: "checkmark.seal").font(DS.Typeface.caption).foregroundStyle(DS.Palette.cyan)
                    Spacer()
                    Button("Rimuovi", role: .destructive) { store.remove(spec) }
                }
            case .failed(let why):
                Note(text: why)
                Button("Riprova") { store.download(spec) }
            }
        }
    }
}

private struct DataPane: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel
    @State private var confirmErase = false
    @State private var exportNote: String?

    var body: some View {
        Card(title: "I tuoi dati", footer: "Tutto resta sul tuo Mac, cifrato a riposo. L'esportazione contiene le memorie con provenienza e cronologia; non copre backup già esistenti.") {
            Line(label: "Cartella dei dati", value: setup.runtime.paths.support.path)
            HStack {
                Button("Esporta le memorie…") { Task { await export() } }
                Button("Mostra nel Finder") { NSWorkspace.shared.activateFileViewerSelecting([setup.runtime.paths.support]) }
                    .disabled(!setup.runtime.isBundled)
            }
            Note(text: exportNote)
        }
        Card(
            title: "Zona pericolosa",
            footer: "Cancella database, memorie, chiavi di cifratura, log e la chiave del modello. Non si può annullare: senza le chiavi i backup esistenti non sono più leggibili."
        ) {
            Button("Elimina tutti i dati e chiudi JARVIS…", role: .destructive) { confirmErase = true }
                .disabled(!setup.runtime.isBundled || setup.engineBusy)
        }
        .confirmationDialog("Eliminare definitivamente tutti i dati di JARVIS?", isPresented: $confirmErase) {
            Button("Elimina tutto", role: .destructive) { Task { await setup.eraseEverythingAndQuit() } }
        } message: {
            Text("L'operazione è permanente.")
        }
    }

    private func export() async {
        guard let r = await model.exportMemories() else { exportNote = model.controlNote; return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "jarvis-memorie.json"
        guard panel.runModal() == .OK, let url = panel.url else { exportNote = "Esportazione annullata."; return }
        do {
            try Data(r.json.utf8).write(to: url, options: [.atomic, .completeFileProtection])
            exportNote = "Salvato in \(url.path). \(r.disclosure)"
        } catch { exportNote = "Impossibile scrivere il file: \(error.localizedDescription)" }
    }
}

private struct AboutPane: View {
    let model: DashboardViewModel
    var body: some View {
        Card(title: "JARVIS") {
            Line(label: "Versione", value: DashboardHeaderView.version)
            Line(label: "Identità", value: "proprietario locale (utente macOS)")
            Line(label: "Firma", value: "ad-hoc, non notarizzata")
        }
        UpdateCard()
        Card(title: "Documenti inclusi nell'app", footer: "SBOM, licenze di terze parti, guida e registro dei rischi della release.") {
            Button("Apri la cartella dei documenti") {
                if let u = Bundle.main.resourceURL?.appendingPathComponent("legal") { NSWorkspace.shared.open(u) }
            }
            Button("Pagina delle release su GitHub") {
                if let u = URL(string: "https://github.com/xX-VyrnCore-Xx/JARVIS-AGENT/releases") { NSWorkspace.shared.open(u) }
            }
        }
    }
}

/// Opt-in access for other devices: the Core listens on ONE private address of this Mac with mutual TLS and pinned
/// certificates; only a device that redeems a one-time code can call anything, and it can be revoked in Sicurezza.
private struct RemotePane: View {
    @Bindable var setup: SetupModel
    @Bindable var model: DashboardViewModel
    @State private var address = ""
    @State private var port = 7443
    @State private var deviceName = ""
    @State private var code: String?
    @State private var addresses: [String] = []

    /// 100.64.0.0/10 is the carrier-grade NAT range Tailscale assigns to its nodes.
    private static func isTailnet(_ ip: String) -> Bool {
        let o = ip.split(separator: ".").compactMap { Int($0) }
        return o.count == 4 && o[0] == 100 && (64...127).contains(o[1])
    }

    private static func label(_ ip: String) -> String { isTailnet(ip) ? "\(ip)  (Tailscale)" : ip }

    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            Text(
                "Di serie il Core ascolta solo su questo Mac. Qui puoi aprire una porta su un solo indirizzo di rete privata: la connessione è cifrata (TLS 1.3) e riconosce solo i dispositivi che abbini con un codice monouso. Non viene mai aperto un indirizzo pubblico."
            )
            .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            if !setup.runtime.isBundled {
                Text("Build di sviluppo: il motore non è gestito dall'app, quindi il listener si configura da riga di comando.").font(DS.Typeface.body).foregroundStyle(DS.Palette.warning)
            } else if addresses.isEmpty {
                Text("Nessuna rete privata attiva su questo Mac: collega il Wi-Fi o la rete locale.").font(DS.Typeface.body).foregroundStyle(DS.Palette.warning)
            } else {
                Picker("Indirizzo", selection: $address) { ForEach(addresses, id: \.self) { Text(Self.label($0)).tag($0) } }.frame(maxWidth: 320)
                if addresses.contains(where: Self.isTailnet) {
                    Text("Gli indirizzi 100.x sono della tua rete Tailscale: scegline uno per usare JARVIS da altri dispositivi della tailnet, senza esporre nulla su Internet.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
                Stepper("Porta: \(port)", value: $port, in: 1024...65535).frame(maxWidth: 320)
                HStack {
                    if setup.state.remoteEnabled {
                        KeyValueRow(key: "Stato", value: "attivo su \(setup.state.remoteAddress ?? "?"):\(setup.state.remotePort)", tone: .ok)
                        Button("Spegni") { Task { await setup.applyRemote(enabled: false, address: address, port: port) } }.disabled(setup.engineBusy)
                    }
                    Button(setup.state.remoteEnabled ? "Applica e riavvia" : "Attiva e riavvia il motore") {
                        Task { await setup.applyRemote(enabled: true, address: address, port: port) }
                    }.disabled(setup.engineBusy || address.isEmpty)
                }
            }
            if let note = setup.settingsNote { Text(note).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary) }
            deviceRequests
            if setup.state.remoteEnabled, let fp = setup.remoteFingerprint {
                Text("Impronta del Core (confrontala sul nuovo dispositivo prima di fidarti)").font(DS.Typeface.title).padding(.top, DS.Space.s)
                Text(fp).font(DS.Typeface.metric).textSelection(.enabled)
                Text("Abbina un dispositivo").font(DS.Typeface.title).padding(.top, DS.Space.s)
                HStack {
                    TextField("Nome del dispositivo (lettere, numeri, trattino)", text: $deviceName).textFieldStyle(.roundedBorder).frame(maxWidth: 320)
                    Button("Crea codice monouso") {
                        let name = deviceName.trimmingCharacters(in: .whitespaces)
                        Task { code = await model.createPairingCode(device: name) }
                    }.disabled(deviceName.trimmingCharacters(in: .whitespaces).range(of: "^[A-Za-z0-9._-]{2,64}$", options: .regularExpression) == nil)
                }
                HStack {
                    Button("Codice per sincronizzare il Core Windows") {
                        Task { code = await model.createPairingCode(device: "sync", principal: "sync-peer") }
                    }
                    Text("Memoria e personalizzazione si allineano tra i due Core; segreti e approvazioni restano su ciascuna macchina.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
                if let code {
                    Text(code).font(.system(size: 22, weight: .medium, design: .monospaced)).textSelection(.enabled)
                    Text("Vale 5 minuti e una sola volta. Inseriscilo sul nuovo dispositivo insieme all'impronta qui sopra; poi lo trovi in Sicurezza, dove puoi revocarlo.")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    Button("Nascondi") { self.code = nil }
                }
            }
        }
        .onAppear {
            addresses = SetupModel.localAddresses()
            address = setup.state.remoteAddress ?? addresses.first ?? ""
            port = setup.state.remotePort
            setup.loadRemoteFingerprint()
        }
    }
}

extension RemotePane {
    /// Settings that a paired device (Windows) asked for. Nothing is applied until the owner approves it here.
    @ViewBuilder fileprivate var deviceRequests: some View {
        if !setup.deviceRequests.isEmpty {
            Text("Richieste dai dispositivi abbinati").font(DS.Typeface.title).padding(.top, DS.Space.s)
            ForEach(setup.deviceRequests) { r in
                VStack(alignment: .leading, spacing: DS.Space.s) {
                    Text(r.summary).font(DS.Typeface.body)
                    HStack {
                        Button("Approva") { Task { await setup.approve(r) } }.disabled(setup.engineBusy)
                        Button("Rifiuta", role: .destructive) { setup.reject(r) }
                    }
                }
            }
            Text("Il Core non applica nulla da solo: ogni richiesta resta qui finché non decidi.")
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        }
    }
}

/// Updates straight from the GitHub repository (public: a manual check needs no token; the automatic check needs an optional one).
private struct UpdateCard: View {
    @State private var updates = UpdateModel.shared
    @State private var token = ""

    var body: some View {
        Card(
            title: "Aggiornamenti",
            footer:
                "L'app scarica la release da GitHub, controlla dimensione, SHA-256, firma e identità, sostituisce se stessa e si riapre. I tuoi dati non si toccano. Il controllo manuale non richiede nulla; il controllo automatico ogni sei ore parte solo se salvi un token di sola lettura (facoltativo, resta nel Portachiavi)."
        ) {
            Line(label: "Versione installata", value: UpdateModel.current)
            switch updates.phase {
            case .idle: EmptyView()
            case .checking: Text("Controllo in corso…").font(DS.Typeface.body)
            case .upToDate: Text("Hai già l'ultima versione.").font(DS.Typeface.body).foregroundStyle(DS.Palette.success)
            case .available(let r):
                Text("Disponibile: JARVIS \(r.version) (\(r.size / 1_048_576) MB)").font(DS.Typeface.title)
                Button("Scarica e installa") { Task { await updates.install() } }.buttonStyle(.borderedProminent).tint(DS.Palette.blue)
            case .working(let m):
                HStack {
                    ProgressView().controlSize(.small); Text(m).font(DS.Typeface.body)
                }
            case .failed(let m): Text(m).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("Controlla ora") { Task { await updates.check() } }
                if updates.hasToken { Button("Rimuovi il token") { updates.removeToken() } }
            }
            if !updates.hasToken {
                SecureField("Token GitHub (facoltativo, per il controllo automatico)", text: $token).textFieldStyle(.roundedBorder)
                Button("Salva nel Portachiavi") {
                    updates.saveToken(token); token = ""
                }.disabled(token.count < 20)
            }
        }
    }
}

extension VoicePane {
    private var xttsFile: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("JARVIS/xtts.json")
    }

    fileprivate func saveXtts() {
        let token = xttsToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let port = Int(xttsPort.trimmingCharacters(in: .whitespaces)), (1024...65535).contains(port) else {
            xttsNote = "La porta deve essere tra 1024 e 65535."; return
        }
        do {
            try FileManager.default.createDirectory(at: xttsFile.deletingLastPathComponent(), withIntermediateDirectories: true)
            let data = try JSONSerialization.data(withJSONObject: ["token": token, "port": port])
            FileManager.default.createFile(atPath: xttsFile.path, contents: data, attributes: [.posixPermissions: 0o600])
            xttsToken = ""
            xttsNote = "Salvato. Da ora JARVIS prova XTTS e, se non risponde, usa la voce di sistema."
        } catch {
            xttsNote = "Non riuscito: \(error.localizedDescription)"
        }
    }

    fileprivate func removeXtts() {
        try? FileManager.default.removeItem(at: xttsFile)
        xttsNote = "Configurazione XTTS rimossa."
    }
}
