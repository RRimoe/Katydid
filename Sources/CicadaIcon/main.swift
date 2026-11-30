import AppKit

let orange = NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 1)
let ink = NSColor(srgbRed: 0.082, green: 0.09, blue: 0.11, alpha: 1)

enum CicadaLogo {
    static let teal = rgb(0x00D28B)
    static let ink = rgb(0x15171C)
    static let white = CGColor(gray: 1, alpha: 1)

    static func rgb(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
        CGColor(srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }
    static func gradient(_ stops: [(UInt32, CGFloat)], at locations: [CGFloat]) -> CGGradient {
        CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: stops.map { rgb($0.0, $0.1) } as CFArray,
                   locations: locations)!
    }
    static func boltPath() -> CGPath {
        let p = CGMutablePath()
        let pts: [(CGFloat, CGFloat)] = [
            (34, 21), (46, 21), (46, 40), (62, 21), (74, 21), (57, 44), (65, 44),
            (55, 55), (74, 78), (61, 78), (49, 60), (33, 80), (42, 59), (34, 59),
        ]
        p.move(to: CGPoint(x: pts[0].0, y: pts[0].1))
        for pt in pts.dropFirst() { p.addLine(to: CGPoint(x: pt.0, y: pt.1)) }
        p.closeSubpath()
        return p
    }
    static let bars: [(CGFloat, CGFloat, CGFloat)] = [
        (8.5, 48.8, 2.4), (12, 47.2, 5.6), (15.5, 44.2, 11.6), (19, 40.5, 19),
        (22.5, 36.5, 27), (26, 42.5, 15), (29.5, 34, 32),
        (63.5, 48.2, 3.6), (67, 44, 12), (70.5, 39.5, 21), (74, 34.5, 31),
        (77.5, 42, 16), (81, 37.5, 25), (84.5, 43, 14), (88, 46.2, 7.6), (91.5, 48.8, 2.4),
    ]
    static func drawBubbles(_ c: CGContext, color: CGColor, arrowColor: CGColor) {
        c.setFillColor(color)
        c.addPath(CGPath(roundedRect: CGRect(x: 37.5, y: 42.8, width: 13, height: 8.8), cornerWidth: 2.2, cornerHeight: 2.2, transform: nil))
        c.move(to: CGPoint(x: 43, y: 51.6)); c.addLine(to: CGPoint(x: 39.3, y: 54.6)); c.addLine(to: CGPoint(x: 39.3, y: 51.6)); c.closeSubpath()
        c.addPath(CGPath(roundedRect: CGRect(x: 44, y: 49.4, width: 13, height: 8.8), cornerWidth: 2.2, cornerHeight: 2.2, transform: nil))
        c.move(to: CGPoint(x: 50.7, y: 58.2)); c.addLine(to: CGPoint(x: 54.4, y: 61.2)); c.addLine(to: CGPoint(x: 54.4, y: 58.2)); c.closeSubpath()
        c.fillPath()
        c.setStrokeColor(arrowColor); c.setLineWidth(1.8); c.setLineCap(.round); c.setLineJoin(.round)
        c.move(to: CGPoint(x: 47.8, y: 47.2)); c.addLine(to: CGPoint(x: 42.2, y: 47.2))
        c.move(to: CGPoint(x: 44.6, y: 44.8)); c.addLine(to: CGPoint(x: 41.8, y: 47.2)); c.addLine(to: CGPoint(x: 44.6, y: 49.6))
        c.move(to: CGPoint(x: 46.7, y: 53.8)); c.addLine(to: CGPoint(x: 52.3, y: 53.8))
        c.move(to: CGPoint(x: 49.9, y: 51.4)); c.addLine(to: CGPoint(x: 52.7, y: 53.8)); c.addLine(to: CGPoint(x: 49.9, y: 56.2))
        c.strokePath()
    }

