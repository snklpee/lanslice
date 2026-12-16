// Render an SVG to a square transparent PNG for icon generation.
// Usage: swift gui/scripts/render-svg.swift input.svg output.png [size]
import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 3 else {
    fputs("usage: render-svg.swift input.svg output.png [size]\n", stderr)
    exit(2)
}
let input = args[1]
let output = args[2]
let size = args.count >= 4 ? (Int(args[3]) ?? 1024) : 1024
guard let image = NSImage(contentsOfFile: input) else {
    fputs("render-svg: cannot load \(input)\n", stderr)
    exit(1)
}
guard let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil,
    pixelsWide: size,
    pixelsHigh: size,
    bitsPerSample: 8,
    samplesPerPixel: 4,
    hasAlpha: true,
    isPlanar: false,
    colorSpaceName: .deviceRGB,
    bytesPerRow: 0,
    bitsPerPixel: 0
) else {
    fputs("render-svg: cannot allocate \(size)x\(size) bitmap\n", stderr)
    exit(1)
}
rep.size = NSSize(width: size, height: size)
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
NSColor.clear.setFill()
NSRect(x: 0, y: 0, width: size, height: size).fill()
image.draw(
    in: NSRect(x: 0, y: 0, width: size, height: size),
    from: .zero,
    operation: .sourceOver,
    fraction: 1.0
)
NSGraphicsContext.restoreGraphicsState()
guard let data = rep.representation(using: .png, properties: [:]) else {
    fputs("render-svg: PNG encoding failed\n", stderr)
    exit(1)
}
do {
    try data.write(to: URL(fileURLWithPath: output))
} catch {
    fputs("render-svg: cannot write \(output): \(error)\n", stderr)
    exit(1)
}
