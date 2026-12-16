import SwiftUI

/// Single source of truth for the visual language (REQ-DS-001). Views never hardcode a colour,
/// spacing or duration; they reference tokens, so a change here propagates everywhere.
enum DS {
    enum Palette {
        static let background = Color(hex: 0x030910)
        static let surface = Color(hex: 0x071522)
        static let elevated = Color(hex: 0x102334)
        static let cyan = Color(hex: 0x00C8FF)
        static let blue = Color(hex: 0x1677FF)
        static let orange = Color(hex: 0xFF9500)
        static let gold = Color(hex: 0xFFD166)
        static let textPrimary = Color(hex: 0xEDF5FF)
        static let textSecondary = Color(hex: 0x91A8BE)
        static let success = Color(hex: 0x00D68F)
        static let warning = Color(hex: 0xFFB020)
        static let error = Color(hex: 0xFF5252)
        /// Muted state used for "not available" / "unknown": never green.
        static let neutral = Color(hex: 0x5B7189)
    }

    enum Space {
        static let xs: CGFloat = 4, s: CGFloat = 8, m: CGFloat = 12, l: CGFloat = 16, xl: CGFloat = 24, xxl: CGFloat = 32
    }

    enum Radius {
        static let panel: CGFloat = 14, control: CGFloat = 10, chip: CGFloat = 6
    }

    enum Line {
        static let hairline: CGFloat = 1, glow: CGFloat = 1.5
    }

    enum Typeface {
        static let title = Font.system(size: 13, weight: .semibold, design: .default)
        static let body = Font.system(size: 12, weight: .regular)
        static let caption = Font.system(size: 11, weight: .regular)
        static let metric = Font.system(size: 12, weight: .medium, design: .monospaced)
        static let wordmark = Font.system(size: 30, weight: .light, design: .default)
        static let tagline = Font.system(size: 10, weight: .regular)
    }

    enum Motion {
        static let quick = Animation.easeOut(duration: 0.18)
        static let smooth = Animation.easeInOut(duration: 0.35)
        static let select = Animation.spring(response: 0.35, dampingFraction: 0.8)
    }

    enum Layout {
        static let panelWidth: CGFloat = 300
        static let headerHeight: CGFloat = 64
        static let navHeight: CGFloat = 38
        static let statusBarHeight: CGFloat = 34
        static let minWidth: CGFloat = 1180
        static let minHeight: CGFloat = 720
    }

    /// Status colour AND shape: colour is never the only carrier (REQ-DS-004).
    enum Tone {
        case ok, working, warning, failure, unavailable

        var color: Color {
            switch self {
            case .ok: Palette.success
            case .working: Palette.cyan
            case .warning: Palette.warning
            case .failure: Palette.error
            case .unavailable: Palette.neutral
            }
        }

        var symbol: String {
            switch self {
            case .ok: "checkmark.circle.fill"
            case .working: "arrow.triangle.2.circlepath"
            case .warning: "exclamationmark.triangle.fill"
            case .failure: "xmark.octagon.fill"
            case .unavailable: "minus.circle"
            }
        }

        var label: String {
            switch self {
            case .ok: "OK"
            case .working: "In corso"
            case .warning: "Attenzione"
            case .failure: "Errore"
            case .unavailable: "Non disponibile"
            }
        }
    }
}

extension Color {
    init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255,
            opacity: opacity
        )
    }
}

/// Semi-transparent dark panel with a thin luminous border and a diagonal edge cut, as in the reference.
struct PanelShape: Shape {
    var cut: CGFloat = 14
    func path(in r: CGRect) -> Path {
        var p = Path()
        p.move(to: CGPoint(x: r.minX + DS.Radius.panel, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX - cut, y: r.minY))
        p.addLine(to: CGPoint(x: r.maxX, y: r.minY + cut))
        p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - DS.Radius.panel))
        p.addQuadCurve(to: CGPoint(x: r.maxX - DS.Radius.panel, y: r.maxY), control: CGPoint(x: r.maxX, y: r.maxY))
        p.addLine(to: CGPoint(x: r.minX + DS.Radius.panel, y: r.maxY))
        p.addQuadCurve(to: CGPoint(x: r.minX, y: r.maxY - DS.Radius.panel), control: CGPoint(x: r.minX, y: r.maxY))
        p.addLine(to: CGPoint(x: r.minX, y: r.minY + DS.Radius.panel))
        p.addQuadCurve(to: CGPoint(x: r.minX + DS.Radius.panel, y: r.minY), control: CGPoint(x: r.minX, y: r.minY))
        p.closeSubpath()
        return p
    }
}

struct GlassPanel<Content: View>: View {
    let title: String
    var symbol: String?
    /// Optional state of the whole box, shown at the right of the title.
    var tone: DS.Tone?
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: DS.Space.s) {
            HStack(spacing: DS.Space.s) {
                if let symbol {
                    Image(systemName: symbol)
                        .foregroundStyle(DS.Palette.cyan)
                        .accessibilityHidden(true)
                }
                Text(title).font(DS.Typeface.title).foregroundStyle(DS.Palette.textPrimary)
                Spacer(minLength: 0)
                if let tone { StatusDot(tone: tone) }
            }
            Rectangle().fill(LinearGradient(colors: [DS.Palette.cyan.opacity(0.35), .clear], startPoint: .leading, endPoint: .trailing)).frame(height: 1)
            content()
        }
        .padding(DS.Space.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            PanelShape()
                .fill(LinearGradient(colors: [DS.Palette.elevated.opacity(0.62), DS.Palette.surface.opacity(0.72)], startPoint: .top, endPoint: .bottom))
                .background(.ultraThinMaterial.opacity(0.35), in: PanelShape())
        }
        .overlay {
            PanelShape()
                .stroke(
                    LinearGradient(colors: [DS.Palette.cyan.opacity(0.65), DS.Palette.blue.opacity(0.18), DS.Palette.cyan.opacity(0.35)], startPoint: .topLeading, endPoint: .bottomTrailing),
                    lineWidth: DS.Line.hairline)
        }
        .shadow(color: DS.Palette.cyan.opacity(0.10), radius: 10)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
    }
}

/// Status marker: shape + colour + (optional) text.
struct StatusDot: View {
    let tone: DS.Tone
    var body: some View {
        Image(systemName: tone.symbol)
            .font(.system(size: 11, weight: .bold))
            .foregroundStyle(tone.color)
            .accessibilityLabel(tone.label)
    }
}

struct MeterBar: View {
    let fraction: Double?
    var tint: Color = DS.Palette.cyan
    var body: some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(DS.Palette.textSecondary.opacity(0.18))
                if let f = fraction {
                    Capsule()
                        .fill(LinearGradient(colors: [tint.opacity(0.7), tint], startPoint: .leading, endPoint: .trailing))
                        .frame(width: max(3, g.size.width * min(1, max(0, f))))
                        .shadow(color: tint.opacity(0.5), radius: 3)
                }
            }
        }
        .frame(height: 5)
        .animation(DS.Motion.smooth, value: fraction)
    }
}
