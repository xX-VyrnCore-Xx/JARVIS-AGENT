import JarvisClientKit
import SwiftUI

struct VoiceControlDock: View {
    @Bindable var model: DashboardViewModel
    @State private var showMicNote = false

    var body: some View {
        HStack(spacing: -6) {
            DockSideButton(symbol: "bubble.left", title: "Chat", leading: true) { model.selected = .chat }
            micButton.zIndex(1)
            DockSideButton(symbol: "bolt", title: "Comando Rapido", leading: false) { model.showSearch = true }
                .overlay(alignment: .top) { speechToggle.offset(y: -34) }
        }
    }

    private var micButton: some View {
        Button {
            Task {
                await model.toggleMic(); if model.micAccess != .authorized { showMicNote = true }
            }
        } label: {
            ZStack {
                Circle().fill(RadialGradient(colors: [DS.Palette.elevated, DS.Palette.background], center: .center, startRadius: 2, endRadius: 50))
                Circle().stroke(ringColor, lineWidth: 3).shadow(color: ringColor.opacity(0.8), radius: 10)
                Circle().stroke(ringColor.opacity(0.25 + 0.5 * model.micLevel), lineWidth: 2).scaleEffect(1.12 + 0.25 * model.micLevel)
                Image(systemName: model.micCapturing ? "mic.fill" : (model.micAccess == .denied || model.micAccess == .noInputDevice ? "mic.slash" : "mic"))
                    .font(.system(size: 30, weight: .light))
                    .foregroundStyle(ringColor)
            }
            .frame(width: 84, height: 84)
        }
        .buttonStyle(.plain)
        .animation(DS.Motion.quick, value: model.micLevel)
        .keyboardShortcut(.space, modifiers: [.command, .shift])
        .help(model.micCapturing ? "Disattiva il microfono" : "Attiva il microfono e parla: riconoscimento locale, nulla lascia il Mac")
        .accessibilityLabel(model.micCapturing ? "Disattiva il microfono" : "Attiva il microfono")
        .popover(isPresented: $showMicNote) {
            Text(model.voiceStatus ?? note).font(DS.Typeface.body).padding(DS.Space.l).frame(width: 260)
        }
    }

    private var speechToggle: some View {
        HStack(spacing: DS.Space.s) {
            Toggle(isOn: Binding(get: { model.speakReplies }, set: { model.setSpeakReplies($0) })) {
                Label("Voce", systemImage: model.speakReplies ? "speaker.wave.2" : "speaker.slash")
            }
            .toggleStyle(.button)
            .help("Legge ad alta voce le risposte con la voce di sistema (locale, nessun invio)")
            if model.speech.speaking {
                Button {
                    model.stopSpeaking()
                } label: {
                    Label("Interrompi", systemImage: "stop.fill")
                }
                .keyboardShortcut(.escape, modifiers: [.command])
            }
        }
        .font(.system(size: 12))
    }

    private var ringColor: Color {
        if model.micCapturing { return DS.Palette.orange }
        switch model.micAccess {
        case .denied, .restricted, .noInputDevice: return DS.Palette.neutral
        default: return DS.Palette.cyan
        }
    }

    private var note: String {
        switch model.micAccess {
        case .denied, .restricted: "Accesso al microfono negato: abilitalo in Impostazioni di Sistema → Privacy e sicurezza → Microfono."
        case .noInputDevice: "Nessun ingresso audio disponibile."
        default: "Microfono non attivato."
        }
    }
}

private struct DockSideButton: View {
    let symbol: String, title: String, leading: Bool
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: DS.Space.s) {
                Image(systemName: symbol)
                Text(title).font(.system(size: 13))
            }
            .foregroundStyle(hover ? DS.Palette.cyan : DS.Palette.textPrimary)
            .frame(width: 190, height: 46)
            .background {
                DockWing(leading: leading).fill(DS.Palette.surface.opacity(hover ? 0.9 : 0.7))
            }
            .overlay { DockWing(leading: leading).stroke(DS.Palette.cyan.opacity(hover ? 0.9 : 0.5), lineWidth: 1) }
            .shadow(color: DS.Palette.cyan.opacity(hover ? 0.35 : 0.12), radius: 8)
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .animation(DS.Motion.quick, value: hover)
        .accessibilityLabel(title)
    }
}

private struct DockWing: Shape {
    let leading: Bool
    func path(in r: CGRect) -> Path {
        let c: CGFloat = 20
        var p = Path()
        if leading {
            p.move(to: CGPoint(x: r.minX + c, y: r.minY)); p.addLine(to: CGPoint(x: r.maxX, y: r.minY))
            p.addLine(to: CGPoint(x: r.maxX, y: r.maxY)); p.addLine(to: CGPoint(x: r.minX, y: r.maxY))
            p.addLine(to: CGPoint(x: r.minX, y: r.minY + c))
        } else {
            p.move(to: CGPoint(x: r.minX, y: r.minY)); p.addLine(to: CGPoint(x: r.maxX - c, y: r.minY))
            p.addLine(to: CGPoint(x: r.maxX, y: r.minY + c)); p.addLine(to: CGPoint(x: r.maxX, y: r.maxY))
            p.addLine(to: CGPoint(x: r.minX, y: r.maxY))
        }
        p.closeSubpath()
        return p
    }
}
