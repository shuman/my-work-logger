// Renders assets/app-icon.png (1024x1024): a full-bleed green macOS tile with a
// white stopwatch. Run: swift scripts/make-icon.swift assets/app-icon.png
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let size = 1024
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "app-icon.png"

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(
        srgbRed: CGFloat((hex >> 16) & 0xff) / 255,
        green: CGFloat((hex >> 8) & 0xff) / 255,
        blue: CGFloat(hex & 0xff) / 255,
        alpha: a)
}

let space = CGColorSpace(name: CGColorSpace.sRGB)!
let ctx = CGContext(
    data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: space,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
// Draw top-down
ctx.translateBy(x: 0, y: CGFloat(size))
ctx.scaleBy(x: 1, y: -1)

// Apple's icon grid: 824pt tile inset 100pt, continuous-looking corner radius
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
let tilePath = CGPath(roundedRect: tile, cornerWidth: 186, cornerHeight: 186, transform: nil)

// Soft drop shadow under the tile
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: 14), blur: 30, color: rgb(0x000000, 0.32))
ctx.addPath(tilePath)
ctx.setFillColor(rgb(0x1BB46A))
ctx.fillPath()
ctx.restoreGState()

// Green gradient fill
ctx.saveGState()
ctx.addPath(tilePath)
ctx.clip()
let bg = CGGradient(
    colorsSpace: space, colors: [rgb(0x3DDC8A), rgb(0x14A15E)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(
    bg, start: CGPoint(x: 512, y: 100), end: CGPoint(x: 512, y: 924), options: [])
// Gentle sheen across the top half
let sheen = CGGradient(
    colorsSpace: space, colors: [rgb(0xFFFFFF, 0.16), rgb(0xFFFFFF, 0)] as CFArray,
    locations: [0, 1])!
ctx.drawLinearGradient(
    sheen, start: CGPoint(x: 512, y: 100), end: CGPoint(x: 512, y: 520), options: [])
ctx.restoreGState()

// Stopwatch
let cx: CGFloat = 512
let cy: CGFloat = 566
let ringR: CGFloat = 230
let ringW: CGFloat = 50
let white = rgb(0xFFFFFF)
let ink = rgb(0x16A862)

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: 10), blur: 22, color: rgb(0x0B5A33, 0.35))
ctx.beginTransparencyLayer(auxiliaryInfo: nil)

// Ring
ctx.setStrokeColor(white)
ctx.setLineWidth(ringW)
ctx.addEllipse(in: CGRect(x: cx - ringR, y: cy - ringR, width: ringR * 2, height: ringR * 2))
ctx.strokePath()

// Crown: stem + cap
ctx.setFillColor(white)
let ringTop = cy - ringR - ringW / 2
ctx.fill(CGRect(x: cx - 28, y: ringTop - 46, width: 56, height: 60))
ctx.addPath(
    CGPath(
        roundedRect: CGRect(x: cx - 82, y: ringTop - 100, width: 164, height: 58),
        cornerWidth: 22, cornerHeight: 22, transform: nil))
ctx.fillPath()

// Side button at the top-right, angled 45 degrees
ctx.saveGState()
ctx.translateBy(x: cx, y: cy)
ctx.rotate(by: .pi / 4)
let d = ringR + ringW / 2
ctx.fill(CGRect(x: -22, y: -d - 34, width: 44, height: 44))
ctx.addPath(
    CGPath(
        roundedRect: CGRect(x: -46, y: -d - 74, width: 92, height: 46),
        cornerWidth: 18, cornerHeight: 18, transform: nil))
ctx.fillPath()
ctx.restoreGState()

// Inner face
let faceR: CGFloat = 160
ctx.addEllipse(in: CGRect(x: cx - faceR, y: cy - faceR, width: faceR * 2, height: faceR * 2))
ctx.fillPath()

ctx.endTransparencyLayer()
ctx.restoreGState()

// Play triangle with rounded corners
let tri = CGMutablePath()
tri.move(to: CGPoint(x: cx - 44, y: cy - 74))
tri.addLine(to: CGPoint(x: cx + 82, y: cy))
tri.addLine(to: CGPoint(x: cx - 44, y: cy + 74))
tri.closeSubpath()
ctx.addPath(tri)
ctx.setFillColor(ink)
ctx.setStrokeColor(ink)
ctx.setLineWidth(26)
ctx.setLineJoin(.round)
ctx.drawPath(using: .fillStroke)

let image = ctx.makeImage()!
let url = URL(fileURLWithPath: out)
let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, image, nil)
CGImageDestinationFinalize(dest)
print("wrote \(out)")
