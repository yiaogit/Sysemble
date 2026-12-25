// Static probe for Window.swift (compiled by tests/vm_test.sh, no VM).
//
// One process exercises the pure rules that need no application object:
// the aspect-fit table (acceptance 15), sequence changes and the 500 ms
// display-mode debounce (13), the frame seed, pointer conversion, the key-up
// guard (14), and the event payload shape (13).

import Foundation
import Darwin

@main
struct WindowProbe {
    static var passed = 0
    static var failed = 0

    static func check(_ name: String, _ condition: Bool, _ detail: String = "") {
        if condition {
            passed += 1
            print("PASS: window-probe \(name)")
        } else {
            failed += 1
            print("FAIL: window-probe \(name) \(detail)")
        }
    }

    static func near(_ a: Double, _ b: Double, _ epsilon: Double = 0.000001) -> Bool {
        abs(a - b) <= epsilon
    }

    static func main() {
        geometry()
        state()
        seedAndPointer()
        keyGuard()
        payloads()
        print("window-probe: \(passed) passed, \(failed) failed")
        exit(failed == 0 ? 0 : 1)
    }

    static func geometry() {
        let baseline = WindowLayout.geometry(
            contentWidth: 1024, contentHeight: 768, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry baseline fills the content area",
              near(baseline.scale, 1) && near(baseline.x, 0) && near(baseline.y, 0)
              && near(baseline.width, 1024) && near(baseline.height, 768)
              && baseline.barHeight == 0)

        let larger = WindowLayout.geometry(
            contentWidth: 2048, contentHeight: 1536, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry content larger than baseline scales up uniformly",
              near(larger.scale, 2) && near(larger.width, 2048)
              && near(larger.height, 1536) && near(larger.x, 0) && near(larger.y, 0))

        let smaller = WindowLayout.geometry(
            contentWidth: 800, contentHeight: 600, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry content smaller than baseline scales down",
              near(smaller.scale, 0.78125) && near(smaller.width, 800)
              && near(smaller.height, 600) && near(smaller.x, 0) && near(smaller.y, 0))

        let wide = WindowLayout.geometry(
            contentWidth: 1600, contentHeight: 768, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry wide container leaves black bars at both sides, centred",
              near(wide.scale, 1) && near(wide.width, 1024) && near(wide.height, 768)
              && near(wide.x, 288) && near(wide.y, 0)
              && near(wide.width / wide.height, 1024.0 / 768.0))

        let tall = WindowLayout.geometry(
            contentWidth: 600, contentHeight: 1000, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry tall container leaves black bars above and below, centred",
              near(tall.scale, 0.5859375) && near(tall.width, 600)
              && near(tall.height, 450) && near(tall.x, 0) && near(tall.y, 275))

        let full = WindowLayout.geometry(
            contentWidth: 1470, contentHeight: 923, fullscreen: true,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry full screen subtracts the 22-point bar before fitting",
              full.barHeight == 22 && near(full.usableHeight, 901)
              && near(full.scale, 901.0 / 768.0) && near(full.height, 901)
              && near(full.width, 1024.0 * 901.0 / 768.0)
              && near(full.y, 22) && near(full.x, (1470 - full.width) / 2))

        let minimum = WindowLayout.minimumContentSize(baselineWidth: 1024, baselineHeight: 768)
        let atMinimum = WindowLayout.geometry(
            contentWidth: minimum.width, contentHeight: minimum.height, fullscreen: false,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry minimum content size is half the baseline",
              near(minimum.width, 512) && near(minimum.height, 384)
              && near(atMinimum.scale, 0.5) && near(atMinimum.width, 512)
              && near(atMinimum.height, 384))

        let odd = WindowLayout.geometry(
            contentWidth: 10, contentHeight: 10, fullscreen: true,
            pictureWidth: 1024, pictureHeight: 768
        )
        check("geometry never asks for a negative usable height",
              odd.usableHeight == 0 && odd.scale == 0 && odd.width == 0 && odd.height == 0)

        let fit = WindowLayout.fittedContentSize(
            baselineWidth: 1920, baselineHeight: 1080,
            visibleWidth: 1512, visibleHeight: 900, chromeHeight: 28
        )
        check("large baseline is fitted proportionally into the visible screen area",
              near(fit.scale, 1512.0 / 1920.0) && near(fit.width, 1512)
              && near(fit.height, 850.5) && fit.width <= 1512
              && fit.height <= 900 - 28)
        let tiny = WindowLayout.fittedContentSize(
            baselineWidth: 1920, baselineHeight: 1080,
            visibleWidth: 400, visibleHeight: 300, chromeHeight: 20
        )
        check("screen fit never goes below the half-baseline minimum",
              near(tiny.scale, 0.5) && near(tiny.width, 960) && near(tiny.height, 540))
    }

