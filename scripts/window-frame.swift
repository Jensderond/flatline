// Gives a drawing of the window its round corners, edge and buttons, so it looks like a window on every background:
//   swift scripts/window-frame.swift <drawing at 2x> <result>
import AppKit

let paths = CommandLine.arguments
guard paths.count == 3, let source = NSImage(contentsOfFile: paths[1]),
    let drawing = source.cgImage(forProposedRect: nil, context: nil, hints: nil)
else {
    fatalError("usage: window-frame.swift <drawing at 2x> <result>")
}
let scale = 2.0
let size = CGSize(width: Double(drawing.width) / scale, height: Double(drawing.height) / scale)
let canvas = CGContext(
    data: nil, width: drawing.width, height: drawing.height, bitsPerComponent: 8, bytesPerRow: 0,
    space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
canvas.scaleBy(x: scale, y: scale)

func color(_ hex: Int) -> CGColor {
    CGColor(
        srgbRed: Double(hex >> 16) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255, alpha: 1)
}
func outline(inset: Double) -> CGPath {
    CGPath(
        roundedRect: CGRect(origin: .zero, size: size).insetBy(dx: inset, dy: inset), cornerWidth: 14 - inset,
        cornerHeight: 14 - inset, transform: nil)
}

canvas.saveGState()
canvas.addPath(outline(inset: 0))
canvas.clip()
canvas.draw(drawing, in: CGRect(origin: .zero, size: size))
canvas.restoreGState()

// Without this edge the window disappears in GitHub's dark mode.
canvas.addPath(outline(inset: 0.5))
canvas.setStrokeColor(color(0x5a2a2e))
canvas.setLineWidth(1)
canvas.strokePath()

// Where `theme::LIGHTS` has them.
for (index, hex) in [0xff5f57, 0xfebc2e, 0x28c840].enumerated() {
    canvas.setFillColor(color(hex))
    canvas.fillEllipse(in: CGRect(x: 16 + Double(index) * 23, y: size.height - 24 - 7, width: 14, height: 14))
}

let result = NSBitmapImageRep(cgImage: canvas.makeImage()!)
result.size = size
try result.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: paths[2]))
