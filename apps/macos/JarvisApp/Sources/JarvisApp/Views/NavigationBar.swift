import JarvisClientKit
import SwiftUI

/// The one place where sections are chosen, now living in the header row: sections on the left, and on the right (same level)
/// the live facts JARVIS must always have in view: model and network in one box, date and time, what waits for approval and the
/// next calendar event. Every figure comes from the Core or the system clock.
struct NavigationBar: View {
    @Bindable var model: DashboardViewModel
    @State private var showNotifications = false
    private let updates = UpdateModel.shared
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        HStack(spacing: DS.Space.m) {
            HStack(spacing: 2) {
                // The header keeps only what is used all the time; every other section lives in Settings → Sezioni (and ⌘K).
                ForEach(NavItem.headerItems) { item in pill(item) }
            }
            Spacer(minLength: DS.Space.s)
            // From the widest to the narrowest form, so the right side never runs into the wordmark.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: DS.Space.m) {
                    live(compact: 0)
                    actions
                }
                HStack(spacing: DS.Space.m) {
                    live(compact: 1)
                    actions
                }
                HStack(spacing: DS.Space.m) {
                    live(compact: 2)
                    actions
                }
            }
        }
    }

    /// Search, notifications and settings: the only other controls, in the same bar as the sections.
    private var actions: some View {
        HStack(spacing: 2) {
            HeaderButton(symbol: "magnifyingglass", label: "Ricerca globale (⌘K)") { model.showSearch = true }
                .keyboardShortcut("k", modifiers: .command)
            HeaderButton(symbol: "bell", label: "Notifiche", badge: !model.alerts.isEmpty) { showNotifications.toggle() }
                .popover(isPresented: $showNotifications, arrowEdge: .bottom) { NotificationsPopover(alerts: model.alerts) }
            if let u = updates.available {
                HeaderButton(symbol: "arrow.down.circle", label: "Aggiornamento \(u.version) disponibile", badge: true) { openSettings() }
            }
            HeaderButton(symbol: "gearshape", label: "Impostazioni (⌘,)") { openSettings() }
        }
    }

    private func badge(_ item: NavItem) -> Int {
        switch item {
        case .goals: model.goalRows.filter { $0.state == "DRAFT" }.count
        case .agents: model.agentRows.filter { $0.state == "PROPOSED" }.count
        case .tools: model.overview?.pendingApprovals ?? 0
        default: 0
        }
    }

    /// ⌘1…⌘9 for the first nine sections; the rest are reached from the bar or the «Vai» menu.
    private func shortcut(_ item: NavItem) -> KeyEquivalent {
        let i = (NavItem.allCases.firstIndex(of: item) ?? 0) + 1
        return i <= 9 ? KeyEquivalent(Character("\(i)")) : KeyEquivalent(Character("\u{F8FF}"))
    }

    private func pill(_ item: NavItem) -> some View {
        let on = model.selected == item
        return Button {
            withAnimation(DS.Motion.select) { model.selected = item }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: item.symbol).font(.system(size: 13))
                if on { Text(item.title).font(.system(size: 12, weight: .semibold)).lineLimit(1) }
            }
            .foregroundStyle(on ? DS.Palette.cyan : DS.Palette.textSecondary)
            .padding(.horizontal, on ? 12 : 7).frame(height: 28)
            .background(Capsule().fill(on ? DS.Palette.cyan.opacity(0.14) : .clear))
            .overlay(Capsule().stroke(on ? DS.Palette.cyan.opacity(0.45) : .clear, lineWidth: 1))
            .overlay(alignment: .topTrailing) {
                if badge(item) > 0 { Circle().fill(DS.Palette.orange).frame(width: 8, height: 8).offset(x: -2, y: 1) }
            }
        }
        .buttonStyle(.plain)
        .help(item.title + (badge(item) > 0 ? " — \(badge(item)) in attesa" : ""))
        .keyboardShortcut(shortcut(item), modifiers: .command)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    /// `compact` 0: everything; 1: no date and seconds; 2: no model name, no clock (icons and the network state only).
    private func live(compact: Int) -> some View {
        HStack(spacing: DS.Space.m) {
            if compact == 0, let e = model.nextEvent { chip("calendar", "\(e.title) · \(e.when)", "Prossimo evento del calendario", .ok) }
            if let n = model.overview?.pendingApprovals, n > 0 {
                Button {
                    model.selected = .tools
                } label: {
                    chip("hand.raised", "\(n) da approvare", "Operazioni in attesa della tua approvazione", .warning)
                }.buttonStyle(.plain)
            }
            statusBox(showModelName: compact < 2)
            if compact < 2 {
                TimelineView(.periodic(from: .now, by: 1)) { ctx in
                    HStack(spacing: 5) {
                        Image(systemName: "clock").foregroundStyle(DS.Palette.textSecondary)
                        if compact == 0 {
                            Text(ctx.date.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated))).foregroundStyle(DS.Palette.textSecondary)
                        }
                        Text(ctx.date.formatted(compact == 0 ? .dateTime.hour().minute().second() : .dateTime.hour().minute())).foregroundStyle(DS.Palette.textPrimary)
                    }
                    .font(DS.Typeface.metric)
                    .help("Data e ora locali")
                }
            }
        }
        .lineLimit(1)
    }

    /// Model and network state share one framed box: two facts of the same kind (what answers, and whether it can reach out).
    @ViewBuilder
    private func statusBox(showModelName: Bool) -> some View {
        if model.overview != nil || model.core != nil {
            HStack(spacing: 0) {
                if let o = model.overview {
                    let tone: DS.Tone = o.configured ? .ok : .unavailable
                    HStack(spacing: 5) {
                        Image(systemName: "sparkles").foregroundStyle(tone.color)
                        if showModelName { Text(o.configured ? shortModel(o.modelID) : "nessun modello").foregroundStyle(DS.Palette.textPrimary) }
                    }
                    .padding(.horizontal, 9)
                    .help(o.configured ? "Modello attivo: \(o.provider) · \(o.modelID)" : "Nessun modello configurato")
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel(o.configured ? "Modello attivo: \(shortModel(o.modelID))" : "Nessun modello configurato")
                }
                if model.overview != nil, model.core != nil {
                    Rectangle().fill(DS.Palette.cyan.opacity(0.25)).frame(width: 1, height: 16)
                }
                if let c = model.core {
                    let tone: DS.Tone = c.connectivityOnline ? .ok : .warning
                    HStack(spacing: 5) {
                        Image(systemName: c.connectivityOnline ? "network" : "network.slash").foregroundStyle(tone.color)
                        Text(c.connectivityOnline ? "Rete" : "Rete isolata").foregroundStyle(DS.Palette.textPrimary)
                    }
                    .padding(.horizontal, 9)
                    .help("Stato della rete del Core")
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel("Stato della rete del Core: \(c.connectivityOnline ? "Rete" : "Rete isolata")")
                }
            }
            .font(DS.Typeface.caption)
            .padding(.vertical, 5)
            .background(RoundedRectangle(cornerRadius: 8).fill(DS.Palette.surface.opacity(0.7)))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(DS.Palette.cyan.opacity(0.35), lineWidth: 1))
        }
    }

    private func shortModel(_ id: String) -> String { id.split(separator: "/").last.map(String.init) ?? id }

    private func chip(_ symbol: String, _ text: String, _ help: String, _ tone: DS.Tone) -> some View {
        HStack(spacing: 5) {
            Image(systemName: symbol).foregroundStyle(tone.color)
            Text(text).foregroundStyle(DS.Palette.textPrimary)
        }
        .font(DS.Typeface.caption)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(Capsule().fill(DS.Palette.surface.opacity(0.7)))
        .overlay(Capsule().stroke(tone.color.opacity(0.3), lineWidth: 1))
        .help(help)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(help): \(text)")
    }
}
