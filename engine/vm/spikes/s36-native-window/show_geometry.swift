// Show-path geometry per MV contract 2.4 item 20 (sixth draft).
//
// V1 never changes the guest's resolution.  The view keeps its guest-picture
// size (the 1024 x 768 baseline here).  The window content area, minus the
// 22-point host bar while fullscreen, gives the largest uniform scale that
// fits; the view is centred and the rest is black.  The window's content
// minimum is half the baseline, so one guest pixel is never smaller than half
// a host point.
//
// The rectangle returned by showGeometry is in content-area coordinates from
// the top-left.  All numbers are points.

import Foundation

let showBarHeight = 22.0
let showBaseWidth = 1024.0
let showBaseHeight = 768.0
let showMinimumContentWidth = showBaseWidth / 2.0
let showMinimumContentHeight = showBaseHeight / 2.0

struct ShowGeometry: Codable, Equatable {
    let contentWidth: Double
    let contentHeight: Double
    let fullscreen: Bool
    let usableWidth: Double
    let usableHeight: Double
    let scale: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    let barHeight: Double
}

func showGeometry(contentWidth: Double, contentHeight: Double, fullscreen: Bool,
                  baseWidth: Double = showBaseWidth,
                  baseHeight: Double = showBaseHeight) -> ShowGeometry {
    let usableWidth = max(0, contentWidth)
    let bar = fullscreen ? showBarHeight : 0.0
    let usableHeight = max(0, contentHeight - bar)
    let scale = max(0, min(usableWidth / baseWidth, usableHeight / baseHeight))
    let width = baseWidth * scale
    let height = baseHeight * scale
    let x = (usableWidth - width) / 2.0
    let top = bar + (usableHeight - height) / 2.0
    return ShowGeometry(contentWidth: contentWidth, contentHeight: contentHeight,
                        fullscreen: fullscreen, usableWidth: usableWidth,
                        usableHeight: usableHeight, scale: scale,
                        x: x, y: top, width: width, height: height, barHeight: bar)
}
