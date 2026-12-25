// Draws the tile's symbol and prints it as an SF Symbols template. Run it only
// to change the artwork:
//   swift make-symbol.swift > Assets.xcassets/QuickShare.symbolset/QuickShare.svg

import CoreGraphics
import Foundation

// Centre 0, y down. Half of the mark; the other half is it turned by 180°.
let radius: CGFloat = 54.3
let stroke: CGFloat = 11
let shaft: CGFloat = -12.4
let corner = CGPoint(x: -(radius * radius - shaft * shaft).squareRoot(), y: shaft)
let open = CGPoint(x: (radius * radius - 5.1 * 5.1).squareRoot(), y: -5.1)
let tip = CGPoint(x: -1.4, y: shaft)

let half = CGMutablePath()
half.move(to: open)
half.addArc(
    center: .zero, radius: radius, startAngle: atan2(open.y, open.x),
    endAngle: atan2(corner.y, corner.x), clockwise: true)
half.addLine(to: tip)
half.move(to: CGPoint(x: tip.x - 11.3, y: tip.y - 11.3))
half.addLine(to: tip)
half.addLine(to: CGPoint(x: tip.x - 11.3, y: tip.y + 11.3))
let mark = CGMutablePath()
mark.addPath(half)
mark.addPath(half, transform: CGAffineTransform(rotationAngle: .pi))
// Symbols may not contain strokes, only filled outlines.
let outline = mark.copy(strokingWithWidth: stroke, lineCap: .round, lineJoin: .round, miterLimit: 10)
    .normalized(using: .winding)

func svg(centre: CGPoint, scale: CGFloat) -> String {
    var d = ""
    func p(_ q: CGPoint) -> String {
        String(format: "%.3f %.3f", centre.x + q.x * scale, centre.y + q.y * scale)
    }
    outline.applyWithBlock { e in
        let q = e.pointee.points
        switch e.pointee.type {
        case .moveToPoint: d += "M\(p(q[0]))"
        case .addLineToPoint: d += "L\(p(q[0]))"
        case .addQuadCurveToPoint: d += "Q\(p(q[0])) \(p(q[1]))"
        case .addCurveToPoint: d += "C\(p(q[0])) \(p(q[1])) \(p(q[2]))"
        case .closeSubpath: d += "Z"
        @unknown default: break
        }
    }
    return d
}

// Positions follow Apple's template: small scale, capital letters 70.459 high.
let baseline: CGFloat = 696
let capline: CGFloat = 625.541
// Control Center draws tiles at 22 pt and rounds the symbol's height up to whole
// points, which pushes it down. 88 fills its height, so it stays centred.
let size: CGFloat = 88
let columns: [(String, CGFloat)] = [("Ultralight", 559.711), ("Regular", 1449.84), ("Black", 2933.4)]
var guides = ""
var symbols = ""
for (weight, x) in columns {
    for (side, at) in [("left", x - size / 2 - 9), ("right", x + size / 2 + 9)] {
        guides += "<line id=\"\(side)-margin-\(weight)-S\" x1=\"\(at)\" x2=\"\(at)\" y1=\"600.785\" y2=\"720.121\" style=\"fill:none;stroke:#00AEEF;stroke-width:0.5;\"/>\n"
    }
    let d = svg(centre: CGPoint(x: x, y: (baseline + capline) / 2), scale: size / (2 * radius + stroke))
    symbols += "<g id=\"\(weight)-S\"><path d=\"\(d)\"/></g>\n"
}
for (scale, y) in [("S", baseline), ("M", 1126), ("L", 1556)] {
    for (name, at) in [("Baseline", y), ("Capline", y - 70.459)] {
        guides += "<line id=\"\(name)-\(scale)\" x1=\"263\" x2=\"3036\" y1=\"\(at)\" y2=\"\(at)\" style=\"fill:none;stroke:#27AAE1;stroke-width:0.5;\"/>\n"
    }
}
print(
    """
    <?xml version="1.0" encoding="UTF-8"?>
    <svg version="1.1" xmlns="http://www.w3.org/2000/svg" width="3300" height="2200">
    <g id="Notes"><text id="template-version" x="3036" y="1933">Template v.3.0</text></g>
    <g id="Guides">
    \(guides)</g>
    <g id="Symbols">
    \(symbols)</g>
    </svg>
    """)
