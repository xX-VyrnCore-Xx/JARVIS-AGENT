import SwiftUI

/// Procedural environment: night gradient, ambient cyan light, perspective floor with reflections of
/// the core, symmetric architectural beams and the circular platform under the core. Everything is
/// drawn with vector geometry and gradients; no bitmap is used.
struct FuturisticBackgroundView: View {
    let coreCenter: CGPoint
    let coreSize: CGFloat
    let glow: Double  // 0...1 reflection strength, follows the core's real brightness
    let animated: Bool

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 15, paused: !animated)) { tl in
            Canvas(rendersAsynchronously: true) { ctx, size in
                draw(&ctx, size, t: animated ? tl.date.timeIntervalSinceReferenceDate : 0)
            }
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }

    private func draw(_ ctx: inout GraphicsContext, _ size: CGSize, t: Double) {
        let w = size.width, h = size.height
        let rect = CGRect(origin: .zero, size: size)
        let horizon = h * 0.64
        let vp = CGPoint(x: w / 2, y: horizon)

        // Night gradient.
        ctx.fill(
            Path(rect),
            with: .linearGradient(
                Gradient(colors: [DS.Palette.background, Color(hex: 0x050F1C), Color(hex: 0x020609)]),
                startPoint: .zero, endPoint: CGPoint(x: 0, y: h)))

        // Ambient cyan light from the sides and under the header.
        for x in [0.0, w] {
            ctx.fill(
                Path(rect),
                with: .radialGradient(
                    Gradient(colors: [DS.Palette.cyan.opacity(0.16), DS.Palette.blue.opacity(0.06), .clear]),
                    center: CGPoint(x: x, y: h * 0.42), startRadius: 0, endRadius: w * 0.42))
        }
        ctx.fill(
            Path(rect),
            with: .radialGradient(
                Gradient(colors: [DS.Palette.cyan.opacity(0.10), .clear]),
                center: CGPoint(x: w / 2, y: 0), startRadius: 0, endRadius: w * 0.35))

        // Large circular frame around the core (the architectural ring seen behind it).
        let frameR = max(coreSize * 0.78, 10)
        for (i, alpha) in [0.22, 0.10].enumerated() {
            let r = frameR + CGFloat(i) * 26
            var arc = Path()
            arc.addArc(center: coreCenter, radius: r, startAngle: .degrees(-62), endAngle: .degrees(62), clockwise: false)
            arc.addArc(center: coreCenter, radius: r, startAngle: .degrees(118), endAngle: .degrees(242), clockwise: false)
            ctx.stroke(arc, with: .color(DS.Palette.cyan.opacity(alpha)), lineWidth: i == 0 ? 1.6 : 1)
        }

        // Symmetric architecture: converging beams and glowing strips on both sides.
        for side in [-1.0, 1.0] {
            for i in 0..<5 {
                let f = CGFloat(i) / 5
                let x0 = w / 2 + CGFloat(side) * (w * (0.52 - 0.05 * f))
                let x1 = w / 2 + CGFloat(side) * (w * (0.16 + 0.065 * f))
                var beam = Path()
                beam.move(to: CGPoint(x: x0, y: 0))
                beam.addLine(to: CGPoint(x: x1, y: horizon))
                let pulse = 0.5 + 0.5 * sin(t * 0.4 + Double(i) * 0.9)
                ctx.stroke(beam, with: .color(DS.Palette.blue.opacity(0.05 + 0.05 * pulse)), lineWidth: 1)
            }
            // Vertical light strip integrated into the wall.
            let sx = w / 2 + CGFloat(side) * w * 0.455
            let strip = CGRect(x: sx - 1.5, y: h * 0.2, width: 3, height: h * 0.4)
            ctx.fill(
                Path(roundedRect: strip, cornerRadius: 1.5),
                with: .linearGradient(
                    Gradient(colors: [.clear, DS.Palette.cyan.opacity(0.55), .clear]),
                    startPoint: CGPoint(x: sx, y: strip.minY), endPoint: CGPoint(x: sx, y: strip.maxY)))
        }

        // Floor: reflective plane below the horizon with perspective grid.
        let floor = CGRect(x: 0, y: horizon, width: w, height: h - horizon)
        ctx.fill(
            Path(floor),
            with: .linearGradient(
                Gradient(colors: [Color(hex: 0x061424).opacity(0.85), Color(hex: 0x02060C)]),
                startPoint: CGPoint(x: 0, y: horizon), endPoint: CGPoint(x: 0, y: h)))
        var grid = Path()
        for i in -12...12 {
            grid.move(to: vp)
            grid.addLine(to: CGPoint(x: w / 2 + CGFloat(i) * w * 0.16, y: h))
        }
        var depth = 0.0
        for k in 1...9 {
            depth = pow(Double(k) / 9, 2.1)
            let y = horizon + (h - horizon) * CGFloat(depth)
            grid.move(to: CGPoint(x: 0, y: y)); grid.addLine(to: CGPoint(x: w, y: y))
        }
        ctx.stroke(grid, with: .color(DS.Palette.cyan.opacity(0.05)), lineWidth: 0.8)
        ctx.stroke(
            Path {
                $0.move(to: CGPoint(x: 0, y: horizon)); $0.addLine(to: CGPoint(x: w, y: horizon))
            },
            with: .linearGradient(
                Gradient(colors: [.clear, DS.Palette.cyan.opacity(0.35), .clear]),
                startPoint: CGPoint(x: 0, y: horizon), endPoint: CGPoint(x: w, y: horizon)), lineWidth: 1)

        // Platform under the core and the reflection of the core's own light on the floor.
        let px = coreCenter.x
        let py = coreCenter.y + coreSize * 0.5
        let pw = coreSize * 0.62
        let reflection = 0.18 + 0.30 * glow
        ctx.fill(
            Path(ellipseIn: CGRect(x: px - pw * 1.7, y: py - pw * 0.28, width: pw * 3.4, height: pw * 0.56)),
            with: .radialGradient(
                Gradient(colors: [DS.Palette.orange.opacity(reflection), DS.Palette.orange.opacity(reflection * 0.25), .clear]),
                center: CGPoint(x: px, y: py), startRadius: 0, endRadius: pw * 1.7))
        let breathe = 0.5 + 0.5 * sin(t * 0.6)
        for (i, (scale, color, lw)) in [(1.35, DS.Palette.cyan, 1.8), (1.05, DS.Palette.cyan, 1.0), (0.78, DS.Palette.orange, 2.2), (0.5, DS.Palette.gold, 1.2)].enumerated() {
            let rw = pw * scale
            let rh = rw * 0.2
            let e = Path(ellipseIn: CGRect(x: px - rw, y: py - rh, width: rw * 2, height: rh * 2))
            let a = i >= 2 ? 0.45 + 0.35 * glow + 0.1 * breathe : 0.55
            ctx.stroke(e, with: .color(color.opacity(a)), style: StrokeStyle(lineWidth: lw, dash: i == 1 ? [3, 6] : [], dashPhase: CGFloat(t * 6)))
        }
        // Light shaft rising from the platform into the core.
        let shaft = CGRect(x: px - 2, y: coreCenter.y, width: 4, height: py - coreCenter.y)
        ctx.fill(
            Path(shaft),
            with: .linearGradient(
                Gradient(colors: [.clear, DS.Palette.orange.opacity(0.35 * (0.4 + glow))]),
                startPoint: CGPoint(x: px, y: shaft.minY), endPoint: CGPoint(x: px, y: shaft.maxY)))

        // Slow drifting dust, deterministic positions.
        var rng = SystemSeed(seed: 7)
        for _ in 0..<36 {
            let bx = rng.next() * w, by = rng.next() * h * 0.8
            let sp = 4 + rng.next() * 8
            let x = (bx + t * sp).truncatingRemainder(dividingBy: w)
            let y = by + sin(t * 0.2 + bx) * 6
            let a = 0.05 + 0.10 * rng.next()
            ctx.fill(Path(ellipseIn: CGRect(x: x, y: y, width: 1.6, height: 1.6)), with: .color(DS.Palette.cyan.opacity(a)))
        }

        // Vignette keeps the panels legible.
        ctx.fill(
            Path(rect),
            with: .radialGradient(
                Gradient(colors: [.clear, Color.black.opacity(0.55)]),
                center: CGPoint(x: w / 2, y: h * 0.45), startRadius: min(w, h) * 0.45, endRadius: max(w, h) * 0.75))
    }
}

private struct SystemSeed {
    var s: UInt64
    init(seed: UInt64) { s = seed &* 0x9E37_79B9_7F4A_7C15 }
    mutating func next() -> Double {
        s = s &* 6364136223846793005 &+ 1442695040888963407
        return Double(s >> 33) / Double(1 << 31)
    }
}
