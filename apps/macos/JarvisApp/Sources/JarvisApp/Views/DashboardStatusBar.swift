import JarvisClientKit
import SwiftUI

struct DashboardStatusBar: View {
    let model: DashboardViewModel

    var body: some View {
        HStack(spacing: DS.Space.l) {
            HStack(spacing: 6) {
                Image(systemName: "waveform.path.ecg").foregroundStyle(DS.Palette.cyan).accessibilityHidden(true)
                StatusDot(tone: tone)
                Text(label).font(DS.Typeface.body).foregroundStyle(tone.color)
            }
            if let first = model.alerts.first {
                HStack(spacing: 5) {
                    StatusDot(tone: first.tone)
                    Text(first.text + (model.alerts.count > 1 ? " (+\(model.alerts.count - 1))" : ""))
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).lineLimit(1)
                }
            }
            Spacer()
            LinkChip(state: model.linkState)
            Text("v\(DashboardHeaderView.version)").font(DS.Typeface.metric).foregroundStyle(DS.Palette.textSecondary).help("Versione dell'app")
            stat("point.3.connected.trianglepath.dotted", model.latencyHistory.last.map { String(format: "%.0f ms", $0) } ?? "— ms", "Latenza verso il Core")
            stat("server.rack", model.tasksPerMinute.map { String(format: "%.0f task/min", $0) } ?? "— task/min", "Task avviati dal Core al minuto. Richieste AI/min: non ancora esposte")
        }
        .padding(.horizontal, DS.Space.xl)
        .frame(height: DS.Layout.statusBarHeight)
        .background {
            Rectangle().fill(DS.Palette.background.opacity(0.78))
                .overlay(alignment: .top) { Rectangle().fill(DS.Palette.cyan.opacity(0.25)).frame(height: 1) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Barra di stato")
    }

    private func stat(_ symbol: String, _ text: String, _ help: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: symbol).foregroundStyle(DS.Palette.textSecondary).accessibilityHidden(true)
            Text(text).font(DS.Typeface.metric).foregroundStyle(DS.Palette.textPrimary)
        }
        .help(help)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(help): \(text)")
    }

    private var tone: DS.Tone {
        switch model.visualState {
        case .offline: .failure
        case .error, .securityAlert: .failure
        case .degraded, .suspended: .warning
        case .awaitingApproval: .warning
        case .thinking, .executing, .listening, .speaking: .working
        case .standby: .ok
        }
    }

    private var label: String {
        switch model.visualState {
        case .standby: "Pronto"
        case .listening: "In ascolto"
        case .thinking: "Elaborazione"
        case .speaking: "In risposta"
        case .executing: "Esecuzione"
        case .awaitingApproval: "In attesa di approvazione"
        case .degraded: "Funzionalità ridotta"
        case .suspended: "Sospeso"
        case .securityAlert: "Allerta sicurezza"
        case .error: "Errore"
        case .offline: "Offline"
        }
    }
}
