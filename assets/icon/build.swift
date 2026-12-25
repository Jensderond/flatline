// Builds Flatline.icns, favicon.ico and touch-icon.png from the SVG files in this folder.
// Run on a Mac: swift assets/icon/build.swift
// Needs only what a Rust build on macOS needs too: Apple's command line tools.
import AppKit

let folder = URL(fileURLWithPath: #filePath).deletingLastPathComponent()

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

/// Draws one SVG at `size` pixels. `shadow` adds the soft shadow of a Mac icon.
func png(_ name: String, _ size: Int, shadow: Bool = false) -> Data {
    let file = folder.appendingPathComponent(name)
    guard let image = NSImage(contentsOf: file) else { fail("Can't read \(file.path)") }
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)?.retagging(with: .sRGB),
        let context = NSGraphicsContext(bitmapImageRep: bitmap)
    else { fail("Can't draw \(name) at \(size) px") }
    NSGraphicsContext.current = context
    if shadow {
        let scale = CGFloat(size) / 1024
        context.cgContext.setShadow(
            offset: CGSize(width: 0, height: -10 * scale), blur: 24 * scale,
            color: CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.3))
        context.cgContext.beginTransparencyLayer(auxiliaryInfo: nil)
    }
    image.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
    if shadow { context.cgContext.endTransparencyLayer() }
    context.flushGraphics()
    guard let data = bitmap.representation(using: .png, properties: [:]) else {
        fail("Can't write \(name) at \(size) px as PNG")
    }
    return data
}

/// An .ico file that holds PNG images.
func ico(_ images: [(size: Int, data: Data)]) -> Data {
    func bytes(_ value: Int, _ count: Int) -> [UInt8] { (0..<count).map { UInt8(value >> ($0 * 8) & 0xff) } }
    var header = Data(bytes(0, 2) + bytes(1, 2) + bytes(images.count, 2))
    var offset = 6 + 16 * images.count
    for image in images {
        header += Data([UInt8(image.size), UInt8(image.size), 0, 0] + bytes(1, 2) + bytes(32, 2)
            + bytes(image.data.count, 4) + bytes(offset, 4))
        offset += image.data.count
    }
    return images.reduce(header) { $0 + $1.data }
}

func write(_ data: Data, _ name: String) throws {
    try data.write(to: folder.appendingPathComponent(name))
    print("\(name): \(data.count) bytes")
}

let iconset = FileManager.default.temporaryDirectory
    .appendingPathComponent("flatline-\(UUID().uuidString).iconset")
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: iconset) }

// Without 16 and 32 px at 1x: macOS 27 puts those two on a light grey tile, whatever their shape.
// It scales the larger ones down instead.
for (points, scale) in [(16, 2), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let size = points * scale
    let name = "icon_\(points)x\(points)\(scale == 2 ? "@2x" : "").png"
    try png(size == 32 ? "icon-32.svg" : "icon.svg", size, shadow: size > 32)
        .write(to: iconset.appendingPathComponent(name))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", "-o", folder.appendingPathComponent("Flatline.icns").path, iconset.path]
try iconutil.run()
iconutil.waitUntilExit()
if iconutil.terminationStatus != 0 { fail("iconutil couldn't make Flatline.icns") }
print("Flatline.icns: done")

try write(ico([16, 32, 48].map { ($0, png("favicon.svg", $0)) }), "favicon.ico")
try write(png("touch-icon.svg", 180), "touch-icon.png")
