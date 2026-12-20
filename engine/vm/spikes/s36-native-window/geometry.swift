// S36 e: pure geometry for the window's view, per MV contract 2.4 item 20.
//
// The guest has one pixel per host point.  The usable content area is the
// window's content size, minus the 22-point bar at the top while fullscreen.
// Each dimension is rounded down to an even number and clamped to the old
// display limits, 640 x 480 through 1920 x 1080.  The view is placed 1:1 when
// it fits.  When the content area is larger than the view, the view is scaled
// uniformly to fit and centred, leaving black bars on the remaining sides.
//
// Coordinates returned by planView are in points from the top-left of the
// window content area.  The bar, when present, is reserved before scaling.

import Foundation

let displayMinWidth = 640
let displayMinHeight = 480
let displayMaxWidth = 1920
let displayMaxHeight = 1080
let fullscreenBarHeight = 22.0

struct ViewGeometry: Codable, Equatable {
    let contentWidth: Double
    let contentHeight: Double
    let fullscreen: Bool
    let usableWidth: Double
    let usableHeight: Double
    let viewWidth: Int
    let viewHeight: Int
    let scale: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
}

func evenFloor(_ value: Double) -> Int {
    let n = Int(floor(max(0, value)))
    return n - (n % 2)
}

func clampInt(_ value: Int, _ low: Int, _ high: Int) -> Int {
    return min(max(value, low), high)
}

/// The contract's rule, with no AppKit or window objects involved.
func planView(contentWidth: Double, contentHeight: Double,
              fullscreen: Bool) -> ViewGeometry {
    let usableWidth = max(0, contentWidth)
    let usableHeight = max(0, contentHeight - (fullscreen ? fullscreenBarHeight : 0))
    let viewWidth = clampInt(evenFloor(usableWidth), displayMinWidth, displayMaxWidth)
    let viewHeight = clampInt(evenFloor(usableHeight), displayMinHeight, displayMaxHeight)

    // Enlarge only.  A content area no larger than the view is shown 1:1 even
    // where one dimension alone is larger than the view.
    let fit = min(usableWidth / Double(viewWidth), usableHeight / Double(viewHeight))
    let scale = max(1.0, fit)
    let frameWidth = Double(viewWidth) * scale
    let frameHeight = Double(viewHeight) * scale
    let top = fullscreen ? fullscreenBarHeight : 0.0
    let x = (usableWidth - frameWidth) / 2
    let y = top + (usableHeight - frameHeight) / 2
    return ViewGeometry(contentWidth: contentWidth, contentHeight: contentHeight,
                        fullscreen: fullscreen, usableWidth: usableWidth,
                        usableHeight: usableHeight, viewWidth: viewWidth,
                        viewHeight: viewHeight, scale: scale, x: x, y: y,
                        width: frameWidth, height: frameHeight)
}
