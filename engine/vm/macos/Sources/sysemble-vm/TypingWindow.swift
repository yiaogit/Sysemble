// The AppKit side of typing the clipboard's text into the guest (MV contract
// 2.8): reading the clipboard, making the key events, the sheets, and the
// timers on the main run loop.  The rules are in Typing.swift.  Everything
// here runs on the main thread.

import AppKit
import Foundation

/// What the display object gives to typing.  `deliver` and `windowNumber`
/// are the ones a peer target's keys already use.
protocol TypingDisplay: AnyObject {
    var windowNumber: Int { get }
    func deliver(_ event: NSEvent)

    /// The native window, for the sheets.
    var typingWindow: NSWindow? { get }
    var typingLanguage: String { get }
    /// `W.open`, and no close under way.
    var typingWindowIsOpen: Bool { get }
    var typingMachineIsRunning: Bool { get }
    func typingReleaseInputs()
    func typingShowProgress(_ text: String?)
    func typingEmit(kind: String, characters: Int)
}

/// One-shot timers in the common modes, so that a menu or a resize does not
/// hold a key down in the guest.
private final class MainLoopTypingTimer: TypingTimer {
    private var timer: Timer?
    private var action: (() -> Void)?

    init(delay: TimeInterval, action: @escaping () -> Void) {
        self.action = action
        let timer = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
            self?.fire()
        }
        self.timer = timer
        RunLoop.main.add(timer, forMode: .common)
    }

    deinit {
        timer?.invalidate()
    }

    private func fire() {
        let action = self.action
        cancel()
        action?()
    }

    func cancel() {
        timer?.invalidate()
        timer = nil
        action = nil
    }
}

private final class MainLoopTypingClock: TypingClock {
    private var activity: NSObjectProtocol?

    var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    func after(_ delay: TimeInterval, _ action: @escaping () -> Void) -> TypingTimer {
        MainLoopTypingTimer(delay: delay, action: action)
    }

    /// Without this the system may slow the timers of a covered window, and
    /// a key held that long repeats in the guest.
    func runChanged(active: Bool) {
        if active, activity == nil {
            activity = ProcessInfo.processInfo.beginActivity(
                options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical],
                reason: "typing the clipboard's text into the guest"
            )
        } else if !active, let current = activity {
            ProcessInfo.processInfo.endActivity(current)
            activity = nil
        }
    }
}

/// The object the display owns.
final class WindowTyping: TypingHost {
    private weak var display: TypingDisplay?
    private let controller: TypingController
    /// Off screen: no sheet is put up, it waits for a test action instead.
    private let offscreen: Bool
    /// With the test actions on, the real clipboard is never read.
    private let testActions: Bool
    private var testClipboard = TypingClipboard(types: [], text: nil)
    private var testReleaseCount = 0
    private var alert: NSAlert?
    private var sheet: TypingSheet?
    private var sheetDone: ((Bool) -> Void)?

    init(display: TypingDisplay, offscreen: Bool, testActions: Bool) {
        self.display = display
        self.offscreen = offscreen
        self.testActions = testActions
        controller = TypingController(clock: MainLoopTypingClock())
        controller.host = self
    }

    var isTyping: Bool { controller.isTyping }
    var sheetIsUp: Bool { controller.sheetIsUp }

    /// The item's action in the Edit menu.
    func chooseFromMenu() {
        controller.chooseItem(byShortcut: false)
    }

    /// The key monitor claimed the item's shortcut.  Unless the outcome is
    /// `ignored`, the guest's modifiers have been released.
    func chooseByShortcut() -> TypingRequestOutcome {
        controller.chooseItem(byShortcut: true)
    }

    func cancel(_ cause: TypingCancelCause) {
        controller.cancel(cause)
    }

    /// For the key monitor, after its own shortcuts.
    func physicalKey(_ event: NSEvent) -> TypingKeyVerdict {
        let kind: TypingKeyKind
        switch event.type {
        case .keyDown: kind = .keyDown
        case .keyUp: kind = .keyUp
        case .flagsChanged: kind = .flagsChanged
        default: return .passOn
        }
        // `isARepeat` may only be asked of a key-down or key-up event.
        let isRepeat = kind == .keyDown && event.isARepeat
        return controller.physicalKey(
            kind, code: event.keyCode, flags: event.modifierFlags.rawValue, isRepeat: isRepeat
        )
    }

    // MARK: - TypingHost

    var typingLanguage: String { display?.typingLanguage ?? "zh" }
    var typingWindowIsOpen: Bool { display?.typingWindowIsOpen ?? false }
    var typingMachineIsRunning: Bool { display?.typingMachineIsRunning ?? false }

