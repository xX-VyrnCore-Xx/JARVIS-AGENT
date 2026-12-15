// Draws the DMG window background (660x400 pt) at @1x and @2x. usage: swift make_dmg_background.swift <out-prefix>
import AppKit
import CoreGraphics

func render(scale: CGFloat, to path: String) {
    let w = Int(660 * scale), h = Int(400 * scale)
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.scaleBy(x: scale, y: scale)
    func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
        CGColor(colorSpace: cs, components: [CGFloat((hex >> 16) & 255) / 255, CGFloat((hex >> 8) & 255) / 255, CGFloat(hex & 255) / 255, a])!
    }
    let bg = CGGradient(colorsSpace: cs, colors: [rgb(0x0E2A40), rgb(0x071522), rgb(0x02060C)] as CFArray, locations: [0, 0.55, 1])!
    ctx.drawRadialGradient(bg, startCenter: CGPoint(x: 330, y: 230), startRadius: 0, endCenter: CGPoint(x: 330, y: 200), endRadius: 460, options: .drawsAfterEndLocation)
    ctx.setStrokeColor(rgb(0x00C8FF, 0.05)); ctx.setLineWidth(1)
    for i in stride(from: 0, through: 660, by: 30) { ctx.move(to: CGPoint(x: i, y: 0)); ctx.addLine(to: CGPoint(x: i, y: 400)) }
    for i in stride(from: 0, through: 400, by: 30) { ctx.move(to: CGPoint(x: 0, y: i)); ctx.addLine(to: CGPoint(x: 660, y: i)) }
    ctx.strokePath()
    // Arrow between the two icon slots (icons sit at y=190 from the top => y=210 in CG coordinates).
    ctx.saveGState()
    ctx.setShadow(offset: .zero, blur: 14, color: rgb(0x00C8FF, 0.9))
    ctx.setStrokeColor(rgb(0x00C8FF)); ctx.setLineWidth(5); ctx.setLineCap(.round); ctx.setLineJoin(.round)
    ctx.setLineDash(phase: 0, lengths: [2, 14])
    ctx.move(to: CGPoint(x: 255, y: 210)); ctx.addLine(to: CGPoint(x: 395, y: 210)); ctx.strokePath()
    ctx.setLineDash(phase: 0, lengths: [])
    ctx.move(to: CGPoint(x: 380, y: 232)); ctx.addLine(to: CGPoint(x: 412, y: 210)); ctx.addLine(to: CGPoint(x: 380, y: 188)); ctx.strokePath()
    ctx.restoreGState()
    func text(_ s: String, size: CGFloat, weight: NSFont.Weight, color: NSColor, y: CGFloat) {
        let a = NSAttributedString(string: s, attributes: [.font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color])
        let line = CTLineCreateWithAttributedString(a)
        let b = CTLineGetBoundsWithOptions(line, [])
        ctx.textPosition = CGPoint(x: 330 - b.width / 2, y: y)
        CTLineDraw(line, ctx)
    }
    text("Trascina JARVIS in Applicazioni", size: 22, weight: .light, color: NSColor(red: 0.93, green: 0.96, blue: 1, alpha: 1), y: 330)
    text("Poi aprilo dalla cartella Applicazioni: la configurazione guidata parte da sola.", size: 12, weight: .regular, color: NSColor(red: 0.57, green: 0.66, blue: 0.75, alpha: 1), y: 300)
    text("Prima apertura: tasto destro su JARVIS → Apri (l'app non è notarizzata da Apple).", size: 11, weight: .regular, color: NSColor(red: 1, green: 0.69, blue: 0.13, alpha: 1), y: 34)
    let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    rep.size = NSSize(width: 660, height: 400)
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}
let prefix = CommandLine.arguments[1]
render(scale: 1, to: prefix + ".png"); render(scale: 2, to: prefix + "@2x.png")
