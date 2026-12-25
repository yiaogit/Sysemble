// The window's state, its geometry, and the small rules shared by a
// workspace and a peer target.  This file uses only Foundation so the pure
// part can be compiled into the checks in tests/vm_test.sh without creating
// an application object.

import Foundation

/// The `W` object of MV contract 2.3 item 13.
struct WindowSnapshot: Equatable {
    var seq: Int
    var open: Bool
    var fullscreen: Bool
    var resizes: Bool
    var width: Int
    var height: Int

    init(width: Int, height: Int) {
        seq = 0
        open = false
        fullscreen = false
        resizes = false
        self.width = width
        self.height = height
    }

    var object: [String: Any] {
        [
            "seq": seq,
            "open": open,
            "fullscreen": fullscreen,
            "resizes": resizes,
            "width": width,
            "height": height,
        ]
    }
}

/// The state transitions of one window.  The caller performs the parts that
/// need AppKit or take time (full-screen settling) between these changes.
struct WindowStateModel {
    private(set) var snapshot: WindowSnapshot
    let baselineWidth: Int
    let baselineHeight: Int
    private var resizeCandidate: (width: Int, height: Int, since: TimeInterval)?

    init(baseWidth: Int, baseHeight: Int) {
        baselineWidth = baseWidth
        baselineHeight = baseHeight
        snapshot = WindowSnapshot(width: baseWidth, height: baseHeight)
    }

    /// The change to `open` alone; `none` for a repeated open.
    mutating func opened() -> WindowSnapshot? {
        guard !snapshot.open else { return nil }
        snapshot.open = true
        snapshot.fullscreen = false
        snapshot.seq += 1
        return snapshot
    }

    /// The final close transition.  The caller exits full-screen before it.
    mutating func closed() -> WindowSnapshot? {
        guard snapshot.open else { return nil }
        snapshot.open = false
        snapshot.fullscreen = false
        snapshot.seq += 1
        return snapshot
    }

    mutating func fullscreen(_ entered: Bool) -> WindowSnapshot? {
        guard snapshot.open, snapshot.fullscreen != entered else { return nil }
        snapshot.fullscreen = entered
        snapshot.seq += 1
        return snapshot
    }

    /// The guest changed its display mode.  A change becomes part of `W` only
    /// after the same size has been observed for half a second.
    mutating func observeSize(width: Int, height: Int, at time: TimeInterval) -> WindowSnapshot? {
        if width == snapshot.width, height == snapshot.height {
            resizeCandidate = nil
            return nil
        }
        if let candidate = resizeCandidate,
           candidate.width == width, candidate.height == height {
            guard time - candidate.since >= 0.5 else { return nil }
            snapshot.width = width
            snapshot.height = height
            snapshot.seq += 1
            resizeCandidate = nil
            return snapshot
        }
        resizeCandidate = (width, height, time)
        return nil
    }

    /// Before the helper is ready a changed picture size is taken without a
    /// state transition: ready must still report seq 0.
    mutating func adoptSizeBeforeReady(width: Int, height: Int) {
        snapshot.width = width
        snapshot.height = height
        resizeCandidate = nil
    }
}

/// The rectangle of the picture inside the window's content area, in
/// points from the top-left.  The picture keeps its aspect ratio and is
/// centred; full screen leaves the 22-point strip at the top.
struct WindowGeometry: Equatable {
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

enum WindowLayout {
    static let barHeight: Double = 22

    static func geometry(contentWidth: Double, contentHeight: Double, fullscreen: Bool,
                         pictureWidth: Double, pictureHeight: Double) -> WindowGeometry {
        let usableWidth = max(0, contentWidth)
        let bar = fullscreen ? barHeight : 0
        let usableHeight = max(0, contentHeight - bar)
        let scale = max(0, min(usableWidth / pictureWidth, usableHeight / pictureHeight))
        let width = pictureWidth * scale
        let height = pictureHeight * scale
        let x = (usableWidth - width) / 2
        let y = bar + (usableHeight - height) / 2
        return WindowGeometry(
            contentWidth: contentWidth, contentHeight: contentHeight, fullscreen: fullscreen,
            usableWidth: usableWidth, usableHeight: usableHeight, scale: scale,
            x: x, y: y, width: width, height: height, barHeight: bar
        )
    }

    static func minimumContentSize(baselineWidth: Int, baselineHeight: Int) -> (width: Double, height: Double) {
        (Double(baselineWidth) / 2, Double(baselineHeight) / 2)
    }

