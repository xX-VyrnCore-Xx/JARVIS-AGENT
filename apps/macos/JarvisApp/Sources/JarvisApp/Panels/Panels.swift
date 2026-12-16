import Charts
import JarvisClientKit
import SwiftUI

private func pct(_ v: Double?) -> String { v.map { String(format: "%.0f%%", $0 * 100) } ?? "n/d" }

private func duration(_ s: TimeInterval) -> String {
    let d = Int(s) / 86400, h = Int(s) % 86400 / 3600, m = Int(s) % 3600 / 60
    return d > 0 ? "\(d)g \(h)h" : (h > 0 ? "\(h)h \(m)m" : "\(m)m")
}

private struct MetricRow: View {
    let icon: String, name: String, value: Double?
    var tint: Color = DS.Palette.cyan
    var body: some View {
        VStack(spacing: 3) {
            HStack {
                Image(systemName: icon).foregroundStyle(DS.Palette.textSecondary).frame(width: 18).accessibilityHidden(true)
                Text(name).font(DS.Typeface.body)
                Spacer()
                Text(pct(value)).font(DS.Typeface.metric).foregroundStyle(value == nil ? DS.Palette.neutral : DS.Palette.textPrimary)
            }
            MeterBar(fraction: value, tint: tint)
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(value == nil ? "non disponibile" : pct(value))
    }
}

struct KeyValueRow: View {
    let key: String, value: String
    var tone: DS.Tone?
    var body: some View {
        HStack(spacing: 6) {
            if let tone { StatusDot(tone: tone) }
            Text(key).font(DS.Typeface.body).foregroundStyle(DS.Palette.textSecondary)
            Spacer(minLength: 4)
            Text(value).font(DS.Typeface.body).foregroundStyle(DS.Palette.textPrimary).lineLimit(1).truncationMode(.middle)
        }
        .accessibilityElement(children: .combine)
    }
}

struct Sparkline: View {
    let values: [Double]
    var tint: Color = DS.Palette.cyan
    var body: some View {
        Chart(Array(values.enumerated()), id: \.offset) { i, v in
            LineMark(x: .value("t", i), y: .value("v", v)).foregroundStyle(tint).interpolationMethod(.monotone)
            AreaMark(x: .value("t", i), y: .value("v", v)).foregroundStyle(LinearGradient(colors: [tint.opacity(0.3), .clear], startPoint: .top, endPoint: .bottom)).interpolationMethod(.monotone)
        }
        .chartXAxis(.hidden).chartYAxis(.hidden)
        .chartYScale(domain: 0...(max(values.max() ?? 1, 1) * 1.2))
        .accessibilityHidden(true)
    }
}

// MARK: Left

struct SystemHealthPanel: View {
    let model: DashboardViewModel
    var body: some View {
        let (tone, text) = status
        GlassPanel(title: "Stato Sistema", symbol: "heart.text.square", tone: tone) {
            HStack(alignment: .center) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        StatusDot(tone: tone); Text(text).font(.system(size: 14, weight: .semibold)).foregroundStyle(tone.color)
                    }
                    Text("Uptime host \(duration(model.host?.uptime ?? ProcessInfo.processInfo.systemUptime))").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                    Text(model.core.map { "Fase Core: \(phaseName($0.phase))" } ?? "Fase Core: sconosciuta").font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary)
                }
                Spacer()
                if model.latencyHistory.count > 2 {
                    Sparkline(values: model.latencyHistory, tint: tone.color).frame(width: 110, height: 40)
                        .help("Latenza verso il Core (ms)")
                }
            }
        }
    }

    private var status: (DS.Tone, String) {
        switch model.linkState {
        case .connecting: return (.working, "Connessione…")
        case .offline: return (.failure, "Core non raggiungibile")
        case .stale: return (.warning, "Dati non aggiornati")
        case .online:
            guard let c = model.core else { return (.unavailable, "Sconosciuto") }
            if c.dependencies.contains(where: { $0.health == .failed }) { return (.failure, "Errore") }
            if c.phase == .safeMode { return (.warning, "Modalità sicura") }
            return c.ready ? (.ok, "Operativo") : (.warning, "Non pronto")
        }
    }
}

func phaseName(_ p: CorePhase) -> String {
    switch p {
    case .initializing: "avvio"
    case .ready: "pronto"
    case .safeMode: "modalità sicura"
    case .maintenance: "manutenzione"
    case .recovering: "ripristino"
    case .suspended: "sospeso"
    case .shuttingDown: "spegnimento"
    case .stopped: "fermo"
    case .unknown: "sconosciuta"
    }
}

struct ResourceMonitorPanel: View {
    let model: DashboardViewModel
    var body: some View {
        GlassPanel(title: "Risorse", symbol: "cpu") {
            VStack(spacing: DS.Space.s) {
                MetricRow(icon: "cpu", name: "CPU", value: model.host?.cpu)
                MetricRow(icon: "memorychip", name: "RAM", value: model.host?.ram)
                MetricRow(icon: "display", name: "GPU", value: model.host?.gpu)
                MetricRow(icon: "internaldrive", name: "Disco", value: model.host?.disk, tint: DS.Palette.blue)
                if model.cpuHistory.count > 3 {
                    Sparkline(values: model.cpuHistory.map { $0 * 100 }).frame(height: 26).help("CPU, ultimo minuto")
                }
            }
        }
    }
}

