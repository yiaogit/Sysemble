// S36 j: what a helper process can observe, on this session, for "is there a
// usable screen?"  This only reads values; it makes no window and no prompt.
// Usage: conditions_main > s36-j.json

import AppKit
import CoreGraphics
import Foundation

struct Condition: Codable {
    let id: String
    let expression: String
    let meansNoUsableScreen: String
    let value: Bool
}

let screens = NSScreen.screens
let mainScreen = NSScreen.main
let mainDisplay = CGMainDisplayID()

var onlineCount: UInt32 = 0
CGGetOnlineDisplayList(0, nil, &onlineCount)
var activeCount: UInt32 = 0
CGGetActiveDisplayList(0, nil, &activeCount)

let modes = (CGDisplayCopyAllDisplayModes(mainDisplay, nil) as? [CGDisplayMode]) ?? []
let currentMode = CGDisplayCopyDisplayMode(mainDisplay)
let session = CGSessionCopyCurrentDictionary() as? [String: Any]

let screenInfo: [[String: Any]] = screens.map { screen in
    let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
    return [
        "screen_number": number?.intValue ?? -1,
        "frame_points": ["x": screen.frame.origin.x, "y": screen.frame.origin.y,
                         "width": screen.frame.width, "height": screen.frame.height],
        "visible_frame_points": ["x": screen.visibleFrame.origin.x,
                                 "y": screen.visibleFrame.origin.y,
                                 "width": screen.visibleFrame.width,
                                 "height": screen.visibleFrame.height],
        "backing_scale_factor": screen.backingScaleFactor,
    ]
}

let frame = mainScreen?.frame ?? .zero
let currentModeInfo: [String: Any] = currentMode.map { m in
    ["width": m.width, "height": m.height, "pixel_width": m.pixelWidth,
     "pixel_height": m.pixelHeight, "refresh_rate": m.refreshRate]
} ?? [:]

let sessionOnConsole: Bool? = {
    guard let session else { return nil }
    if let v = session["kCGSSessionOnConsoleKey"] as? Bool { return v }
    if let v = session["kCGSSessionOnConsoleKey"] as? NSNumber { return v.boolValue }
    return nil
}()

let conditions: [Condition] = [
    Condition(id: "no_screen_object", expression: "NSScreen.screens.isEmpty",
              meansNoUsableScreen: "no AppKit screen object at all", value: screens.isEmpty),
    Condition(id: "no_main_screen", expression: "NSScreen.main == nil",
              meansNoUsableScreen: "AppKit has no main screen", value: mainScreen == nil),
    Condition(id: "no_screen_with_positive_frame",
              expression: "!NSScreen.screens.contains { $0.frame.width > 0 && $0.frame.height > 0 }",
              meansNoUsableScreen: "no screen object has a non-empty frame",
              value: !screens.contains { $0.frame.width > 0 && $0.frame.height > 0 }),
    Condition(id: "no_online_display", expression: "CGGetOnlineDisplayList gives count == 0",
              meansNoUsableScreen: "Core Graphics reports no online display", value: onlineCount == 0),
    Condition(id: "no_active_display", expression: "CGGetActiveDisplayList gives count == 0",
              meansNoUsableScreen: "Core Graphics reports no active display", value: activeCount == 0),
    Condition(id: "main_display_zero", expression: "CGMainDisplayID() == 0",
              meansNoUsableScreen: "there is no main display ID", value: mainDisplay == 0),
    Condition(id: "main_display_offline", expression: "!CGDisplayIsOnline(CGMainDisplayID())",
              meansNoUsableScreen: "the main display is not online",
              value: CGDisplayIsOnline(mainDisplay) == 0),
    Condition(id: "no_display_modes", expression: "CGDisplayCopyAllDisplayModes(main, nil) is nil or empty",
              meansNoUsableScreen: "the main display offers no display mode", value: modes.isEmpty),
    Condition(id: "no_current_mode", expression: "CGDisplayCopyDisplayMode(main) == nil",
              meansNoUsableScreen: "the main display has no current mode", value: currentMode == nil),
    Condition(id: "not_console_session",
              expression: "CGSessionCopyCurrentDictionary() is nil or kCGSSessionOnConsoleKey is false",
              meansNoUsableScreen: "this process is not in the console graphical session",
              value: sessionOnConsole != true),
]
let conditionObjects: [[String: Any]] = conditions.map {
    ["id": $0.id, "expression": $0.expression,
     "means_no_usable_screen": $0.meansNoUsableScreen, "value": $0.value]
}

let formatter = ISO8601DateFormatter()
let output: [String: Any] = [
    "sampled_at": formatter.string(from: Date()),
    "process": "a fresh accessory-policy, not activated, no window",
    "operating_system": ProcessInfo.processInfo.operatingSystemVersionString,
    "values": [
        "nsscreen_count": screens.count,
        "nsscreen_main_present": mainScreen != nil,
        "nsscreen_main_frame_points": ["width": frame.width, "height": frame.height],
        "screens": screenInfo,
        "cg_main_display_id": mainDisplay,
        "cg_online_display_count": Int(onlineCount),
        "cg_active_display_count": Int(activeCount),
        "cg_display_online": CGDisplayIsOnline(mainDisplay) != 0,
        "cg_display_active": CGDisplayIsActive(mainDisplay) != 0,
        "cg_display_asleep": CGDisplayIsAsleep(mainDisplay) != 0,
        "cg_display_bounds": ["width": CGDisplayBounds(mainDisplay).width,
                              "height": CGDisplayBounds(mainDisplay).height],
        "cg_mode_count": modes.count,
        "cg_current_mode": currentModeInfo,
        "console_session_present": session != nil,
        "console_session_on_console": sessionOnConsole ?? false,
        "cg_session_keys": session.map { Array($0.keys).sorted() } ?? [],
    ] as [String: Any],
    "candidate_conditions": conditionObjects,
]
let data = try! JSONSerialization.data(withJSONObject: output,
                                       options: [.prettyPrinted, .sortedKeys])
FileHandle.standardOutput.write(data)
FileHandle.standardOutput.write(Data([0x0a]))
