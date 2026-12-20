// S36 e: table-driven self-test for geometry.swift.
// Usage: geometry_test            writes the result JSON to stdout; exit 0 iff all pass.

import Foundation

struct GeometryExpectation {
    let name: String
    let contentWidth: Double
    let contentHeight: Double
    let fullscreen: Bool
    let viewWidth: Int
    let viewHeight: Int
    let scale: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    let note: String
}

let expectations: [GeometryExpectation] = [
    GeometryExpectation(name: "minimum", contentWidth: 640, contentHeight: 480,
                        fullscreen: false, viewWidth: 640, viewHeight: 480, scale: 1,
                        x: 0, y: 0, width: 640, height: 480,
                        note: "the 640 x 480 minimum is already even"),
    GeometryExpectation(name: "maximum", contentWidth: 1920, contentHeight: 1080,
                        fullscreen: false, viewWidth: 1920, viewHeight: 1080, scale: 1,
                        x: 0, y: 0, width: 1920, height: 1080,
                        note: "the 1920 x 1080 maximum is already even"),
    GeometryExpectation(name: "odd-both", contentWidth: 1001, contentHeight: 701,
                        fullscreen: false, viewWidth: 1000, viewHeight: 700,
                        scale: 1001.0 / 1000.0, x: 0,
                        y: (701 - 700 * 1001.0 / 1000.0) / 2, width: 1001,
                        height: 700 * 1001.0 / 1000.0,
                        note: "both dimensions round down by one point; the content is then 1.001 times the view, so the fit scale is 1.001"),
    GeometryExpectation(name: "odd-near-max", contentWidth: 1921, contentHeight: 1081,
                        fullscreen: false, viewWidth: 1920, viewHeight: 1080,
                        scale: 1921.0 / 1920.0, x: 0,
                        y: (1081 - 1080 * 1921.0 / 1920.0) / 2, width: 1921,
                        height: 1080 * 1921.0 / 1920.0,
                        note: "even floor then clamp to the maximum; the one extra width point makes a fit scale of 1921/1920"),
    GeometryExpectation(name: "fullscreen-1512x982", contentWidth: 1512, contentHeight: 982,
                        fullscreen: true, viewWidth: 1512, viewHeight: 960, scale: 1,
                        x: 0, y: 22, width: 1512, height: 960,
                        note: "982 - 22 = 960, below the 1080 cap; the bar occupies the top 22 points"),
    GeometryExpectation(name: "windowed-1512x982", contentWidth: 1512, contentHeight: 982,
                        fullscreen: false, viewWidth: 1512, viewHeight: 982, scale: 1,
                        x: 0, y: 0, width: 1512, height: 982,
                        note: "without fullscreen the same screen keeps all 982 points"),
    GeometryExpectation(name: "fullscreen-height-capped", contentWidth: 1728, contentHeight: 1117,
                        fullscreen: true, viewWidth: 1728, viewHeight: 1080,
                        scale: 1, x: 0, y: 29.5, width: 1728, height: 1080,
                        note: "1117 - 22 = 1095; view clamps to 1080 and is centred below the bar"),
    GeometryExpectation(name: "aspect-limited-by-height", contentWidth: 3840, contentHeight: 1600,
                        fullscreen: false, viewWidth: 1920, viewHeight: 1080,
                        scale: 1600.0 / 1080.0,
                        x: (3840 - 1600.0 * 16.0 / 9.0) / 2, y: 0,
                        width: 1600.0 * 16.0 / 9.0, height: 1600,
                        note: "width fits, height limits; equal bars left and right"),
    GeometryExpectation(name: "aspect-limited-by-width", contentWidth: 5000, contentHeight: 4000,
                        fullscreen: false, viewWidth: 1920, viewHeight: 1080,
                        scale: 5000.0 / 1920.0, x: 0, y: (4000 - 5000.0 * 9.0 / 16.0) / 2,
                        width: 5000, height: 5000.0 * 9.0 / 16.0,
                        note: "width limits, with equal bars above and below"),
    GeometryExpectation(name: "wide-content-no-up-enlargement", contentWidth: 3000, contentHeight: 800,
                        fullscreen: false, viewWidth: 1920, viewHeight: 800, scale: 1,
                        x: 540, y: 0, width: 1920, height: 800,
                        note: "height equals the view height, so the uniform fit is 1:1 and centred horizontally"),
    GeometryExpectation(name: "full-screen-exact-double", contentWidth: 3840, contentHeight: 2160,
                        fullscreen: false, viewWidth: 1920, viewHeight: 1080, scale: 2,
                        x: 0, y: 0, width: 3840, height: 2160,
                        note: "exactly twice the cap, so the view is enlarged twice and fills the content"),
    GeometryExpectation(name: "full-screen-wide-bars", contentWidth: 3440, contentHeight: 1440,
                        fullscreen: true, viewWidth: 1920, viewHeight: 1080,
                        scale: 1418.0 / 1080.0,
                        x: (3440 - 1920 * 1418.0 / 1080.0) / 2, y: 22,
                        width: 1920 * 1418.0 / 1080.0, height: 1418,
                        note: "3440 x 1418 usable is wider and taller than the cap; height limits the uniform enlargement and the rest is side bars"),
    GeometryExpectation(name: "window-slightly-over-height", contentWidth: 1000, contentHeight: 1200,
                        fullscreen: false, viewWidth: 1000, viewHeight: 1080, scale: 1,
                        x: 0, y: 60, width: 1000, height: 1080,
                        note: "one dimension over the cap is clamped independently; 1:1 is centred"),
]

