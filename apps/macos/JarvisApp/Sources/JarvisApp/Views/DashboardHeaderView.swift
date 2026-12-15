import JarvisClientKit
import SwiftUI

/// Header integrated in the scene: window controls (native traffic lights) and identity on the left,
/// the framed wordmark centred on the whole window, global actions on the right.
struct DashboardHeaderView: View {
    @Bindable var model: DashboardViewModel
    @State private var showNotifications = false
    @State private var showSettings = false
    @State private var showProfile = false

    static let version = (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? "0.3.0"

    var body: some View {
        ZStack {
            // Centre layer: independent of whatever sits left and right.
            HeaderWordmark()
            HStack(spacing: DS.Space.m) {
                Color.clear.frame(width: 70, height: 1) // room for the native window controls
                Text("JARVIS").font(.system(size: 13, weight: .semibold)).foregroundStyle(DS.Palette.cyan)
                Text("v\(Self.version)").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                LinkChip(state: model.linkState)
                Spacer(minLength: 0)
                actions
            }
            .padding(.horizontal, DS.Space.l)
        }
        .frame(height: DS.Layout.headerHeight)
    }

    private var actions: some View {
        HStack(spacing: DS.Space.s) {
            HeaderButton(symbol: "magnifyingglass", label: "Ricerca globale (⌘K)") { model.showSearch = true }
                .keyboardShortcut("k", modifiers: .command)
            HeaderButton(symbol: "bell", label: "Notifiche", badge: !model.alerts.isEmpty) { showNotifications.toggle() }
                .popover(isPresented: $showNotifications, arrowEdge: .bottom) { NotificationsPopover(alerts: model.alerts) }
            HeaderButton(symbol: "gearshape", label: "Impostazioni") { showSettings.toggle() }
                .keyboardShortcut(",", modifiers: .command)
                .popover(isPresented: $showSettings, arrowEdge: .bottom) { SettingsPopover(model: model) }
            HeaderButton(symbol: "person.crop.circle", label: "Profilo") { showProfile.toggle() }
                .popover(isPresented: $showProfile, arrowEdge: .bottom) { ProfilePopover(model: model) }
        }
    }
}

struct HeaderWordmark: View {
    var body: some View {
        VStack(spacing: 2) {
            Text("JARVIS")
                .font(DS.Typeface.wordmark)
                .tracking(14)
                .foregroundStyle(DS.Palette.textPrimary)
                .shadow(color: DS.Palette.cyan.opacity(0.45), radius: 8)
            Text("PERSONAL AI ASSISTANT")
                .font(DS.Typeface.tagline)
                .tracking(2.2)
                .foregroundStyle(DS.Palette.textSecondary)
        }
        .padding(.horizontal, 64)
        .padding(.top, 4)
        .padding(.bottom, 10)
        .background {
            HeaderFrame().fill(LinearGradient(colors: [DS.Palette.surface.opacity(0.85), DS.Palette.background.opacity(0.4)], startPoint: .top, endPoint: .bottom))
        }
        .overlay { HeaderFrame().stroke(DS.Palette.cyan.opacity(0.55), lineWidth: 1) }
        .overlay(alignment: .bottom) {
            Capsule().fill(DS.Palette.cyan).frame(width: 150, height: 2).shadow(color: DS.Palette.cyan, radius: 6).offset(y: 1)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("JARVIS, Personal AI Assistant")
    }
}

struct HeaderFrame: Shape {
    func path(in r: CGRect) -> Path {
        let c: CGFloat = 26
        var p = Path()
        p.move(to: CGPoint(x: r.minX - 24, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX + 24, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX - 2, y: r.maxY - c * 0.4))
        p.addLine(to: CGPoint(x: r.maxX - c, y: r.maxY))
        p.addLine(to: CGPoint(x: r.minX + c, y: r.maxY))
        p.addLine(to: CGPoint(x: r.minX + 2, y: r.maxY - c * 0.4))
        p.closeSubpath()
        return p
    }
}

struct LinkChip: View {
    let state: LinkState
    var body: some View {
        let (tone, text): (DS.Tone, String) = switch state {
        case .connecting: (.working, "Connessione al Core…")
        case .online: (.ok, "Core connesso")
        case .stale: (.warning, "Core: dati non aggiornati")
        case .offline: (.failure, "Core offline")
        }
        HStack(spacing: 5) {
            StatusDot(tone: tone)
            Text(text).font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
        }
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(Capsule().fill(DS.Palette.surface.opacity(0.7)))
        .overlay(Capsule().stroke(tone.color.opacity(0.35), lineWidth: 1))
        .accessibilityElement(children: .combine)
    }
}

struct HeaderButton: View {
    let symbol: String
    let label: String
    var badge = false
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .regular))
                .foregroundStyle(hover ? DS.Palette.cyan : DS.Palette.textPrimary)
                .frame(width: 34, height: 34)
                .overlay(alignment: .topTrailing) {
                    if badge { Circle().fill(DS.Palette.cyan).frame(width: 7, height: 7).offset(x: -4, y: 5) }
                }
                .background(Circle().fill(hover ? DS.Palette.cyan.opacity(0.12) : .clear))
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .animation(DS.Motion.quick, value: hover)
        .help(label)
        .accessibilityLabel(label)
    }
}

struct NotificationsPopover: View {
    let alerts: [Alert]
    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.s) {
            Text("Notifiche").font(DS.Typeface.title)
            if alerts.isEmpty {
                Text("Nessun avviso operativo.").font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            }
            ForEach(alerts) { a in
                HStack(alignment: .top, spacing: 6) { StatusDot(tone: a.tone); Text(a.text).font(DS.Typeface.body) }
            }
        }
        .padding(DS.Space.l).frame(minWidth: 260, alignment: .leading)
    }
}

struct SettingsPopover: View {
    @Bindable var model: DashboardViewModel
    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.m) {
            Text("Impostazioni").font(DS.Typeface.title)
            Toggle("Riduci animazioni", isOn: $model.reduceMotionOverride)
            Toggle("Sidebar compatta", isOn: $model.compactSidebar)
            Divider()
            Text("Socket del Core").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
            Text(model.socketPath).font(DS.Typeface.metric).textSelection(.enabled)
            Text("Se «Riduci movimento» è attivo in macOS, le animazioni sono ridotte comunque.")
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).fixedSize(horizontal: false, vertical: true)
        }
        .padding(DS.Space.l).frame(width: 300, alignment: .leading)
    }
}

struct ProfilePopover: View {
    let model: DashboardViewModel
    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.s) {
            Text("Profilo").font(DS.Typeface.title)
            Text("Proprietario (accesso locale)").font(DS.Typeface.body)
            Text("L'identità è l'utente macOS proprietario del socket del Core; non c'è alcun account in cloud.")
                .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).fixedSize(horizontal: false, vertical: true)
        }
        .padding(DS.Space.l).frame(width: 280, alignment: .leading)
    }
}