    static func state() {
        var model = WindowStateModel(baseWidth: 1024, baseHeight: 768)
        check("state starts seq 0, closed, windowed, resizes false",
              model.snapshot.seq == 0 && !model.snapshot.open
              && !model.snapshot.fullscreen && !model.snapshot.resizes
              && model.snapshot.width == 1024 && model.snapshot.height == 768)

        let open = model.opened()
        check("state open is seq 1 and emits one snapshot",
              open?.seq == 1 && open?.open == true && open?.fullscreen == false)
        check("state repeated open returns no transition",
              model.opened() == nil && model.snapshot.seq == 1)

        let enter = model.fullscreen(true)
        check("state fullscreen enter is seq 2", enter?.seq == 2 && enter?.fullscreen == true)
        check("state repeated fullscreen enter returns no transition",
              model.fullscreen(true) == nil && model.snapshot.seq == 2)
        let leave = model.fullscreen(false)
        check("state fullscreen exit is seq 3", leave?.seq == 3 && leave?.fullscreen == false)
        let close = model.closed()
        check("state close is seq 4 and clears open/fullscreen",
              close?.seq == 4 && close != nil && model.snapshot.open == false
              && model.snapshot.fullscreen == false)
        check("state repeated close returns no transition",
              model.closed() == nil && model.snapshot.seq == 4)

        // A fullscreen open is two transitions (open, then fullscreen_enter).
        var twice = WindowStateModel(baseWidth: 1024, baseHeight: 768)
        let first = twice.opened()
        let second = twice.fullscreen(true)
        check("state open with fullscreen gives exactly two transitions and seq 2",
              first?.seq == 1 && first?.fullscreen == false
              && second?.seq == 2 && second?.fullscreen == true
              && twice.snapshot.seq == 2)

        // A guest display-mode change is reported once, only after 500 ms.
        var resize = WindowStateModel(baseWidth: 1024, baseHeight: 768)
        _ = resize.opened()
        check("state size change before 500 ms is only a candidate",
              resize.observeSize(width: 1280, height: 800, at: 100) == nil
              && resize.observeSize(width: 1280, height: 800, at: 100.49) == nil
              && resize.snapshot.seq == 1 && resize.snapshot.width == 1024)
        let resized = resize.observeSize(width: 1280, height: 800, at: 100.5)
        check("state size change at 500 ms is one resize, W width/height follow",
              resized?.seq == 2 && resized?.width == 1280 && resized?.height == 800
              && resized?.resizes == false)
        check("state stable size is not reported again",
              resize.observeSize(width: 1280, height: 800, at: 101) == nil
              && resize.snapshot.seq == 2)

        // The first observation of a different candidate starts its own clock.
        var candidate = WindowStateModel(baseWidth: 1024, baseHeight: 768)
        _ = candidate.observeSize(width: 1280, height: 800, at: 200)
        _ = candidate.observeSize(width: 800, height: 600, at: 200.25)
        let candidateChanged = candidate.observeSize(width: 800, height: 600, at: 200.75)
        check("state a changed candidate restarts the 500 ms wait",
              candidateChanged?.seq == 1 && candidateChanged?.width == 800
              && candidateChanged?.height == 600)
        _ = candidate.observeSize(width: 1024, height: 768, at: 201)
        check("state a flash back to the recorded size cancels the candidate",
              candidate.snapshot.width == 800 && candidate.snapshot.seq == 1)
    }

    static func seedAndPointer() {
        let a = windowFrameSeed(surfaceID: 7, changeCount: 3, width: 1024, height: 768)
        let b = windowFrameSeed(surfaceID: 7, changeCount: 3, width: 1280, height: 800)
        let c = windowFrameSeed(surfaceID: 8, changeCount: 3, width: 1024, height: 768)
        let d = windowFrameSeed(surfaceID: 7, changeCount: 4, width: 1024, height: 768)
        check("frame seed includes dimensions and surface identity",
              a.contains("1024x768") && a.hasPrefix("7:3:") && a != b
              && a != c && a != d && b != c)
        check("frame seed is deterministic",
              a == windowFrameSeed(surfaceID: 7, changeCount: 3, width: 1024, height: 768))

        let baselinePoint = windowPointerPoint(
            x: 10, y: 20, screenWidth: 1024, screenHeight: 768,
            viewWidth: 1024, viewHeight: 768
        )
        check("pointer maps guest pixel centre and flips y at baseline",
              near(baselinePoint.x, 10.5) && near(baselinePoint.y, 747.5))

        let scaledPoint = windowPointerPoint(
            x: 1279, y: 799, screenWidth: 1280, screenHeight: 800,
            viewWidth: 1024, viewHeight: 640
        )
        check("pointer uses the view range and the one current screen size",
              near(scaledPoint.x, 1023.6) && near(scaledPoint.y, 0.4))

        let clamped = clampedWindowPointer(x: 1279, y: 799, width: 1024, height: 768)
        check("remembered pointer is clamped after the picture shrinks",
              clamped.x == 1023 && clamped.y == 767
              && clampedWindowPointer(x: -1, y: -5, width: 1024, height: 768).x == 0)
        check("pointer clamp handles a one-pixel screen",
              clampedWindowPointer(x: 9, y: 9, width: 1, height: 1).x == 0
              && clampedWindowPointer(x: 9, y: 9, width: 1, height: 1).y == 0)
    }

