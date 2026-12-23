import AppKit

let output = CommandLine.arguments.dropFirst().first ?? "/tmp/pasteboard-icon.png"
let side = 1024
let image = NSBitmapImageRep(
    bitmapDataPlanes: nil,
    pixelsWide: side,
    pixelsHigh: side,
    bitsPerSample: 8,
    samplesPerPixel: 4,
    hasAlpha: true,
    isPlanar: false,
    colorSpaceName: .deviceRGB,
    bytesPerRow: 0,
    bitsPerPixel: 0
)!

NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
let background = NSBezierPath(roundedRect: NSRect(x: 40, y: 40, width: 944, height: 944), xRadius: 220, yRadius: 220)
NSGradient(colors: [
    NSColor(calibratedRed: 0.08, green: 0.38, blue: 0.82, alpha: 1),
    NSColor(calibratedRed: 0.20, green: 0.72, blue: 0.86, alpha: 1),
])!.draw(in: background, angle: -55)

NSColor.white.withAlphaComponent(0.24).setFill()
NSBezierPath(ovalIn: NSRect(x: 510, y: 500, width: 400, height: 400)).fill()

NSColor.white.setFill()
NSBezierPath(roundedRect: NSRect(x: 304, y: 190, width: 416, height: 600), xRadius: 48, yRadius: 48).fill()
NSBezierPath(roundedRect: NSRect(x: 402, y: 704, width: 220, height: 116), xRadius: 42, yRadius: 42).fill()

NSColor(calibratedRed: 0.15, green: 0.50, blue: 0.84, alpha: 1).setFill()
NSBezierPath(roundedRect: NSRect(x: 344, y: 230, width: 336, height: 500), xRadius: 28, yRadius: 28).fill()

NSColor.white.withAlphaComponent(0.94).setFill()
for (index, width) in [240, 240, 184].enumerated() {
    NSBezierPath(roundedRect: NSRect(x: 392, y: 590 - index * 112, width: width, height: 34), xRadius: 17, yRadius: 17).fill()
}
NSGraphicsContext.restoreGraphicsState()

let data = image.representation(using: .png, properties: [:])!
try! data.write(to: URL(fileURLWithPath: output))