    /// The content size for the first show: fit the baseline into the
    /// screen's visible area (leaving the title-bar height out of the height
    /// budget) without ever going below the contract's half-baseline floor.
    static func fittedContentSize(baselineWidth: Double, baselineHeight: Double,
                                  visibleWidth: Double, visibleHeight: Double,
                                  chromeHeight: Double) -> (width: Double, height: Double, scale: Double) {
        let usableWidth = max(0, visibleWidth)
        let usableHeight = max(0, visibleHeight - chromeHeight)
        let rawScale = min(1, usableWidth / baselineWidth, usableHeight / baselineHeight)
        let scale = max(0.5, rawScale)
        return (baselineWidth * scale, baselineHeight * scale, scale)
    }
}

/// The `seed` of a frame: the surface identity, its change count, and the
/// dimensions of the picture that was read.  The same surface can change size
/// when the guest changes its display mode, so a seed without the dimensions
/// is not enough.
func windowFrameSeed(surfaceID: UInt32, changeCount: UInt32, width: Int, height: Int) -> String {
    "\(surfaceID):\(changeCount):\(width)x\(height)"
}

/// A guest pixel in the view's local coordinates (origin bottom-left).
/// `viewWidth` and `viewHeight` are the range of the view on the host; the
/// caller reads the guest size once and passes that same value for range
/// checks and the reply.
struct WindowPointerPoint: Equatable {
    let x: Double
    let y: Double
}

func windowPointerPoint(x: Int, y: Int, screenWidth: Int, screenHeight: Int,
                        viewWidth: Double, viewHeight: Double) -> WindowPointerPoint {
    let scaleX = viewWidth / Double(screenWidth)
    let scaleY = viewHeight / Double(screenHeight)
    return WindowPointerPoint(
        x: (Double(x) + 0.5) * scaleX,
        y: (Double(screenHeight - y) - 0.5) * scaleY
    )
}

func clampedWindowPointer(x: Int, y: Int, width: Int, height: Int) -> (x: Int, y: Int) {
    (min(max(0, x), max(0, width - 1)), min(max(0, y), max(0, height - 1)))
}

/// Tracks key-down events seen before the view.  A synthetic event can have a
/// down without an up; after a second, if the HID state says the physical
/// key is not down, the caller sends the missing key-up and drops the entry.
struct WindowKeyReleaseGuard {
    let limit: TimeInterval
    private var downSince: [UInt16: TimeInterval] = [:]

    init(limit: TimeInterval = 1) {
        self.limit = limit
    }

    mutating func sawKeyDown(_ code: UInt16, at time: TimeInterval, repeat isRepeat: Bool) {
        if !isRepeat, downSince[code] == nil {
            downSince[code] = time
        }
    }

    mutating func sawKeyUp(_ code: UInt16) {
        downSince.removeValue(forKey: code)
    }

    mutating func takeOverdueKeys(at time: TimeInterval,
                                  hardwareIsDown: (UInt16) -> Bool) -> [UInt16] {
        let overdue = downSince
            .filter { time - $0.value >= limit && !hardwareIsDown($0.key) }
            .map(\.key)
            .sorted()
        for code in overdue {
            downSince.removeValue(forKey: code)
        }
        return overdue
    }

    /// Closing hands back a key-up for every press whose release was never
    /// seen, then forgets them.  The hardware question does not apply here.
    mutating func takeAllHeldKeys() -> [UInt16] {
        let keys = downSince.keys.sorted()
        downSince.removeAll()
        return keys
    }
}

enum WindowAction: String {
    case open
    case close
}

enum WindowCommandParseResult {
    case success(WindowCommand)
    case failure(String)
}

struct WindowCommand {
    let id: Int
    let action: WindowAction
    let fullscreen: Bool?
    let cause: String
    let title: String?
    let lang: String?

    /// Parse the fields used by `window`.  The command channel's generic
    /// parser has already read `cmd`.
    static func parse(_ object: [String: Any]) -> WindowCommandParseResult {
        guard let id = object["id"] as? Int else {
            return .failure("window needs an integer field \"id\"")
        }
        guard let actionName = object["action"] as? String,
              let action = WindowAction(rawValue: actionName) else {
            return .failure("window needs action \"open\" or \"close\"")
        }
        var fullscreen: Bool?
        if object.keys.contains("fullscreen") {
            guard let value = object["fullscreen"] as? Bool else {
                return .failure("window fullscreen must be true or false")
            }
            fullscreen = value
        }
        if action == .close, fullscreen != nil {
            return .failure("window close does not take fullscreen")
        }
        guard let cause = object["cause"] as? String, cause == "app" || cause == "system" else {
            return .failure("window cause must be \"app\" or \"system\"")
        }
        if action == .open {
            guard let title = object["title"] as? String else {
                return .failure("window open needs a string field \"title\"")
            }
            guard let lang = object["lang"] as? String, lang == "zh" || lang == "en" else {
                return .failure("window open needs lang \"zh\" or \"en\"")
            }
            return .success(WindowCommand(
                id: id, action: action, fullscreen: fullscreen,
                cause: cause, title: title, lang: lang
            ))
        }
        return .success(WindowCommand(
            id: id, action: action, fullscreen: nil,
            cause: cause, title: nil, lang: nil
        ))
    }
}

struct WindowCommandOutcome {
    let ok: Bool
    let error: String?
    let window: WindowSnapshot
}

func windowEventPayload(kind: String, cause: String?, at: String,
                        window: WindowSnapshot) -> [String: Any] {
    var payload: [String: Any] = [
        "event": "window",
        "kind": kind,
        "at": at,
        "window": window.object,
    ]
    if let cause {
        payload["cause"] = cause
    }
    return payload
}

func windowTimestamp(_ date: Date = Date()) -> String {
    ISO8601DateFormatter().string(from: date)
}
