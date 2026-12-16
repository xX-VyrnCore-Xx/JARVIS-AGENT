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

    private static let choices: [(String, String)] = [
        ("tool.fs.tree", "Vedere la struttura dei file"), ("tool.fs.list", "Elencare cartelle"), ("tool.fs.search", "Cercare nei file"),
        ("tool.fs.read", "Leggere file"), ("tool.time.now", "Leggere l'ora"), ("tool.calc.eval", "Fare calcoli"),
    ]

    var body: some View {
        GlassPanel(title: "Obiettivi e automazioni", symbol: "target") {
            ScrollView {
                VStack(alignment: .leading, spacing: DS.Space.m) {
                    killSwitch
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
                        "Quando una programmazione scatta, il Core registra l'avvio rispettando budget, orari di silenzio, limite giornaliero e interruttore. Eseguire in autonomia i passi dell'obiettivo non è ancora collegato: i conteggi mostrano solo gli avvii registrati."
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
            Stepper("Avvii consentiti: \(budget)", value: $budget, in: 1...100)
            Button("Crea bozza") {
                let list = criteria.split(separator: "\n").map(String.init)
                Task {
                    if await model.createGoal(description: description, criteria: list, actions: Array(actions), budget: budget, priority: 3) {
                        description = ""; criteria = ""; creating = false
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
    @State private var daily = true
    @State private var time = Calendar.current.date(bySettingHour: 9, minute: 0, second: 0, of: .now) ?? .now
    @State private var hours = 6

    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            Text("Programma «\(goal.description)»").font(DS.Typeface.title).lineLimit(2)
            Picker("", selection: $daily) {
                Text("Ogni giorno").tag(true); Text("Ogni N ore").tag(false)
            }.pickerStyle(.segmented).labelsHidden()
            if daily { DatePicker("Ora", selection: $time, displayedComponents: .hourAndMinute) } else { Stepper("Ogni \(hours) ore", value: $hours, in: 1...24) }
            Text("Valida 90 giorni. Mai più di una volta al minuto; il Core rispetta budget e interruttore.").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            HStack {
                Spacer()
                Button("Annulla") { dismiss() }
                Button("Programma") {
                    let c = Calendar.current.dateComponents([.hour, .minute], from: time)
                    Task {
                        await model.addTrigger(goal: goal, kind: daily ? "daily" : "every", everySeconds: hours * 3600, minuteOfDay: (c.hour ?? 9) * 60 + (c.minute ?? 0))
                        dismiss()
                    }
                }.buttonStyle(.borderedProminent).tint(DS.Palette.cyan)
            }
        }
        .padding(DS.Space.l).frame(width: 400).background(DS.Palette.surface)
    }
}
