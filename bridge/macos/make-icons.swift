// Draws the walkie-talkie icons: the 1024 px master of AppIcon.icns and the
// Status Menu template images (one per StatusIcon, 18 × 18 pt @2x).
// Usage: swift macos/make-icons.swift <out-dir>   (see scripts/make-icons.sh)
import AppKit

let outDir = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? ".")

/// The walkie-talkie in a 44 × 100 unit box (origin bottom-left), filled with
/// `color`; the screen and speaker slots are cut out (transparent).
func walkieTalkie(_ color: NSColor, in rect: NSRect) -> NSImage {
    NSImage(size: rect.size, flipped: false) { _ in
        let sx = rect.width / 44, sy = rect.height / 100
        func r(_ x0: CGFloat, _ y0: CGFloat, _ x1: CGFloat, _ y1: CGFloat, _ radius: CGFloat) -> NSBezierPath {
            NSBezierPath(roundedRect: NSRect(x: x0 * sx, y: y0 * sy, width: (x1 - x0) * sx, height: (y1 - y0) * sy),
                         xRadius: radius * sx, yRadius: radius * sx)
        }
        color.setFill()
        r(28, 70, 35, 100, 3.5).fill()   // antenna
        r(5, 0, 44, 78, 8).fill()        // body
        r(0, 34, 7, 56, 2).fill()        // push-to-talk button
        NSGraphicsContext.current?.compositingOperation = .destinationOut
        r(13, 52, 36, 68, 3).fill()      // screen
        r(13, 36, 36, 42, 3).fill()      // speaker slots
        r(13, 24, 36, 30, 3).fill()
        r(13, 12, 36, 18, 3).fill()
        return true
    }
}

func symbol(_ name: String, points: CGFloat, weight: NSFont.Weight, color: NSColor) -> NSImage {
    let config = NSImage.SymbolConfiguration(pointSize: points, weight: weight)
        .applying(.init(paletteColors: [color]))
    return NSImage(systemSymbolName: name, accessibilityDescription: nil)!
        .withSymbolConfiguration(config)!
}

func writePNG(_ image: NSImage, pixels: Int, to name: String) {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = image.size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    image.draw(in: NSRect(origin: .zero, size: image.size))
    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: outDir.appendingPathComponent(name))
}

// App icon: white walkie-talkie with radio waves on a blue tile.
let appIcon = NSImage(size: NSSize(width: 1024, height: 1024), flipped: false) { rect in
    let tile = rect.insetBy(dx: 100, dy: 100)  // macOS icon grid: 824 px tile
    NSGradient(
        starting: NSColor(srgbRed: 0.22, green: 0.55, blue: 1.0, alpha: 1),
        ending: NSColor(srgbRed: 0.10, green: 0.27, blue: 0.75, alpha: 1)
    )!.draw(in: NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185), angle: -90)
    let body = NSRect(x: 300, y: 205, width: 268, height: 610)
    walkieTalkie(.white, in: body).draw(in: body)
    let waves = symbol("wave.3.right", points: 240, weight: .bold, color: .white)
    waves.draw(in: NSRect(x: 600, y: 470, width: waves.size.width, height: waves.size.height))
    return true
}
writePNG(appIcon, pixels: 1024, to: "AppIcon-1024.png")

// Status Menu: 18 × 18 pt template images. The walkie-talkie sits left so
// the state badge (bottom right) or the waves (right) never overlap it.
let pt: CGFloat = 18
let bodyRect = NSRect(x: 1, y: 0.5, width: 7.5, height: 17)

func menuIcon(_ draw: @escaping () -> Void = {}) -> NSImage {
    NSImage(size: NSSize(width: pt, height: pt), flipped: false) { _ in
        walkieTalkie(.black, in: bodyRect).draw(in: bodyRect)
        draw()
        return true
    }
}

func badge(_ name: String, size: CGFloat) -> () -> Void {
    {
        let image = symbol(name, points: size, weight: .bold, color: .black)
        let s = image.size
        image.draw(in: NSRect(x: pt - 0.5 - s.width, y: 0.5, width: s.width, height: s.height))
    }
}

let waves: () -> Void = {
    let image = symbol("wave.3.right", points: 7, weight: .semibold, color: .black)
    let s = image.size
    image.draw(in: NSRect(x: pt - 0.5 - s.width, y: 10.5 - s.height / 2, width: s.width, height: s.height))
}

writePNG(menuIcon(), pixels: 36, to: "menubar-ready.png")
writePNG(menuIcon(waves), pixels: 36, to: "menubar-session.png")
writePNG(menuIcon(badge("hourglass", size: 7)), pixels: 36, to: "menubar-loading.png")
writePNG(menuIcon(badge("pause.fill", size: 7)), pixels: 36, to: "menubar-paused.png")
writePNG(menuIcon(badge("exclamationmark", size: 9)), pixels: 36, to: "menubar-attention.png")
