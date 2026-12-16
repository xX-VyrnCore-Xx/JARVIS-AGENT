import SwiftUI

/// Goals the owner sets and the schedules that start them. A goal needs a description, measurable criteria, the actions it may
/// use and a budget of runs; nothing starts before the owner approves it, and the kill switch stops every autonomous start.
struct GoalsView: View {
    let model: DashboardViewModel
    @State private var creating = false
    @State private var description = ""
    @State private var criteria = ""
    @State private var actions: Set<String> = ["tool.fs.tree"]
    @State private var budget = 5
    @State private var scheduling: GoalRow?
    @State private var steps: [StepSpec] = []
    @State private var stepTool = "fs.tree"
    @State private var stepArg = "."
    @State private var stepCriterion = ""

    private static let choices: [(String, String)] = [
        ("tool.fs.tree", "Vedere la struttura dei file"), ("tool.fs.list", "Elencare cartelle"), ("tool.fs.search", "Cercare nei file"),
        ("tool.fs.read", "Leggere file"), ("tool.time.now", "Leggere l'ora"), ("tool.calc.eval", "Fare calcoli"),
    ]

    var body: some View {
        GlassPanel(title: "Obiettivi e automazioni", symbol: "target") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    killSwitch
                    levelsCard
                    limitsCard
                    if let n = model.panelNote { Text(n).font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
                    HStack {
                        Text("Obiettivi").font(DS.Typeface.title)
                        Spacer()
                        Button(creating ? "Annulla" : "Nuovo obiettivo") { creating.toggle() }
                    }
                    if creating { form }
                    if model.goalRows.isEmpty, !creating {
                        Text("Nessun obiettivo. Un obiettivo è un risultato misurabile che JARVIS può perseguire entro limiti che decidi tu.")
                            .font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    ForEach(model.goalRows) { g in card(g) }
                    Text("Automazioni").font(DS.Typeface.title).padding(.top, DS.Space.s)
                    if model.triggerRows.isEmpty {
                        Text("Nessuna automazione. Approva un obiettivo e programmalo («Programma…»).").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                    }
                    ForEach(model.triggerRows) { t in trigger(t) }
                    Text(
                        "Quando una programmazione scatta, il Core esegue da solo i passi dell'obiettivo, uno dopo l'altro, solo se lo strumento è «Autonomo» e solo in sola lettura. Si ferma al primo passo che fallisce o che non può partire, rispetta budget, orari di silenzio, limite giornaliero e interruttore, e un criterio collegato a un passo viene confermato solo da ciò che il Core ha osservato."
                    )
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 820, maxHeight: .infinity).frame(maxWidth: .infinity)
        .task { await model.loadGoals() }
        .sheet(item: $scheduling) { g in ScheduleSheet(model: model, goal: g) }
    }

    private var killSwitch: some View {
        let a = model.autonomyInfo
        return HStack(spacing: 10) {
            StatusDot(tone: a?.suspended == true ? .failure : .ok)
            VStack(alignment: .leading, spacing: 2) {
                Text(a?.suspended == true ? "Autonomia sospesa" : "Autonomia attiva").font(DS.Typeface.title)
                if let a {
                    Text("Avvii nelle ultime 24 ore: \(a.starts24h) su \(a.maxPerDay) · contemporanei max \(a.maxConcurrent)").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
            }
            Spacer()
            if a?.suspended == true {
                Button("Riprendi") { Task { await model.switchAutonomy(suspend: false) } }
            } else {
                Button("Sospendi tutto") { Task { await model.switchAutonomy(suspend: true) } }.tint(DS.Tone.failure.color)
            }
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private var limitsCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Limiti dell'autonomia").font(DS.Typeface.title)
            if let a = model.autonomyInfo {
                let quiet = a.quietStart != a.quietEnd
                Toggle(
                    "Orari di silenzio (nessun avvio automatico)",
                    isOn: Binding(
                        get: { quiet },
                        set: { on in
                            var p = a; p.quietStart = on ? 22 * 60 : 0; p.quietEnd = on ? 7 * 60 : 0; p.tzOffsetMin = TimeZone.current.secondsFromGMT() / 60
                            Task { await model.setPolicy(p) }
                        }))
                if quiet {
                    HStack {
                        DatePicker(
                            "Dalle",
                            selection: Binding(
                                get: { Self.date(a.quietStart) },
                                set: { d in
                                    var p = a; p.quietStart = Self.minutes(d); Task { await model.setPolicy(p) }
                                }), displayedComponents: .hourAndMinute)
                        DatePicker(
                            "alle",
                            selection: Binding(
                                get: { Self.date(a.quietEnd) },
                                set: { d in
                                    var p = a; p.quietEnd = Self.minutes(d); Task { await model.setPolicy(p) }
                                }), displayedComponents: .hourAndMinute)
                    }
                }
                Stepper(
                    "Avvii al giorno: \(a.maxPerDay)",
                    value: Binding(
                        get: { a.maxPerDay },
                        set: { v in
                            var p = a; p.maxPerDay = v; Task { await model.setPolicy(p) }
                        }), in: 1...200)
                Stepper(
                    "Contemporanei: \(a.maxConcurrent)",
                    value: Binding(
                        get: { a.maxConcurrent },
                        set: { v in
                            var p = a; p.maxConcurrent = v; Task { await model.setPolicy(p) }
                        }), in: 1...8)
                Stepper(
                    "Durata massima di un avvio: \(a.maxSeconds / 60) min",
                    value: Binding(
                        get: { a.maxSeconds / 60 },
                        set: { v in
                            var p = a; p.maxSeconds = v * 60; Task { await model.setPolicy(p) }
                        }), in: 1...60)
            }
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private static func date(_ minutes: Int) -> Date { Calendar.current.date(bySettingHour: minutes / 60, minute: minutes % 60, second: 0, of: .now) ?? .now }
    private static func minutes(_ d: Date) -> Int { let c = Calendar.current.dateComponents([.hour, .minute], from: d); return (c.hour ?? 0) * 60 + (c.minute ?? 0) }

    private var levelsCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Quanta autonomia concedi a ogni strumento").font(DS.Typeface.title)
            Text("Un passo programmato parte da solo solo se lo strumento è almeno «Autonomo». Sono ammessi soltanto strumenti di sola lettura: una scrittura non può mai essere autonoma.")
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            ForEach(model.autonomyInfo?.levels ?? []) { l in
                HStack {
                    Text(l.id.replacingOccurrences(of: "tool.", with: "")).font(DS.Typeface.body)
                    Spacer()
                    Picker("", selection: Binding(get: { min(l.level, 3) }, set: { v in Task { await model.setLevel(l.id, v) } })) {
                        Text("Osserva").tag(0); Text("Suggerisci").tag(1); Text("Chiedi").tag(2); Text("Autonomo").tag(3)
                    }.labelsHidden().frame(width: 150)
                }
            }
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private static let stepTools: [(String, String, String)] = [
        ("fs.tree", "Struttura dei file", "path"), ("fs.list", "Elenco di una cartella", "path"), ("fs.search", "Cerca testo nei file", "query"),
        ("fs.read", "Leggi un file", "path"), ("time.now", "Ora locale", ""), ("calc.eval", "Calcolo", "expression"),
    ]

    private var stepsEditor: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Passi eseguiti in autonomia (fissi dopo la creazione)").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            ForEach(Array(steps.enumerated()), id: \.element.id) { i, st in
                HStack {
                    Text("\(i + 1). \(st.tool) \(st.args.values.joined(separator: " "))" + (st.criterion.isEmpty ? "" : " → \(st.criterion)")).font(DS.Typeface.body)
                    Spacer()
                    Button("Togli") { steps.remove(at: i) }.controlSize(.small)
                }
            }
            HStack {
                Picker("", selection: $stepTool) { ForEach(Self.stepTools, id: \.0) { Text($0.1).tag($0.0) } }.labelsHidden().frame(width: 190)
                if let field = Self.stepTools.first(where: { $0.0 == stepTool })?.2, !field.isEmpty {
                    TextField(field == "path" ? "percorso (. = tutta la cartella)" : field == "query" ? "testo da cercare" : "espressione", text: $stepArg).textFieldStyle(.roundedBorder)
                }
                Picker("", selection: $stepCriterion) {
                    Text("nessun criterio").tag("")
                    ForEach(Array(criteria.split(separator: "\n").enumerated()), id: \.offset) { i, _ in Text("conferma c\(i + 1)").tag("c\(i + 1)") }
                }.labelsHidden().frame(width: 150)
                Button("Aggiungi") {
                    guard steps.count < 8, let spec = Self.stepTools.first(where: { $0.0 == stepTool }) else { return }
                    steps.append(StepSpec(tool: stepTool, args: spec.2.isEmpty ? [:] : [spec.2: stepArg], criterion: stepCriterion))
                    actions.insert("tool.\(stepTool)")
                }
            }
        }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("Cosa vuoi ottenere", text: $description).textFieldStyle(.roundedBorder)
            Text("Criteri misurabili, uno per riga").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            TextEditor(text: $criteria).font(DS.Typeface.body).frame(height: 70).scrollContentBackground(.hidden)
                .background(RoundedRectangle(cornerRadius: 6).fill(DS.Palette.surface))
            Text("Azioni consentite").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            ForEach(Self.choices, id: \.0) { c in
                Toggle(c.1, isOn: Binding(get: { actions.contains(c.0) }, set: { if $0 { actions.insert(c.0) } else { actions.remove(c.0) } }))
            }
            stepsEditor
            Stepper("Avvii consentiti: \(budget)", value: $budget, in: 1...100)
            Button("Crea bozza") {
                let list = criteria.split(separator: "\n").map(String.init)
                Task {
                    if await model.createGoal(description: description, criteria: list, actions: Array(actions), budget: budget, priority: 3, steps: steps) {
                        description = ""; criteria = ""; steps = []; creating = false
                    }
                }
            }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private func card(_ g: GoalRow) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                StatusDot(tone: tone(g.state))
                Text(g.description).font(DS.Typeface.title).lineLimit(2)
                Spacer()
                Text(label(g.state)).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            KeyValueRow(key: "Criteri verificati", value: "\(g.met) su \(g.total)")
            KeyValueRow(key: "Avvii", value: "\(g.runsStarted) su \(g.budgetRuns)")
            KeyValueRow(key: "Azioni", value: g.actions.map { $0.replacingOccurrences(of: "tool.", with: "") }.joined(separator: ", "))
            if !g.steps.isEmpty {
                ForEach(g.steps) { st in
                    let low = (model.autonomyInfo?.levels.first { $0.id == "tool.\(st.tool)" }?.level ?? 0) < 3
                    Text("Passo \(st.id): \(st.tool) \(st.args)" + (low ? " — livello troppo basso: non partirà" : "")).font(DS.Typeface.caption)
                        .foregroundStyle(low ? DS.Palette.warning : DS.Palette.textSecondary)
                }
            }
            ForEach(g.results.prefix(4)) { r in
                HStack(alignment: .top, spacing: 6) {
                    StatusDot(tone: r.state == "SUCCEEDED" ? .ok : r.state == "HELD" ? .warning : .failure)
                    Text(
                        "\(Date(timeIntervalSince1970: TimeInterval(r.at)).formatted(date: .omitted, time: .shortened)) · \(r.tool): \(r.state == "SUCCEEDED" ? "riuscito" : r.state == "HELD" ? "trattenuto" : "fallito") — \(r.detail.prefix(140))"
                    )
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).lineLimit(2)
                }
            }
            if g.needsReview { Text("In attesa della tua revisione.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning) }
            if g.state == "ACTIVE" || g.state == "APPROVED" || g.state == "PAUSED" {
                ForEach(Array(g.criteria.enumerated()), id: \.offset) { i, c in
                    HStack {
                        Text(c).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                        Spacer()
                        Button("Confermato") { Task { await model.attest(goal: g, key: String(c.prefix(while: { $0 != ":" })), ok: true) } }.controlSize(.small)
                    }
                }
            }
            HStack {
                switch g.state {
                case "DRAFT": Button("Approva") { Task { await model.move(goal: g, to: "approved") } }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
                case "APPROVED": Button("Attiva") { Task { await model.move(goal: g, to: "active") } }
                case "ACTIVE": Button("Metti in pausa") { Task { await model.move(goal: g, to: "paused") } }; Button("Concludi") { Task { await model.move(goal: g, to: "completed") } }
                case "PAUSED": Button("Riprendi") { Task { await model.move(goal: g, to: "active") } }
                default: EmptyView()
                }
                if g.state == "APPROVED" || g.state == "ACTIVE" { Button("Programma…") { scheduling = g } }
                if g.state == "ACTIVE" && !g.steps.isEmpty { Button("Esegui ora") { Task { await model.runNow(goal: g) } } }
                if !["COMPLETED", "CANCELLED", "FAILED"].contains(g.state) { Button("Annulla obiettivo", role: .destructive) { Task { await model.move(goal: g, to: "cancelled") } } }
            }
        }
        .padding(DS.Space.m)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private func trigger(_ t: TriggerRow) -> some View {
        HStack(spacing: 8) {
            StatusDot(tone: t.enabled ? .ok : .unavailable)
            VStack(alignment: .leading, spacing: 2) {
                Text(t.goal).font(DS.Typeface.body).lineLimit(1)
                Text(
                    when(t) + " · avvii registrati: \(t.fires)"
                        + (t.lastFire > 0 ? " · ultimo " + Date(timeIntervalSince1970: TimeInterval(t.lastFire)).formatted(date: .abbreviated, time: .shortened) : "")
                )
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            Spacer()
            Toggle("", isOn: Binding(get: { t.enabled }, set: { v in Task { await model.set(trigger: t, enabled: v) } })).labelsHidden()
        }
        .padding(DS.Space.s)
        .background(RoundedRectangle(cornerRadius: DS.Radius.control).fill(DS.Palette.surface.opacity(0.6)))
    }

    private func when(_ t: TriggerRow) -> String {
        if t.kind == "event" { return "quando un file cambia" }
        if t.kind == "daily" { return String(format: "ogni giorno alle %02d:%02d", t.arg / 60, t.arg % 60) }
        return t.arg % 3600 == 0 ? "ogni \(t.arg / 3600) h" : "ogni \(t.arg / 60) min"
    }
    private func tone(_ s: String) -> DS.Tone {
        switch s {
        case "ACTIVE": .ok
        case "APPROVED", "DRAFT", "PAUSED": .working
        case "FAILED": .failure
        default: .unavailable
        }
    }
    private func label(_ s: String) -> String {
        ["DRAFT": "bozza", "APPROVED": "approvato", "ACTIVE": "attivo", "PAUSED": "in pausa", "COMPLETED": "concluso", "FAILED": "fallito", "CANCELLED": "annullato"][s] ?? s
    }
}

private struct ScheduleSheet: View {
    let model: DashboardViewModel
    let goal: GoalRow
    @Environment(\.dismiss) private var dismiss
    @State private var mode = 0  // 0 giorno, 1 ogni N ore, 2 file cambiato
    @State private var folder = ""
    @State private var time = Calendar.current.date(bySettingHour: 9, minute: 0, second: 0, of: .now) ?? .now
    @State private var hours = 6

    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            Text("Programma «\(goal.description)»").font(DS.Typeface.title).lineLimit(2)
            Picker("", selection: $mode) {
                Text("Ogni giorno").tag(0); Text("Ogni N ore").tag(1); Text("Se un file cambia").tag(2)
            }.pickerStyle(.segmented).labelsHidden()
            if mode == 0 {
                DatePicker("Ora", selection: $time, displayedComponents: .hourAndMinute)
            } else if mode == 1 {
                Stepper("Ogni \(hours) ore", value: $hours, in: 1...24)
            } else {
                TextField("Cartella dello spazio di lavoro (vuoto = qualsiasi)", text: $folder).textFieldStyle(.roundedBorder)
                Text("Il Core controlla lo spazio di lavoro ogni pochi secondi; un file nuovo o modificato in quella cartella avvia l'obiettivo, al massimo una volta al minuto.")
                    .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            }
            Text("Valida 90 giorni. Mai più di una volta al minuto; il Core rispetta budget e interruttore.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            HStack {
                Spacer()
                Button("Annulla") { dismiss() }
                Button("Programma") {
                    let c = Calendar.current.dateComponents([.hour, .minute], from: time)
                    Task {
                        await model.addTrigger(
                            goal: goal, kind: mode == 0 ? "daily" : mode == 1 ? "every" : "event", everySeconds: hours * 3600, minuteOfDay: (c.hour ?? 9) * 60 + (c.minute ?? 0),
                            eventDir: folder.trimmingCharacters(in: .whitespaces))
                        dismiss()
                    }
                }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
            }
        }
        .padding(DS.Space.l).frame(width: 400).background(DS.Palette.surface)
    }
}