struct CoreServicesPanel: View {
    let model: DashboardViewModel

    var body: some View {
        let e = model.overview?.engine
        GlassPanel(title: "Servizi Core", symbol: "square.stack.3d.up", tone: overall) {
            VStack(spacing: 7) {
                row("Runtime", runtime)
                row("Database", database)
                row("Inferenza", inference)
                row("Memoria", e.map { (.ok, "\($0.memories) ricordi") } ?? notReported)
                row("Agenti", e.map { ($0.agentsApproved > 0 ? .ok : .unavailable, "\($0.agentsApproved) approvati su \($0.agentsTotal)") } ?? notReported)
                row("Obiettivi · strumenti", e.map { (.ok, "\($0.goalsActive) attivi · \($0.toolRuns24h) esec./24 h") } ?? notReported)
                row("Autonomia", e.map { $0.autonomySuspended ? (.warning, "sospesa") : (.ok, "attiva entro i limiti") } ?? notReported)
                if let e {
                    Text("Core \(e.version) · attivo da \(uptime(e.uptime)) · audit \(e.auditRecords) record")
                        .font(DS.Typeface.caption).foregroundStyle(DS.Palette.textSecondary).padding(.top, 2)
                }
            }
        }
    }

    private var notReported: (DS.Tone, String) { (.unavailable, "n/d") }

    private func uptime(_ s: Int) -> String { duration(TimeInterval(s)) }

    private var overall: DS.Tone {
        guard let c = model.core else { return .unavailable }
        if c.dependencies.contains(where: { $0.health == .failed }) || c.phase == .stopped { return .failure }
        return c.phase == .ready ? .ok : .warning
    }

    private var runtime: (DS.Tone, String) {
        guard let c = model.core else { return (.unavailable, "offline") }
        switch c.phase {
        case .ready: return (.ok, "pronto")
        case .safeMode, .maintenance, .suspended, .recovering: return (.warning, phaseName(c.phase))
        case .initializing: return (.working, "avvio")
        default: return (.failure, phaseName(c.phase))
        }
    }

    private var database: (DS.Tone, String) {
        if let e = model.overview?.engine { return e.databaseOK ? (e.pingMs > 250 ? .warning : .ok, "PostgreSQL · \(e.pingMs) ms") : (.failure, "non risponde") }
        guard let d = model.core?.dependencies.first(where: { $0.name == "postgresql" }) else { return (.unavailable, "sconosciuto") }
        switch d.health {
        case .healthy: return (.ok, "sano")
        case .degraded: return (.warning, "degradato")
        case .failed: return (.failure, "guasto")
        case .unknown: return (.unavailable, "sconosciuto")
        }
    }

    private var inference: (DS.Tone, String) {
        guard let o = model.overview else { return (.unavailable, "n/d") }
        guard o.configured else { return (.unavailable, "solo locale") }
        return (o.connectorEnabled ? .ok : .warning, o.connectorEnabled ? o.provider : "\(o.provider) non abilitato")
    }

    private func row(_ name: String, _ s: (DS.Tone, String)) -> some View {
        KeyValueRow(key: name, value: s.1, tone: s.0)
    }
}

// MARK: Right

struct VoiceMonitorPanel: View {
    let model: DashboardViewModel
    @State private var sttReady = false
    var body: some View {
        GlassPanel(title: "Voce", symbol: "mic", tone: mic.0) {
            VStack(alignment: .leading, spacing: 7) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        let (tone, text) = mic
                        HStack(spacing: 6) {
                            StatusDot(tone: tone); Text(text).font(DS.Typeface.body)
                        }
                    }
                    Spacer()
                    WaveformView(level: model.micCapturing ? model.micLevel : nil).frame(width: 110, height: 30)
                }
                KeyValueRow(key: "Riconoscimento", value: sttReady ? "Whisper locale" : "modello non installato", tone: sttReady ? .ok : .unavailable)
                KeyValueRow(key: "Sintesi vocale", value: "voce di sistema macOS", tone: .ok)
                KeyValueRow(key: "Parola di attivazione", value: "non prevista: si usa il pulsante", tone: .unavailable)
            }
        }
        .onAppear { sttReady = (try? WhisperEngine.locate()) != nil }
    }

    private var mic: (DS.Tone, String) {
        if model.micCapturing { return (.ok, "Microfono attivo (solo livello)") }
        switch model.micAccess {
        case .authorized: return (.ok, "Microfono pronto")
        case .notDetermined: return (.unavailable, "Permesso microfono da concedere")
        case .denied, .restricted: return (.warning, "Accesso al microfono negato")
        case .noInputDevice: return (.failure, "Nessun ingresso audio")
        }
    }
}

