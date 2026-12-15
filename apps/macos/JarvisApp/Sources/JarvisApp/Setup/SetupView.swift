import SwiftUI

/// First-run wizard: welcome → local engine → voice → optional AI provider → ready.
struct SetupView: View {
    @Bindable var model: SetupModel

    var body: some View {
        GeometryReader { geo in
            ZStack {
                FuturisticBackgroundView(coreCenter: CGPoint(x: geo.size.width / 2, y: geo.size.height * 0.3), coreSize: 420, glow: 0.35, animated: false)
                VStack(spacing: DS.Space.xl) {
                    Image(nsImage: NSApp.applicationIconImage)
                        .resizable().frame(width: 84, height: 84)
                        .shadow(color: DS.Palette.cyan.opacity(0.45), radius: 18)
                    progress
                    Group {
                        switch model.step {
                        case .welcome: welcome
                        case .engine: engine
                        case .voice: voice
                        case .provider: provider
                        case .ready: ready
                        }
                    }
                    .frame(maxWidth: 460)
                    .transition(.opacity)
                }
                .padding(DS.Space.xxl)
                .animation(DS.Motion.smooth, value: model.step)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(minWidth: 720, minHeight: 640)
    }

    private var progress: some View {
        HStack(spacing: 8) {
            ForEach(SetupStep.allCases, id: \.rawValue) { s in
                Capsule().fill(s.rawValue <= model.step.rawValue ? DS.Palette.cyan : DS.Palette.elevated)
                    .frame(width: s == model.step ? 34 : 14, height: 5)
            }
        }
        .accessibilityLabel("Passo \(model.step.rawValue + 1) di \(SetupStep.allCases.count)")
    }

    private func title(_ t: String, _ sub: String) -> some View {
        VStack(spacing: 8) {
            Text(t).font(.system(size: 24, weight: .light)).foregroundStyle(DS.Palette.textPrimary)
            Text(sub).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary).multilineTextAlignment(.center)
        }
    }

    private func buttons(back: Bool = true, primary: String, enabled: Bool = true, action: @escaping () -> Void) -> some View {
        HStack {
            if back { Button("Indietro") { model.back() }.buttonStyle(.plain).foregroundStyle(DS.Palette.textSecondary) }
            Spacer()
            Button(action: action) { Text(primary).frame(minWidth: 120) }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue).controlSize(.large).disabled(!enabled)
                .keyboardShortcut(.defaultAction)
        }
    }

