import Cocoa
import Foundation

guard CommandLine.arguments.count >= 2 else {
    fputs("Usage: swift generate_icon.swift <output.iconset>\n", stderr)
    exit(1)
}

let outputDir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
do {
    try FileManager.default.createDirectory(at: outputDir, withIntermediateDirectories: true)
} catch {
    fputs("Failed to create iconset directory: \(error)\n", stderr)
    exit(1)
}

let iconSizes: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

func colorHex(_ rgb: UInt32, alpha: CGFloat = 1.0) -> NSColor {
    let r = CGFloat((rgb >> 16) & 0xFF) / 255.0
    let g = CGFloat((rgb >> 8) & 0xFF) / 255.0
    let b = CGFloat(rgb & 0xFF) / 255.0
    return NSColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

func renderIcon(pixels px: Int) -> Data? {
    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: px,
        pixelsHigh: px,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        return nil
    }
    rep.size = NSSize(width: px, height: px)

    guard let ctx = NSGraphicsContext(bitmapImageRep: rep) else {
        return nil
    }

    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = ctx
    defer { NSGraphicsContext.restoreGraphicsState() }

    let s = CGFloat(px)
    ctx.cgContext.clear(CGRect(x: 0, y: 0, width: s, height: s))

    // Outer macOS squircle background
    let inset = s * 0.08
    let bgRect = NSRect(x: inset, y: inset, width: s - 2 * inset, height: s - 2 * inset)
    let cornerRadius = bgRect.width * 0.2237
    let bgPath = NSBezierPath(roundedRect: bgRect, xRadius: cornerRadius, yRadius: cornerRadius)

    let bgGradient = NSGradient(
        starting: colorHex(0x282724),
        ending: colorHex(0x161513)
    )
    bgGradient?.draw(in: bgPath, angle: -90)

    // Subtle top/inner rim highlight
    colorHex(0xFFFFFF, alpha: 0.14).setStroke()
    bgPath.lineWidth = max(1.0, s * 0.012)
    bgPath.stroke()

    // Warm-paper page card centered inside squircle
    let cardWidth = bgRect.width * 0.62
    let cardHeight = bgRect.height * 0.68
    let cardRect = NSRect(
        x: bgRect.midX - cardWidth / 2.0,
        y: bgRect.midY - cardHeight / 2.0,
        width: cardWidth,
        height: cardHeight
    )
    let cardRadius = cardWidth * 0.13
    let cardPath = NSBezierPath(roundedRect: cardRect, xRadius: cardRadius, yRadius: cardRadius)

    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = colorHex(0x000000, alpha: 0.45)
    shadow.shadowOffset = NSSize(width: 0, height: -s * 0.018)
    shadow.shadowBlurRadius = s * 0.04
    shadow.set()
    colorHex(0xFAF8F4).setFill()
    cardPath.fill()
    NSGraphicsContext.restoreGraphicsState()

    let cardGrad = NSGradient(starting: colorHex(0xFDFCFA), ending: colorHex(0xEFECE4))
    cardGrad?.draw(in: cardPath, angle: -90)

    colorHex(0xD8D4CA, alpha: 0.8).setStroke()
    cardPath.lineWidth = max(0.75, s * 0.008)
    cardPath.stroke()

    // Subtle editorial header rule near top of page card
    if px >= 32 {
        let lineRect = NSRect(
            x: cardRect.minX + cardWidth * 0.16,
            y: cardRect.maxY - cardHeight * 0.17,
            width: cardWidth * 0.44,
            height: max(1.2, s * 0.022)
        )
        let linePath = NSBezierPath(roundedRect: lineRect, xRadius: lineRect.height / 2.0, yRadius: lineRect.height / 2.0)
        colorHex(0xDCD8CE).setFill()
        linePath.fill()
    }

    // Blue accent dot (Notra + Neon sync mark) in top-right of card
    let dotDiameter = cardWidth * 0.17
    let dotRect = NSRect(
        x: cardRect.maxX - cardWidth * 0.16 - dotDiameter,
        y: cardRect.maxY - cardHeight * 0.15 - dotDiameter * 0.65,
        width: dotDiameter,
        height: dotDiameter
    )
    colorHex(0x2383E2).setFill()
    NSBezierPath(ovalIn: dotRect).fill()

    // Bold "N" editorial lettermark centered slightly below top bar
    let fontSize = cardWidth * 0.56
    let font = NSFont.systemFont(ofSize: fontSize, weight: .bold)
    let attrs: [NSAttributedString.Key: Any] = [
        .font: font,
        .foregroundColor: colorHex(0x2D2B27),
    ]
    let letter = NSAttributedString(string: "N", attributes: attrs)
    let textSize = letter.size()
    let textOrigin = NSPoint(
        x: cardRect.midX - textSize.width / 2.0,
        y: cardRect.midY - textSize.height / 2.0 - cardHeight * 0.04
    )
    letter.draw(at: textOrigin)

    return rep.representation(using: .png, properties: [:])
}

for (filename, px) in iconSizes {
    guard let pngData = renderIcon(pixels: px) else {
        fputs("Failed to render \(filename)\n", stderr)
        exit(1)
    }
    let fileURL = outputDir.appendingPathComponent(filename)
    do {
        try pngData.write(to: fileURL)
    } catch {
        fputs("Failed to write \(fileURL.path): \(error)\n", stderr)
        exit(1)
    }
}
