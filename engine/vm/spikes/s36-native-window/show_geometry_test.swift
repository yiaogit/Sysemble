// Table-driven self-test for show_geometry.swift (no VM, no window).
// Usage: show_geometry_test > show-geometry.json

import Foundation

struct ShowCase {
    let name: String
    let cw: Double
    let ch: Double
    let fs: Bool
    let scale: Double
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}

let showCases: [ShowCase] = [
    ShowCase(name: "baseline-windowed", cw: 1024, ch: 768, fs: false,
             scale: 1, x: 0, y: 0, w: 1024, h: 768),
    ShowCase(name: "larger-windowed", cw: 2048, ch: 1536, fs: false,
             scale: 2, x: 0, y: 0, w: 2048, h: 1536),
    ShowCase(name: "smaller-windowed", cw: 800, ch: 600, fs: false,
             scale: 0.78125, x: 0, y: 0, w: 800, h: 600),
    ShowCase(name: "wider-than-baseline", cw: 1600, ch: 600, fs: false,
             scale: 0.78125, x: 400, y: 0, w: 800, h: 600),
    ShowCase(name: "taller-than-baseline", cw: 600, ch: 900, fs: false,
             scale: 0.5859375, x: 0, y: 225, w: 600, h: 450),
    ShowCase(name: "fullscreen-1512x982", cw: 1512, ch: 982, fs: true,
             scale: 1.25, x: 116, y: 22, w: 1280, h: 960),
    ShowCase(name: "fullscreen-exact-width", cw: 1024, ch: 790, fs: true,
             scale: 1, x: 0, y: 22, w: 1024, h: 768),
    ShowCase(name: "minimum-content", cw: 512, ch: 384, fs: false,
             scale: 0.5, x: 0, y: 0, w: 512, h: 384),
    ShowCase(name: "fullscreen-minimum", cw: 512, ch: 406, fs: true,
             scale: 0.5, x: 0, y: 22, w: 512, h: 384),
    ShowCase(name: "fullscreen-wide", cw: 2000, ch: 800, fs: true,
             scale: 778.0 / 768.0, x: 481.3333333333333, y: 22,
             w: 1037.3333333333333, h: 778),
    ShowCase(name: "larger-window-wider-aspect", cw: 3000, ch: 1000, fs: false,
             scale: 1.3020833333333333, x: 833.3333333333334, y: 0,
             w: 1333.3333333333333, h: 1000),
    ShowCase(name: "fullscreen-very-wide", cw: 3440, ch: 1440, fs: true,
             scale: 1418.0 / 768.0, x: 774.6666666666666,
             y: 22, w: 1890.6666666666665, h: 1418),
]

@main
struct ShowGeometryTest {
    static func main() {
        var rows: [[String: Any]] = []
        var failed = 0
        for t in showCases {
            let g = showGeometry(contentWidth: t.cw, contentHeight: t.ch, fullscreen: t.fs)
            let ok = abs(g.scale - t.scale) < 1e-9
                && abs(g.x - t.x) < 1e-9 && abs(g.y - t.y) < 1e-9
                && abs(g.width - t.w) < 1e-9 && abs(g.height - t.h) < 1e-9
                && g.barHeight == (t.fs ? showBarHeight : 0)
            if !ok { failed += 1 }
            rows.append([
                "name": t.name, "passed": ok,
                "input": ["content_width": t.cw, "content_height": t.ch,
                          "fullscreen": t.fs],
                "expected": ["scale": t.scale, "x": t.x, "y": t.y,
                             "width": t.w, "height": t.h],
                "actual": ["scale": g.scale, "x": g.x, "y": g.y,
                           "width": g.width, "height": g.height,
                           "usable_width": g.usableWidth,
                           "usable_height": g.usableHeight,
                           "bar_height": g.barHeight],
            ])
        }
        let out: [String: Any] = [
            "generated_at": ISO8601DateFormatter().string(from: Date()),
            "constants": ["bar_height": showBarHeight, "base_width": showBaseWidth,
                          "base_height": showBaseHeight,
                          "minimum_content_width": showMinimumContentWidth,
                          "minimum_content_height": showMinimumContentHeight],
            "tests": rows, "passed": rows.count - failed, "failed": failed,
            "ok": failed == 0,
        ]
        let data = try! JSONSerialization.data(withJSONObject: out,
                                                options: [.prettyPrinted, .sortedKeys])
        FileHandle.standardOutput.write(data)
        FileHandle.standardOutput.write(Data([0x0a]))
        exit(failed == 0 ? 0 : 1)
    }
}
