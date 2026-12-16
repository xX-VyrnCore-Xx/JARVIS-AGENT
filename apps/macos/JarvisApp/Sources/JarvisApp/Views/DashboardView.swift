import JarvisClientKit
import SwiftUI

struct DashboardView: View {
    @Bindable var model: DashboardViewModel
    @State private var renderer: MetalCoreRenderer?

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let coreSide = max(260, min(size.height * 0.70, size.width * 0.42))
            // The core is centred on the WINDOW, not on the free space between panels.
            let coreCenter = CGPoint(
                x: size.width / 2, y: DS.Layout.headerHeight + DS.Layout.navHeight + (size.height - DS.Layout.headerHeight - DS.Layout.navHeight - DS.Layout.statusBarHeight) * 0.43)
            let style = VisualStyle.of(model.visualState)

            ZStack {
                FuturisticBackgroundView(
                    coreCenter: coreCenter, coreSize: coreSide, glow: style.brightness,
                    animated: !model.reduceMotion && !model.lowPower)
                if model.selected == .dashboard {
                    HolographicCoreView(
                        state: model.visualState, audioLevel: model.micLevel, reduceMotion: model.reduceMotion,
                        lowPower: model.lowPower, thermalPressure: model.thermalPressure,
                        onRenderer: { r in
                            DispatchQueue.main.async {
                                renderer = r; PerfProbe.attach(r)
                            }
                        }
                    )
                    .frame(width: coreSide, height: coreSide)
                    .position(coreCenter)
                    .accessibilityLabel("Nucleo JARVIS, stato \(model.visualState.rawValue)")
                }
                VStack(spacing: 0) {
                    DashboardHeaderView(model: model)
                    NavigationBar(model: model)
                    HStack(alignment: .top, spacing: DS.Space.m) {
                        content()
                    }
                    .padding(.horizontal, DS.Space.m)
                    .padding(.bottom, DS.Space.s)
                    DashboardStatusBar(model: model)
                }
                if model.selected == .dashboard {
                    VoiceControlDock(model: model)
                        .position(x: size.width / 2, y: size.height - DS.Layout.statusBarHeight - 50)
                }
            }
            .frame(width: size.width, height: size.height)
        }
        .background(DS.Palette.background)
        .sheet(isPresented: $model.showSearch) { CommandPalette(model: model) }
        .onAppear {
            model.start(); model.resumeWakeWordIfEnabled()
        }
    }

    /// Sections are chosen in the navigation bar; Esc returns to the dashboard (no second, duplicate control).
    private func sectionFrame<V: View>(@ViewBuilder _ body: () -> V) -> some View {
        VStack(alignment: .leading, spacing: DS.Space.s) {
            Button("") { withAnimation(DS.Motion.select) { model.selected = .dashboard } }
                .keyboardShortcut(.escape, modifiers: [])
                .frame(width: 0, height: 0).opacity(0).accessibilityHidden(true)
            body()
        }
    }

    @ViewBuilder
    private func content() -> some View {
        switch model.selected {
        case .dashboard:
            HStack(alignment: .top, spacing: 0) {
                VStack(spacing: DS.Space.m) {
                    SystemHealthPanel(model: model)
                    ResourceMonitorPanel(model: model)
                    CoreServicesPanel(model: model)
                    Spacer(minLength: 0)
                }
                .frame(width: DS.Layout.panelWidth)
                Spacer(minLength: 0)
                VStack(spacing: DS.Space.m) {
                    VoiceMonitorPanel(model: model)
                    ActiveModelPanel(model: model)
                    MemoryMonitorPanel(model: model)
                    ConnectorsPanel(model: model)
                    Spacer(minLength: 0)
                }
                .frame(width: DS.Layout.panelWidth)
            }
            .padding(.bottom, DS.Space.s)
        case .chat:
            sectionFrame { ChatView(model: model) }
        case .memory:
            sectionFrame { MemoryView(model: model) }
        case .connectors:
            sectionFrame { ConnectorsView(model: model) }
        case .goals:
            sectionFrame { GoalsView(model: model) }
        case .knowledge:
            sectionFrame { KnowledgeView(model: model) }
        case .security:
            sectionFrame { SecurityView(model: model) }
        case .agents:
            sectionFrame { AgentsView(model: model) }
        case .tools:
            sectionFrame { ToolsView(model: model) }
        case .analytics:
            sectionFrame { AnalyticsView(model: model) }
        default:
            sectionFrame { SectionDetailView(model: model, item: model.selected) }
        }
    }
}