    func typingReadClipboard() -> TypingClipboard {
        if testActions { return testClipboard }
        let pasteboard = NSPasteboard.general
        var names = (pasteboard.types ?? []).map { $0.rawValue }
        for item in pasteboard.pasteboardItems ?? [] {
            names.append(contentsOf: item.types.map { $0.rawValue })
        }
        var found = TypingClipboard(types: names, text: nil)
        if !found.carriesFiles, pasteboard.availableType(from: [.string]) != nil {
            found.text = pasteboard.string(forType: .string)
        }
        return found
    }

    func typingDeliver(_ event: TypingKeyEvent) -> Bool {
        guard let display else { return false }
        let type: NSEvent.EventType
        switch event.kind {
        case .keyDown: type = .keyDown
        case .keyUp: type = .keyUp
        case .flagsChanged: type = .flagsChanged
        }
        guard let made = NSEvent.keyEvent(
            with: type, location: .zero,
            modifierFlags: NSEvent.ModifierFlags(rawValue: event.flags),
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: display.windowNumber, context: nil,
            characters: event.text, charactersIgnoringModifiers: event.plain,
            isARepeat: false, keyCode: event.code
        ) else {
            return false
        }
        display.deliver(made)
        return true
    }

    func typingReleaseInputs() {
        testReleaseCount += 1
        display?.typingReleaseInputs()
    }

    func typingShowProgress(_ text: String?) {
        display?.typingShowProgress(text)
    }

    func typingEmit(kind: String, characters: Int) {
        display?.typingEmit(kind: kind, characters: characters)
    }

    func typingPresent(_ sheet: TypingSheet, done: @escaping (Bool) -> Void) {
        self.sheet = sheet
        sheetDone = done
        // A sheet would order its window in, so there is none off screen.
        if offscreen { return }
        guard let window = display?.typingWindow else {
            finishSheet(confirmed: false)
            return
        }
        let alert = NSAlert()
        alert.messageText = sheet.message
        alert.informativeText = sheet.detail
        if let confirm = sheet.confirm {
            alert.addButton(withTitle: confirm)
            let dismiss = alert.addButton(withTitle: sheet.dismiss)
            dismiss.keyEquivalent = "\u{1b}"
        } else {
            alert.addButton(withTitle: sheet.dismiss)
        }
        self.alert = alert
        alert.beginSheetModal(for: window) { [weak self, weak alert] response in
            // A sheet that was dismissed has already been forgotten.
            guard let self, let alert, self.alert === alert else { return }
            self.finishSheet(
                confirmed: sheet.confirm != nil && response == .alertFirstButtonReturn
            )
        }
    }

    func typingDismissSheet() {
        let ending = alert
        alert = nil
        sheet = nil
        sheetDone = nil
        guard let ending else { return }
        if let parent = ending.window.sheetParent {
            parent.endSheet(ending.window, returnCode: .cancel)
        }
        ending.window.orderOut(nil)
    }

    private func finishSheet(confirmed: Bool) {
        let done = sheetDone
        alert = nil
        sheet = nil
        sheetDone = nil
        done?(confirmed)
    }

    // MARK: - Env-gated actions for the offscreen tests

    /// The `typing-*` actions of the `test-window` command; nil for another
    /// action.  The caller has checked the environment variable.  The text is
    /// never in a reply.
    func testAction(_ object: [String: Any]) -> [String: Any]? {
        guard let action = object["do"] as? String, action.hasPrefix("typing-") else {
            return nil
        }
        switch action {
        case "typing-clipboard":
            // `text` absent: no plain text.  `types`: the other types present.
            testClipboard = TypingClipboard(
                types: object["types"] as? [String] ?? [], text: object["text"] as? String
            )
        case "typing-choose":
            chooseFromMenu()
        case "typing-answer":
            guard sheet != nil else {
                return ["ok": false, "do": action, "error": "no sheet is up"]
            }
            finishSheet(confirmed: object["confirm"] as? Bool ?? false)
        case "typing-state":
            break
        default:
            return ["ok": false, "do": action, "error": "unknown typing action"]
        }
        return ["ok": true, "do": action, "typing": testState()]
    }

    private func testState() -> [String: Any] {
        var state: [String: Any] = [
            "active": controller.isTyping,
            "sent": controller.sent,
            "total": controller.total,
            "releases": testReleaseCount,
            "cancelCause": controller.lastCancelCause?.rawValue ?? "",
            "sheet": sheet != nil,
        ]
        if let sheet {
            // The message only: the detail of a confirmation has the text.
            state["sheetMessage"] = sheet.message
            state["sheetConfirms"] = sheet.confirm != nil
        }
        return state
    }
}