    private func bullet(_ symbol: String, _ head: String, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol).foregroundStyle(DS.Palette.cyan).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(head).font(DS.Typeface.title).foregroundStyle(DS.Palette.textPrimary)
                Text(text).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            Spacer(minLength: 0)
        }
    }

    private var welcome: some View {
        VStack(spacing: DS.Space.xl) {
            title("Benvenuto in JARVIS", "Un assistente personale che vive sul tuo Mac. Preparo tutto in pochi passi.")
            VStack(alignment: .leading, spacing: DS.Space.l) {
                bullet("lock.shield", "Privato per progettazione", "Database, memoria e chiavi restano sul tuo Mac, cifrati a riposo.")
                bullet("hand.raised", "Decidi tu", "Nulla di distruttivo accade senza la tua approvazione esplicita.")
                bullet("dollarsign.circle", "Gratuito", "Nessun abbonamento. I servizi esterni sono opzionali e spenti di default.")
            }
            .padding(DS.Space.l)
            .background(DS.Palette.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: DS.Radius.panel))
            buttons(back: false, primary: "Inizia") { model.next() }
            if model.runtime.isBundled && model.runtime.isFreshInstall {
                DisclosureGroup("Ho già JARVIS su un altro Mac", isExpanded: $model.showRestore) {
                    VStack(alignment: .leading, spacing: DS.Space.s) {
                        Text("Ripristina i tuoi dati da un backup creato in Impostazioni → Dati e privacy.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                        HStack {
                            Button("Scegli il file…") { model.chooseRestoreFile() }
                            Text(model.restoreFile?.lastPathComponent ?? "nessun file").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                        }
                        SecureField("Password del backup", text: $model.restorePassphrase).textFieldStyle(.roundedBorder)
                        Button {
                            Task { await model.restoreFromBackup() }
                        } label: {
                            if model.restoring { ProgressView().controlSize(.small) } else { Text("Ripristina") }
                        }
                        .disabled(model.restoring || model.restoreFile == nil || model.restorePassphrase.isEmpty)
                        if let n = model.restoreNote { Text(n).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning).fixedSize(horizontal: false, vertical: true) }
                    }
                    .padding(.top, DS.Space.s)
                }
                .font(DS.Typeface.caption).frame(maxWidth: 420)
            }
        }
    }

    private var engine: some View {
        VStack(spacing: DS.Space.xl) {
            title("Motore locale", "Creo il database privato e le chiavi di cifratura su questo Mac, poi avvio il Core.")
            VStack(spacing: DS.Space.m) {
                switch model.engine {
                case .idle:
                    Text("Verrà usata la cartella \(model.runtime.paths.support.path).").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                case .working(let m):
                    HStack {
                        ProgressView().controlSize(.small); Text(m).font(DS.Typeface.body).foregroundStyle(DS.Palette.textPrimary)
                    }
                case .done:
                    Label("Motore avviato e verificato", systemImage: "checkmark.circle.fill").foregroundStyle(DS.Palette.success)
                case .failed(let m):
                    VStack(spacing: 6) {
                        Label("Impossibile completare", systemImage: "exclamationmark.triangle.fill").foregroundStyle(DS.Palette.error)
                        Text(m).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).textSelection(.enabled)
                    }
                }
            }
            .frame(maxWidth: .infinity, minHeight: 90)
            .padding(DS.Space.l)
            .background(DS.Palette.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: DS.Radius.panel))
            switch model.engine {
            case .done: buttons(primary: "Continua") { model.next() }
            case .working: buttons(primary: "Attendi…", enabled: false) {}
            case .idle, .failed: buttons(primary: model.engine == .idle ? "Prepara" : "Riprova") { Task { await model.prepareEngine() } }
            }
        }
    }

    private var voice: some View {
        VStack(spacing: DS.Space.xl) {
            title("Voce", "JARVIS misura il livello del microfono per mostrare che ti ascolta. L'audio non viene registrato né inviato.")
            VStack(spacing: DS.Space.m) {
                switch model.micAccess {
                case .authorized: Label("Microfono autorizzato", systemImage: "mic.fill").foregroundStyle(DS.Palette.success)
                case .denied, .restricted:
                    Label("Accesso negato", systemImage: "mic.slash.fill").foregroundStyle(DS.Palette.warning)
                    Button("Apri Impostazioni di Sistema") { model.openMicrophoneSettings() }
                case .noInputDevice: Label("Nessun microfono rilevato", systemImage: "mic.slash").foregroundStyle(DS.Palette.warning)
                case .notDetermined:
                    Button {
                        Task { await model.requestMicrophone() }
                    } label: {
                        Label("Consenti il microfono", systemImage: "mic")
                    }
                    .buttonStyle(.bordered).controlSize(.large)
                }
                Text("Puoi saltare questo passo: la chat funziona anche senza voce.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            .frame(maxWidth: .infinity, minHeight: 90)
            .padding(DS.Space.l)
            .background(DS.Palette.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: DS.Radius.panel))
            buttons(primary: model.micAccess == .authorized ? "Continua" : "Salta") { model.next() }
        }
    }

    private var provider: some View {
        VStack(spacing: DS.Space.xl) {
            title("Modello di linguaggio (opzionale)", "Senza chiave JARVIS risponde solo con le funzioni locali. Con una chiave NVIDIA NIM può conversare.")
            VStack(alignment: .leading, spacing: DS.Space.m) {
                SecureField("Chiave API NVIDIA NIM", text: $model.nimKey).textFieldStyle(.roundedBorder)
                Toggle(isOn: $model.nimAccepted) {
                    Text(
                        "Capisco che le richieste inviate al modello escono dal mio Mac e sono soggette all'informativa del provider (NVIDIA). Sono ridotte al minimo e non includono dati classificati come sensibili."
                    )
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
                Text("La chiave viene salvata in un file privato (permessi 0600) sul tuo Mac e non compare mai nei log.")
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            .padding(DS.Space.l)
            .background(DS.Palette.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: DS.Radius.panel))
            HStack {
                Button("Indietro") { model.back() }.buttonStyle(.plain).foregroundStyle(DS.Palette.textSecondary)
                Spacer()
                Button("Salta") { model.next() }.buttonStyle(.bordered).controlSize(.large)
                Button("Salva e continua") {
                    Task {
                        await model.saveProvider(); model.next()
                    }
                }
                .buttonStyle(.borderedProminent).tint(DS.Palette.blue).controlSize(.large).disabled(!model.canUseProvider)
            }
        }
    }

    private var ready: some View {
        VStack(spacing: DS.Space.xl) {
            title("Tutto pronto", "JARVIS è attivo. Puoi cambiare queste scelte in qualsiasi momento.")
            VStack(alignment: .leading, spacing: DS.Space.m) {
                Label("Database e Core locali in funzione", systemImage: "checkmark.circle.fill").foregroundStyle(DS.Palette.success)
                Label(model.micAccess == .authorized ? "Microfono autorizzato" : "Voce non attiva", systemImage: model.micAccess == .authorized ? "checkmark.circle.fill" : "minus.circle")
                    .foregroundStyle(model.micAccess == .authorized ? DS.Palette.success : DS.Palette.neutral)
                Label(model.state.nimEnabled ? "Modello NVIDIA NIM collegato" : "Solo funzioni locali", systemImage: model.state.nimEnabled ? "checkmark.circle.fill" : "minus.circle")
                    .foregroundStyle(model.state.nimEnabled ? DS.Palette.success : DS.Palette.neutral)
            }
            .font(DS.Typeface.body)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(DS.Space.l)
            .background(DS.Palette.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: DS.Radius.panel))
            buttons(back: false, primary: "Apri JARVIS") { model.finish() }
        }
    }
}

/// Shown while the engine starts on later launches, or when it cannot start.
struct EngineStatusView: View {
    @Bindable var model: SetupModel
    var body: some View {
        GeometryReader { geo in
            ZStack {
                FuturisticBackgroundView(coreCenter: CGPoint(x: geo.size.width / 2, y: geo.size.height / 2), coreSize: 420, glow: 0.3, animated: false)
                VStack(spacing: DS.Space.l) {
                    Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 96, height: 96)
                    if case .failed(let m) = model.mode {
                        Label("Il motore locale non è partito", systemImage: "exclamationmark.triangle.fill").foregroundStyle(DS.Palette.error)
                        Text(m).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).textSelection(.enabled).frame(maxWidth: 480)
                        Button("Riprova") { Task { await model.startEngine() } }.buttonStyle(.borderedProminent).tint(DS.Palette.blue)
                    } else {
                        ProgressView()
                        Text("Avvio del motore locale…").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(minWidth: 720, minHeight: 480)
    }
}