func approximately(_ a: Double, _ b: Double) -> Bool {
    return abs(a - b) < 1e-9
}

@main
struct GeometryTestMain {
    static func main() {
        var rows: [[String: Any]] = []
        var failed = 0
        for e in expectations {
            let got = planView(contentWidth: e.contentWidth, contentHeight: e.contentHeight,
                               fullscreen: e.fullscreen)
            let passed = got.viewWidth == e.viewWidth && got.viewHeight == e.viewHeight
                && approximately(got.scale, e.scale)
                && approximately(got.x, e.x) && approximately(got.y, e.y)
                && approximately(got.width, e.width) && approximately(got.height, e.height)
            if !passed { failed += 1 }
            let row: [String: Any] = [
                "name": e.name, "note": e.note, "passed": passed,
                "input": ["content_width": e.contentWidth, "content_height": e.contentHeight,
                          "fullscreen": e.fullscreen],
                "expected": ["view_width": e.viewWidth, "view_height": e.viewHeight,
                             "scale": e.scale, "x": e.x, "y": e.y,
                             "width": e.width, "height": e.height],
                "actual": ["view_width": got.viewWidth, "view_height": got.viewHeight,
                           "scale": got.scale, "x": got.x, "y": got.y,
                           "width": got.width, "height": got.height,
                           "usable_width": got.usableWidth,
                           "usable_height": got.usableHeight],
            ]
            rows.append(row)
        }
        let formatter = ISO8601DateFormatter()
        let output: [String: Any] = [
            "generated_at": formatter.string(from: Date()),
            "host": "\(ProcessInfo.processInfo.operatingSystemVersionString)",
            "constants": ["min_width": displayMinWidth, "min_height": displayMinHeight,
                          "max_width": displayMaxWidth, "max_height": displayMaxHeight,
                          "fullscreen_bar_height": fullscreenBarHeight],
            "tests": rows,
            "passed": rows.count - failed,
            "failed": failed,
            "ok": failed == 0,
        ]
        let data = try! JSONSerialization.data(withJSONObject: output,
                                               options: [.prettyPrinted, .sortedKeys])
        FileHandle.standardOutput.write(data)
        FileHandle.standardOutput.write(Data([0x0a]))
        exit(failed == 0 ? 0 : 1)
    }
}