    static func drawIcon(_ c: CGContext, unit: CGFloat) {
        c.saveGState()
        c.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: 100, height: 100), cornerWidth: 23, cornerHeight: 23, transform: nil))
        c.clip()
        c.drawLinearGradient(gradient([(0xFFFFFF, 1), (0xF2F5F8, 1)], at: [0, 1]),
                             start: .zero, end: CGPoint(x: 100, y: 100), options: [])
        c.saveGState()
        c.addPath(boltPath())
        for (x, y, h) in bars {
            c.addPath(CGPath(roundedRect: CGRect(x: x, y: y, width: 2.2, height: h), cornerWidth: 1.1, cornerHeight: 1.1, transform: nil))
        }
        c.clip()
        c.drawLinearGradient(gradient([(0xA8F01A, 1), (0x00D28B, 1), (0x008BFF, 1)], at: [0, 0.5, 1]),
                             start: CGPoint(x: 8, y: 15), end: CGPoint(x: 92, y: 85), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        c.restoreGState()
        drawBubbles(c, color: ink, arrowColor: teal)
        c.restoreGState()
    }
}

func render(_ px: Int, dev: Bool, ios: Bool = false) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                               bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px) / 1024
    let body = ios ? NSRect(x: -80 * s, y: -80 * s, width: 1184 * s, height: 1184 * s) : NSRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s)
    let squircle = ios ? NSBezierPath(rect: NSRect(x: 0, y: 0, width: 1024 * s, height: 1024 * s))
        : NSBezierPath(roundedRect: body, xRadius: 185 * s, yRadius: 185 * s)
    if !ios {
        let shadow = NSShadow()
        shadow.shadowBlurRadius = 20 * s
        shadow.shadowOffset = NSSize(width: 0, height: -8 * s)
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.25)
        shadow.set()
    }
    orange.setFill()
    squircle.fill()
    NSShadow().set()

    let c = NSGraphicsContext.current!.cgContext
    c.saveGState()
    c.translateBy(x: body.minX, y: body.maxY)
    c.scaleBy(x: body.width / 100, y: -body.height / 100)
    CicadaLogo.drawIcon(c, unit: body.width / 100)
    c.restoreGState()

    if dev {
        NSGraphicsContext.saveGraphicsState()
        squircle.addClip()
        ink.setFill()
        let band = ios ? NSRect(x: 0, y: 0, width: 1024 * s, height: 190 * s) : NSRect(x: body.minX, y: body.minY, width: body.width, height: 170 * s)
        band.fill()
        let font = NSFont.systemFont(ofSize: 110 * s, weight: .heavy)
        let text = NSAttributedString(string: "DEV", attributes: [
            .font: font, .foregroundColor: NSColor.white, .kern: 14 * s,
        ])
        let size = text.size()
        text.draw(at: NSPoint(x: band.midX - size.width / 2 + 7 * s, y: band.minY + (band.height - size.height) / 2 + 6 * s))
        NSGraphicsContext.restoreGraphicsState()
    }
    NSGraphicsContext.restoreGraphicsState()
    if ios, let image = rep.cgImage,
       let opaque = CGContext(data: nil, width: px, height: px, bitsPerComponent: 8, bytesPerRow: 0,
                              space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) {
        opaque.draw(image, in: CGRect(x: 0, y: 0, width: px, height: px))
        if let flat = opaque.makeImage() { return NSBitmapImageRep(cgImage: flat).representation(using: .png, properties: [:])! }
    }
    return rep.representation(using: .png, properties: [:])!
}

let args = Array(CommandLine.arguments.dropFirst())
let dev = args.contains("--dev")
if let i = args.firstIndex(of: "--ios"), i + 1 < args.count {
    try render(1024, dev: dev, ios: true).write(to: URL(fileURLWithPath: args[i + 1]))
    exit(0)
}
let out = URL(fileURLWithPath: args.first { $0 != "--dev" } ?? "AppIcon.iconset")
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try render(size, dev: dev).write(to: out.appendingPathComponent("icon_\(size)x\(size).png"))
    try render(size * 2, dev: dev).write(to: out.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