/// Non-dashboard sections: the system section shows real Core data; everything else says plainly
/// that it is not available yet (REQ-UX-002), never filler content.
struct SectionDetailView: View {
    let model: DashboardViewModel
    let item: NavItem

    var body: some View {
        GlassPanel(title: item.title, symbol: item.symbol) {
            switch Capabilities.availability(of: item.section) {
            case .unavailable(let reason):
                VStack(alignment: .leading, spacing: DS.Space.s) {
                    HStack(spacing: 6) {
                        StatusDot(tone: .unavailable); Text("Non ancora disponibile").font(DS.Typeface.title)
                    }
                    Text(reason).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                }
            case .available:
                if item == .system {
                    SystemDetail(model: model)
                } else {
                    Text("Questa sezione ha il proprio client in arrivo.").font(DS.Typeface.body)
                }
            }
        }
        .frame(maxWidth: 640, maxHeight: .infinity, alignment: .top)
        .frame(maxWidth: .infinity, alignment: .center)
    }
}

private struct SystemDetail: View {
    let model: DashboardViewModel
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: DS.Space.s) {
                row("Socket", model.socketPath)
                row("Collegamento", String(describing: model.linkState))
                if let c = model.core {
                    row("Fase", phaseName(c.phase))
                    row("Rete del Core", c.connectivityOnline ? "online" : "isolata/assente")
                    ForEach(c.dependencies, id: \.name) { row("Dipendenza \($0.name)", "\($0.health)") }
                    ForEach(c.gauges.sorted { $0.key < $1.key }, id: \.key) { row($0.key, String(format: "%g", $0.value)) }
                    ForEach(c.counters.sorted { $0.key < $1.key }, id: \.key) { row($0.key, "\($0.value)") }
                } else {
                    Text(model.lastError ?? "In attesa del Core…").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
                }
            }
        }
        .frame(maxHeight: 420)
    }

    private func row(_ k: String, _ v: String) -> some View {
        HStack {
            Text(k).foregroundStyle(DS.Palette.textSecondary); Spacer(); Text(v).font(DS.Typeface.metric)
        }
        .font(DS.Typeface.body)
    }
}

/// Global search and quick commands: navigation plus real actions.
struct CommandPalette: View {
    @Bindable var model: DashboardViewModel
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @FocusState private var focus: Bool

    private struct Cmd: Identifiable { let id: String; let title: String; let symbol: String; let run: @MainActor () -> Void }

    private var commands: [Cmd] {
        var c = NavItem.allCases.map { item in
            Cmd(id: "nav.\(item.rawValue)", title: "Vai a \(item.title)", symbol: item.symbol) { model.selected = item }
        }
        c.append(Cmd(id: "mic", title: model.micCapturing ? "Disattiva il microfono" : "Attiva il microfono", symbol: "mic") { Task { await model.toggleMic() } })
        c.append(Cmd(id: "motion", title: model.reduceMotionOverride ? "Ripristina le animazioni" : "Riduci le animazioni", symbol: "figure.walk.motion") { model.reduceMotionOverride.toggle() })
        return c
    }

    private var results: [Cmd] {
        query.isEmpty ? commands : commands.filter { $0.title.localizedCaseInsensitiveContains(query) }
    }

    var body: some View {
        VStack(spacing: DS.Space.s) {
            TextField("Cerca sezioni e comandi…", text: $query)
                .textFieldStyle(.plain).font(.system(size: 16)).padding(DS.Space.m)
                .focused($focus)
                .onSubmit { if let f = results.first { f.run(); dismiss() } }
            Divider()
            List(results) { cmd in
                Button {
                    cmd.run(); dismiss()
                } label: {
                    Label(cmd.title, systemImage: cmd.symbol)
                }.buttonStyle(.plain)
            }
            .scrollContentBackground(.hidden)
            if results.isEmpty { Text("Nessun risultato").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary).padding() }
        }
        .frame(width: 480, height: 360)
        .background(DS.Palette.surface)
        .onAppear { focus = true }
        .onExitCommand { dismiss() }
    }
}