    static func keyGuard() {
        var guardState = WindowKeyReleaseGuard(limit: 1)
        guardState.sawKeyDown(0, at: 10, repeat: false)
        check("key guard waits for one second",
              guardState.takeOverdueKeys(at: 10.99, hardwareIsDown: { _ in false }).isEmpty)
        check("key guard sends the missing up once hardware says not held",
              guardState.takeOverdueKeys(at: 11.01, hardwareIsDown: { _ in false }) == [0])
        check("key guard does not send the same missing up again",
              guardState.takeOverdueKeys(at: 12, hardwareIsDown: { _ in false }).isEmpty)

        guardState.sawKeyDown(1, at: 20, repeat: false)
        check("key guard leaves a physically held key alone",
              guardState.takeOverdueKeys(at: 22, hardwareIsDown: { $0 == 1 }).isEmpty)
        check("key guard releases it when the hardware state later says up",
              guardState.takeOverdueKeys(at: 23, hardwareIsDown: { _ in false }) == [1])

        guardState.sawKeyDown(2, at: 30, repeat: false)
        guardState.sawKeyDown(2, at: 30.8, repeat: true)
        check("key guard key repeat does not restart the one-second clock",
              guardState.takeOverdueKeys(at: 31.05, hardwareIsDown: { _ in false }) == [2])

        guardState.sawKeyDown(3, at: 40, repeat: false)
        guardState.sawKeyUp(3)
        check("key guard forgets a key that was released in time",
              guardState.takeOverdueKeys(at: 42, hardwareIsDown: { _ in false }).isEmpty)

        var multiple = WindowKeyReleaseGuard(limit: 1)
        multiple.sawKeyDown(5, at: 0, repeat: false)
        multiple.sawKeyDown(2, at: 0, repeat: false)
        check("key guard reports overdue keys in a stable order",
              multiple.takeOverdueKeys(at: 1.5, hardwareIsDown: { _ in false }) == [2, 5])

        var held = WindowKeyReleaseGuard(limit: 1)
        held.sawKeyDown(7, at: 0, repeat: false)
        held.sawKeyDown(4, at: 0, repeat: false)
        check("closing hands back every held ordinary key exactly once",
              held.takeAllHeldKeys() == [4, 7] && held.takeAllHeldKeys().isEmpty)
    }

    static func payloads() {
        let snapshot = WindowSnapshot(width: 1024, height: 768)
        let open = windowEventPayload(kind: "open", cause: "app", at: "2026-01-01T00:00:00Z",
                                      window: snapshot)
        check("window event has event/kind/cause/at/window, no chars",
              open["event"] as? String == "window" && open["kind"] as? String == "open"
              && open["cause"] as? String == "app"
              && open["at"] as? String == "2026-01-01T00:00:00Z"
              && open["window"] != nil && open["chars"] == nil)
        let resize = windowEventPayload(kind: "resize", cause: nil,
                                        at: "2026-01-01T00:00:00Z", window: snapshot)
        check("window resize event has no cause", resize["cause"] == nil && resize["kind"] != nil)

        let fields = snapshot.object
        check("W carries exactly seq/open/fullscreen/resizes/width/height",
              Set(fields.keys) == ["seq", "open", "fullscreen", "resizes", "width", "height"])
        check("RFC3339 timestamp has a date, time and Z suffix",
              windowTimestamp().contains("T") && windowTimestamp().hasSuffix("Z"))

        let zh: WindowCommandParseResult = WindowCommand.parse([
            "id": 1, "action": "open", "fullscreen": true, "cause": "app",
            "title": "t", "lang": "zh",
        ])
        if case .success(let command) = zh {
            check("window open command parses all fields",
                  command.id == 1 && command.action == .open
                  && command.fullscreen == true && command.cause == "app"
                  && command.title == "t" && command.lang == "zh")
        } else {
            check("window open command parses all fields", false)
        }
        if case .success(let command) = WindowCommand.parse([
            "id": 2, "action": "open", "cause": "app", "title": "", "lang": "en",
        ]) {
            check("window open accepts an empty title (the title is then just the suffix)",
                  command.title == "")
        } else {
            check("window open accepts an empty title (the title is then just the suffix)", false)
        }
        if case .failure = WindowCommand.parse([
            "id": 1, "action": "close", "fullscreen": false, "cause": "app",
        ]) {
            check("window close command rejects fullscreen", true)
        } else {
            check("window close command rejects fullscreen", false)
        }
        if case .failure = WindowCommand.parse([
            "id": 1, "action": "open", "cause": "window", "title": "t", "lang": "en",
        ]) {
            check("window command cause is app or system", true)
        } else {
            check("window command cause is app or system", false)
        }
    }
}