/// Real input waveform; flat line when nothing is capturing (never a fake signal).
struct WaveformView: View {
    let level: Double?
    @State private var samples: [Double] = Array(repeating: 0, count: 40)
    var body: some View {
        Canvas { ctx, size in
            var p = Path()
            let mid = size.height / 2
            for (i, v) in samples.enumerated() {
                let x = size.width * CGFloat(i) / CGFloat(samples.count - 1)
                let a = CGFloat(v) * size.height / 2
                p.move(to: CGPoint(x: x, y: mid - max(0.5, a)))
                p.addLine(to: CGPoint(x: x, y: mid + max(0.5, a)))
            }
            ctx.stroke(p, with: .color(level == nil ? DS.Palette.neutral.opacity(0.6) : DS.Palette.cyan), lineWidth: 1.5)
        }
        .onChange(of: level) { _, new in
            samples.removeFirst()
            samples.append(new ?? 0)
        }
        .accessibilityHidden(true)
    }
}

struct ActiveModelPanel: View {
    let model: DashboardViewModel
    var body: some View {
        GlassPanel(title: "Modello Attivo", symbol: "brain", tone: (model.overview?.configured ?? false) ? ((model.overview?.connectorEnabled ?? false) ? .ok : .warning) : .unavailable) {
            VStack(alignment: .leading, spacing: 6) {
                if let o = model.overview, o.configured {
                    KeyValueRow(key: "Provider", value: o.provider.uppercased(), tone: o.connectorEnabled ? .ok : .warning)
                    KeyValueRow(key: "Modello", value: o.modelID)
                    KeyValueRow(key: "Richieste AI/min", value: "\(o.requestsLastMinute)")
                    KeyValueRow(key: "Richieste totali", value: "\(o.requestsTotal)")
                    if !o.connectorEnabled {
                        Text("Connettore non abilitato dal proprietario: nessuna richiesta esce dal Mac.")
                            .font(DS.Typeface.caption).foregroundStyle(DS.Palette.warning).fixedSize(horizontal: false, vertical: true)
                    }
                } else {
                    KeyValueRow(key: "Provider", value: model.overview == nil ? "Core non raggiungibile" : "nessun modello configurato", tone: .unavailable)
                    KeyValueRow(key: "Richieste AI/min", value: "n/d")
                }
            }
        }
    }
}

struct MemoryMonitorPanel: View {
    let model: DashboardViewModel
    var body: some View {
        GlassPanel(title: "Memoria", symbol: "externaldrive", tone: persistence.0) {
            VStack(alignment: .leading, spacing: 6) {
                KeyValueRow(
                    key: "Ricordi", value: model.overview?.engine.map { "\($0.memories)" } ?? (model.overview == nil ? "Core non raggiungibile" : "n/d"),
                    tone: model.overview == nil ? .unavailable : .ok)
                KeyValueRow(key: "Ricerca", value: "per parole (nessun embedding)", tone: .ok)
                KeyValueRow(key: "Persistenza", value: persistence.1, tone: persistence.0)
                if let bytes = model.overview?.databaseBytes {
                    KeyValueRow(key: "Database", value: String(format: "%.1f MB", Double(bytes) / 1e6))
                }
                if let used = model.host?.ramUsedBytes, let host = model.host {
                    KeyValueRow(key: "RAM host", value: String(format: "%.1f / %.0f GB", Double(used) / 1e9, Double(host.ramTotalBytes) / 1e9))
                }
            }
        }
    }

    private var persistence: (DS.Tone, String) {
        guard let d = model.core?.dependencies.first(where: { $0.name == "postgresql" }) else { return (.unavailable, "sconosciuta") }
        switch d.health {
        case .healthy: return (.ok, "database sano")
        case .degraded: return (.warning, "degradata")
        case .failed: return (.failure, "guasta")
        case .unknown: return (.unavailable, "sconosciuta")
        }
    }
}

struct ConnectorsPanel: View {
    let model: DashboardViewModel
    var body: some View {
        GlassPanel(title: "Connettori", symbol: "link") {
            VStack(alignment: .leading, spacing: 6) {
                if let g = model.google {
                    KeyValueRow(
                        key: "Google", value: g.state.replacingOccurrences(of: "_", with: " ").lowercased(),
                        tone: g.state == "CONNECTED" ? .ok : (g.state == "DEGRADED" || g.state == "REAUTH_REQUIRED") ? .warning : .unavailable)
                }
                if let o = model.overview {
                    if o.connectors.isEmpty {
                        KeyValueRow(key: "Registrati", value: "nessuno", tone: .unavailable)
                    }
                    ForEach(o.connectors, id: \.host) { c in
                        KeyValueRow(key: c.host, value: c.enabled ? "abilitato" : "non abilitato", tone: c.enabled ? .ok : .warning)
                    }
                    if o.pendingApprovals > 0 {
                        KeyValueRow(key: "Approvazioni in attesa", value: "\(o.pendingApprovals)", tone: .warning)
                    }
                } else {
                    KeyValueRow(key: "Registrati", value: "Core non raggiungibile", tone: .unavailable)
                }
            }
        }
    }
}
