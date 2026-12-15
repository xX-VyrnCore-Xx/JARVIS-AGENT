// Generates the JARVIS app icon (1024x1024 PNG) with CoreGraphics. Deterministic, no assets.
// usage: swift make_icon.swift <out.png>
import AppKit
import CoreGraphics

let size = 1024
let cs = CGColorSpace(name: CGColorSpace.sRGB)!
guard let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { exit(1) }
func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: cs, components: [CGFloat((hex >> 16) & 255) / 255, CGFloat((hex >> 8) & 255) / 255, CGFloat(hex & 255) / 255, a])!
}
let S = CGFloat(size), c = CGPoint(x: S / 2, y: S / 2)

// macOS icon grid: 824pt rounded square centred in 1024 with a soft shadow.
let body = CGRect(x: 100, y: 100, width: 824, height: 824)
let path = CGPath(roundedRect: body, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -14), blur: 28, color: rgb(0x000000, 0.45))
ctx.addPath(path); ctx.setFillColor(rgb(0x030910)); ctx.fillPath()
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(path); ctx.clip()
// Background: deep navy radial.
let bg = CGGradient(colorsSpace: cs, colors: [rgb(0x0E2A40), rgb(0x071522), rgb(0x02060C)] as CFArray, locations: [0, 0.55, 1])!
ctx.drawRadialGradient(bg, startCenter: CGPoint(x: c.x, y: c.y + 60), startRadius: 0, endCenter: c, endRadius: 560, options: .drawsAfterEndLocation)
// Fine grid.
ctx.setStrokeColor(rgb(0x00C8FF, 0.05)); ctx.setLineWidth(2)
for i in stride(from: 100, through: 924, by: 48) {
    ctx.move(to: CGPoint(x: CGFloat(i), y: 100)); ctx.addLine(to: CGPoint(x: CGFloat(i), y: 924))
    ctx.move(to: CGPoint(x: 100, y: CGFloat(i))); ctx.addLine(to: CGPoint(x: 924, y: CGFloat(i)))
}
ctx.strokePath()

// Glow halo.
let halo = CGGradient(colorsSpace: cs, colors: [rgb(0x00C8FF, 0.55), rgb(0x1677FF, 0.18), rgb(0x1677FF, 0)] as CFArray, locations: [0, 0.5, 1])!
ctx.drawRadialGradient(halo, startCenter: c, startRadius: 0, endCenter: c, endRadius: 430, options: [])

func ring(_ r: CGFloat, _ w: CGFloat, _ color: CGColor, dash: [CGFloat] = [], glow: CGFloat = 0) {
    ctx.saveGState()
    if glow > 0 { ctx.setShadow(offset: .zero, blur: glow, color: rgb(0x00C8FF, 0.9)) }
    ctx.setStrokeColor(color); ctx.setLineWidth(w); ctx.setLineDash(phase: 0, lengths: dash)
    ctx.addArc(center: c, radius: r, startAngle: 0, endAngle: .pi * 2, clockwise: false); ctx.strokePath()
    ctx.restoreGState()
}
func arc(_ r: CGFloat, _ w: CGFloat, _ from: CGFloat, _ to: CGFloat, _ color: CGColor, glow: CGFloat = 0) {
    ctx.saveGState()
    if glow > 0 { ctx.setShadow(offset: .zero, blur: glow, color: color) }
    ctx.setStrokeColor(color); ctx.setLineWidth(w); ctx.setLineCap(.round)
    ctx.addArc(center: c, radius: r, startAngle: from * .pi / 180, endAngle: to * .pi / 180, clockwise: false); ctx.strokePath()
    ctx.restoreGState()
}

// Outer ticks.
ctx.saveGState()
ctx.setStrokeColor(rgb(0x00C8FF, 0.55)); ctx.setLineWidth(5); ctx.setLineCap(.round)
for i in 0..<60 {
    let a = CGFloat(i) * .pi / 30, len: CGFloat = i % 5 == 0 ? 30 : 14
    let r0: CGFloat = 372
    ctx.move(to: CGPoint(x: c.x + cos(a) * r0, y: c.y + sin(a) * r0))
    ctx.addLine(to: CGPoint(x: c.x + cos(a) * (r0 + len), y: c.y + sin(a) * (r0 + len)))
}
ctx.strokePath(); ctx.restoreGState()

ring(335, 4, rgb(0x1677FF, 0.7))
arc(300, 26, 20, 150, rgb(0x00C8FF), glow: 30)
arc(300, 26, 200, 330, rgb(0x00C8FF), glow: 30)
arc(300, 8, 160, 190, rgb(0xFF9500), glow: 14)
arc(300, 8, 340, 10, rgb(0xFF9500), glow: 14)
ring(238, 5, rgb(0x00C8FF, 0.55), dash: [4, 14])
arc(200, 18, 100, 260, rgb(0x1677FF), glow: 20)
arc(200, 18, 280, 80, rgb(0x1677FF, 0.55), glow: 12)

// Core: bright sphere.
let core = CGGradient(colorsSpace: cs, colors: [rgb(0xFFFFFF), rgb(0xBFF1FF), rgb(0x00C8FF), rgb(0x1677FF, 0.0)] as CFArray, locations: [0, 0.25, 0.6, 1])!
ctx.drawRadialGradient(core, startCenter: c, startRadius: 0, endCenter: c, endRadius: 150, options: [])
ring(118, 6, rgb(0xEDF5FF, 0.9), glow: 22)

// "J" monogram, built from strokes so no font dependency.
ctx.saveGState()
ctx.setStrokeColor(rgb(0x03111C)); ctx.setLineWidth(30); ctx.setLineCap(.round); ctx.setLineJoin(.round)
let jx = c.x + 8
ctx.move(to: CGPoint(x: jx - 38, y: c.y + 56)); ctx.addLine(to: CGPoint(x: jx + 38, y: c.y + 56))
ctx.move(to: CGPoint(x: jx, y: c.y + 56)); ctx.addLine(to: CGPoint(x: jx, y: c.y - 30))
ctx.addCurve(to: CGPoint(x: jx - 44, y: c.y - 62), control1: CGPoint(x: jx, y: c.y - 54), control2: CGPoint(x: jx - 20, y: c.y - 62))
ctx.strokePath(); ctx.restoreGState()

// Glass sheen + hairline edge.
let sheen = CGGradient(colorsSpace: cs, colors: [rgb(0xFFFFFF, 0.14), rgb(0xFFFFFF, 0)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(sheen, start: CGPoint(x: c.x, y: 924), end: CGPoint(x: c.x, y: 560), options: [])
ctx.restoreGState()
ctx.addPath(path); ctx.setStrokeColor(rgb(0x00C8FF, 0.35)); ctx.setLineWidth(3); ctx.strokePath()

let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
let png = rep.representation(using: .png, properties: [:])!
try png.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
