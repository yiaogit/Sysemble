// Typing the host clipboard's text into the guest (MV contract 2.8): the key
// table, the checks on the text, the key steps and their pace, and the one
// object that runs them.  This file uses only Foundation so that
// tests/typing_probe.swift can compile it without an application object.  The
// parts that need AppKit are in TypingWindow.swift.
//
// The text itself is never put into an event, a log line or a test reply.

import Foundation

// MARK: - The key table

/// One character and the key that makes it on a US keyboard.
struct TypingKey: Equatable {
    let character: Character
    /// The macOS virtual key code.
    let code: UInt16
    let shift: Bool
    /// The character the same key makes without shift.
    let plain: Character
}

enum TypingTable {
    private static let plainCodes: [Character: UInt16] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
        "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
        "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
        "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "\n": 36, "l": 37,
        "j": 38, "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46,
        ".": 47, "\t": 48, " ": 49, "`": 50,
    ]

    private static let shiftedOf: [Character: Character] = [
        "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
        "(": "9", ")": "0", "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";",
        "\"": "'", "<": ",", ">": ".", "?": "/", "~": "`",
    ]

    /// The 95 printable ASCII characters in code order, then tab and newline:
    /// the order of spec/keymap/us-ascii.json.
    static let entries: [TypingKey] = {
        var characters: [Character] = []
        for value in UInt8(32)...UInt8(126) {
            characters.append(Character(UnicodeScalar(value)))
        }
        characters.append("\t")
        characters.append("\n")
        return characters.compactMap { makeKey($0) }
    }()

    private static let byCharacter: [Character: TypingKey] = {
        var table: [Character: TypingKey] = [:]
        for entry in entries {
            table[entry.character] = entry
        }
        return table
    }()

    static func key(for character: Character) -> TypingKey? {
        byCharacter[character]
    }

    private static func makeKey(_ character: Character) -> TypingKey? {
        if let code = plainCodes[character] {
            return TypingKey(character: character, code: code, shift: false, plain: character)
        }
        var base = shiftedOf[character]
        if base == nil, let value = character.asciiValue, value >= 65, value <= 90 {
            base = Character(UnicodeScalar(value + 32))
        }
        guard let plain = base, let code = plainCodes[plain] else { return nil }
        return TypingKey(character: character, code: code, shift: true, plain: plain)
    }

    /// The table in the shape of spec/keymap/us-ascii.json.
    static func jsonObject() -> [String: Any] {
        var rows: [[String: Any]] = []
        for entry in entries {
            rows.append([
                "char": String(entry.character),
                "mac_key_code": Int(entry.code),
                "shift": entry.shift,
            ])
        }
        return ["layout": "us", "entries": rows]
    }
}

// MARK: - The clipboard and the checks

/// What was found on the clipboard: its type names and its plain text.
struct TypingClipboard {
    var types: [String]
    var text: String?

    static let fileTypes: Set<String> = [
        "public.file-url",
        "NSFilenamesPboardType",
        "Apple files promise pasteboard type",
        "com.apple.pasteboard.promised-file-url",
        "com.apple.pasteboard.promised-file-content-type",
    ]

    var carriesFiles: Bool {
        types.contains { TypingClipboard.fileTypes.contains($0) }
    }

    /// A copied file comes with its name as plain text; that is not text the
    /// user copied, so any file type means "no text".
    var plainText: String? {
        guard !carriesFiles, let text, !text.isEmpty else { return nil }
        return text
    }
}

/// Why nothing was typed.
enum TypingRefusal: Equatable {
    case noText
    case tooLong
    /// The first character that has no key, counted from 1 after newlines
    /// were normalised.
    case outsideTable(position: Int)
    case machineNotRunning
}

/// Text that passed every check: newlines are normalised and every character
/// is in the table.
struct TypingText: Equatable {
    static let limit = 600
    static let previewLength = 80

    let characters: [Character]

    enum Result: Equatable {
        case ready(TypingText)
        case refused(TypingRefusal)
    }

    /// `\r\n` and `\r` become one newline.  At most `atMost` characters are
    /// made, so that a huge clipboard costs no more than a small one.  It works
    /// on scalars because Swift takes "\r\n" for one character.
    static func normalize(_ raw: String, atMost: Int = Int.max) -> [Unicode.Scalar] {
        var result: [Unicode.Scalar] = []
        var afterReturn = false
        for scalar in raw.unicodeScalars {
            if afterReturn, scalar.value == 10 {
                afterReturn = false
                continue
            }
            if result.count >= atMost { break }
            afterReturn = scalar.value == 13
            result.append(afterReturn ? Unicode.Scalar(UInt8(10)) : scalar)
        }
        return result
    }

    static func check(_ clipboard: TypingClipboard) -> Result {
        guard let raw = clipboard.plainText else { return .refused(.noText) }
        let scalars = normalize(raw, atMost: limit + 1)
        var characters: [Character] = []
        for scalar in scalars {
            let character = Character(scalar)
            guard TypingTable.key(for: character) != nil else {
                return .refused(.outsideTable(position: characters.count + 1))
            }
            characters.append(character)
        }
        guard characters.count <= limit else { return .refused(.tooLong) }
        return .ready(TypingText(characters: characters))
    }

    var needsConfirmation: Bool {
        characters.contains("\n")
    }

    /// The number of lines.  A newline at the very end finishes the last line
    /// and does not begin another.
    var lineCount: Int {
        let newlines = characters.filter { $0 == "\n" }.count
        return characters.last == "\n" ? newlines : newlines + 1
    }

    /// The first 80 characters, with newlines and tabs as visible signs so
    /// that a sheet stays small whatever they are.
    var preview: String {
        var shown = ""
        for character in characters.prefix(TypingText.previewLength) {
            switch character {
            case "\n": shown += "⏎"
            case "\t": shown += "⇥"
            default: shown.append(character)
            }
        }
        return characters.count > TypingText.previewLength ? shown + "…" : shown
    }
}

// MARK: - Key events and their pace

enum TypingAction: Equatable {
    case shiftDown
    case keyDown(TypingKey)
    case keyUp(TypingKey)
    case shiftUp
}

struct TypingStep: Equatable {
    /// Seconds between the step before this one and this one.
    let delay: TimeInterval
    let action: TypingAction
}

enum TypingPace {
    static let hold: TimeInterval = 0.005
    static let gap: TimeInterval = 0.005

    /// The first step also waits one gap: it follows the release of whatever
    /// the user still held (the shortcut's own command and shift).
    static func steps(for text: TypingText) -> [TypingStep] {
        var steps: [TypingStep] = []
        for character in text.characters {
            guard let key = TypingTable.key(for: character) else { continue }
            if key.shift {
                steps.append(TypingStep(delay: gap, action: .shiftDown))
                steps.append(TypingStep(delay: hold, action: .keyDown(key)))
                steps.append(TypingStep(delay: hold, action: .keyUp(key)))
                steps.append(TypingStep(delay: gap, action: .shiftUp))
            } else {
                steps.append(TypingStep(delay: gap, action: .keyDown(key)))
                steps.append(TypingStep(delay: hold, action: .keyUp(key)))
            }
        }
        return steps
    }
}

enum TypingKeyKind: Equatable {
    case keyDown
    case keyUp
    case flagsChanged
}

/// The fields of the application event made for one step.  The raw flags are
/// those of the measured runs (S38).
struct TypingKeyEvent: Equatable {
    let kind: TypingKeyKind
    let code: UInt16
    let flags: UInt
    let text: String
    let plain: String

    static let shiftCode: UInt16 = 56
    static let shiftFlags: UInt = 0x20102
    static let noModifierFlags: UInt = 0x100

    init(_ action: TypingAction) {
        switch action {
        case .shiftDown, .shiftUp:
            kind = .flagsChanged
            code = TypingKeyEvent.shiftCode
            flags = action == .shiftDown
                ? TypingKeyEvent.shiftFlags : TypingKeyEvent.noModifierFlags
            text = ""
            plain = ""
        case .keyDown(let key):
            kind = .keyDown
            code = key.code
            flags = key.shift ? TypingKeyEvent.shiftFlags : 0
            text = String(key.character)
            plain = String(key.plain)
        case .keyUp(let key):
            kind = .keyUp
            code = key.code
            flags = key.shift ? TypingKeyEvent.shiftFlags : 0
            text = String(key.character)
            plain = String(key.plain)
        }
    }
}

enum TypingModifiers {
    /// Shift, control, option and command, on either side.
    static let anyMask: UInt = 0x1E0000

    /// Whether a flags-changed event is a press.  The left and right keys of
    /// a pair have their own bits; an event without those bits is judged by
    /// the pair's common bit.  Caps lock sends one event for each press.
    static func isPress(code: UInt16, flags: UInt) -> Bool {
        let bits: (common: UInt, own: UInt, pair: UInt)
        switch code {
        case 56: bits = (0x20000, 0x2, 0x6)
        case 60: bits = (0x20000, 0x4, 0x6)
        case 59: bits = (0x40000, 0x1, 0x2001)
        case 62: bits = (0x40000, 0x2000, 0x2001)
        case 58: bits = (0x80000, 0x20, 0x60)
        case 61: bits = (0x80000, 0x40, 0x60)
        case 55: bits = (0x100000, 0x8, 0x18)
        case 54: bits = (0x100000, 0x10, 0x18)
        case 63: bits = (0x800000, 0, 0)
        default: return true
        }
        if flags & bits.common == 0 { return false }
        if flags & bits.pair == 0 { return true }
        return flags & bits.own != 0
    }
}

// MARK: - Wording

/// A sheet on the window.  Without `confirm` it only says something.
struct TypingSheet: Equatable {
    let message: String
    let detail: String
    let confirm: String?
    let dismiss: String
}

enum TypingWords {
    static func menuTitle(_ language: String) -> String {
        language == "en" ? "Type the Clipboard's Text into the Guest" : "把剪贴板里的文字敲进去"
    }

    static func progress(_ sent: Int, of total: Int, _ language: String) -> String {
        language == "en"
            ? "Typing \(sent)/\(total), any key stops it"
            : "正在敲入 \(sent)/\(total)，按任意键停止"
    }

    static func refusal(_ refusal: TypingRefusal, _ language: String) -> TypingSheet {
        let english = language == "en"
        let message: String
        let detail: String
        switch refusal {
        case .noText:
            message = english ? "There is no text on the clipboard." : "剪贴板里没有文字"
            detail = english
                ? "Nothing was typed. A copied file or picture is not text."
                : "没有敲入任何内容。复制的文件或图片不算文字。"
        case .tooLong:
            message = english ? "The text is too long." : "文字太长"
            detail = english
                ? "Nothing was typed. At most \(TypingText.limit) characters can be typed at a time."
                : "没有敲入任何内容。一次最多敲入 \(TypingText.limit) 个字符。"
        case .outsideTable(let position):
            message = english
                ? "The text has a character that cannot be typed."
                : "文字里有不能敲入的字符"
            detail = english
                ? "Nothing was typed. The first one is character \(position). Only the letters, "
                    + "digits and signs of a US keyboard, spaces, tabs and newlines can be typed."
                : "没有敲入任何内容。第一个在第 \(position) 个字符。"
                    + "只能敲入美式键盘上的字母、数字、符号，以及空格、制表和换行。"
        case .machineNotRunning:
            message = english ? "The machine is not running." : "这台机器没有在运行"
            detail = english
                ? "Nothing was typed. Resume the machine first."
                : "没有敲入任何内容。先让机器继续运行。"
        }
        return TypingSheet(
            message: message, detail: detail, confirm: nil, dismiss: english ? "OK" : "好"
        )
    }

    static func confirmation(_ text: TypingText, _ language: String) -> TypingSheet {
        let lines = text.lineCount
        if language == "en" {
            return TypingSheet(
                message: lines == 1 ? "The text has 1 line." : "The text has \(lines) lines.",
                detail: "Each line will be run as if Return were pressed.\n\n"
                    + "The first \(TypingText.previewLength) characters:\n\(text.preview)",
                confirm: "Type", dismiss: "Cancel"
            )
        }
        return TypingSheet(
            message: "这段文字有 \(lines) 行",
            detail: "每一行会像按了回车一样被执行。\n\n"
                + "开头 \(TypingText.previewLength) 个字符：\n\(text.preview)",
            confirm: "敲入", dismiss: "取消"
        )
    }
}

// MARK: - What the run needs from outside

/// A step that is waiting for its time.
protocol TypingTimer: AnyObject {
    func cancel()
}

/// The time and the waiting.  The probe has a clock of its own.
protocol TypingClock: AnyObject {
    var now: TimeInterval { get }
    /// Run `action` once on the main run loop, `delay` seconds from now.
    func after(_ delay: TimeInterval, _ action: @escaping () -> Void) -> TypingTimer
    /// A run begins or ends; the host must not slow timers down in between.
    func runChanged(active: Bool)
}

/// The window side.  Every call is made on the main thread.
protocol TypingHost: AnyObject {
    /// "zh" or "en", from the latest `open`.
    var typingLanguage: String { get }
    /// The window is open and is not being closed.
    var typingWindowIsOpen: Bool { get }
    var typingMachineIsRunning: Bool { get }
    func typingReadClipboard() -> TypingClipboard
    /// Hand one key event to the machine's view; false when it cannot be made.
    func typingDeliver(_ event: TypingKeyEvent) -> Bool
    /// Release every modifier, held key and mouse button in the guest.
    func typingReleaseInputs()
    /// Text for the title bar; nil restores the plain title.
    func typingShowProgress(_ text: String?)
    /// Put a sheet on the window.  `done` gets true only for `confirm`.
    func typingPresent(_ sheet: TypingSheet, done: @escaping (Bool) -> Void)
    /// Take the sheet away.  `done` may still be called; it is then ignored.
    func typingDismissSheet()
    /// Emit the window event `typed` or `type_cancelled`.
    func typingEmit(kind: String, characters: Int)
}

// MARK: - One run

enum TypingCancelCause: String {
    case key
    case menu
    case hide
    case pause
    case stop
    /// The window or the machine went away without a cancel.
    case unavailable
    case undeliverable
}

/// What choosing the menu item came to.
enum TypingRequestOutcome: Equatable {
    case started
    case asked
    case refused(TypingRefusal)
    case cancelled
    /// No window, or a sheet is already up, or the shortcut's own modifiers
    /// have just cancelled the run.
    case ignored
}

/// What the key monitor does with an event it saw.
enum TypingKeyVerdict: Equatable {
    /// Treat it as if there were no typing.
    case passOn
    /// Neither the view nor the menu may see it.
    case swallow
    /// A sheet is up: return the event at once and keep no record of it.
    case leaveAlone
}

final class TypingController {
    private enum Phase {
        case idle
        case sheet
        case typing
    }

    static let progressInterval: TimeInterval = 0.1

    weak var host: TypingHost?
    private let clock: TypingClock
    private var phase: Phase = .idle
    private var generation = 0
    private var steps: [TypingStep] = []
    private var nextStep = 0
    private var timer: TypingTimer?
    private var heldKey: TypingKey?
    private var shiftHeld = false
    private var delivering = false
    private var lastProgress: TimeInterval = 0
    private var cancelledByModifier = false

    private(set) var total = 0
    /// Characters whose key went down in the guest.
    private(set) var sent = 0
    private(set) var lastCancelCause: TypingCancelCause?

    init(clock: TypingClock) {
        self.clock = clock
    }

    var isTyping: Bool { phase == .typing }
    var sheetIsUp: Bool { phase == .sheet }

    /// The menu item, by the mouse or by its shortcut.  During a run it stops
    /// the run and starts nothing.
    @discardableResult
    func chooseItem(byShortcut: Bool) -> TypingRequestOutcome {
        if byShortcut, cancelledByModifier {
            // Pressing the shortcut's command or shift already stopped the
            // run; the rest of the same shortcut must not start another.
            cancelledByModifier = false
            return .ignored
        }
        cancelledByModifier = false
        switch phase {
        case .typing:
            cancel(.menu)
            return .cancelled
        case .sheet:
            return .ignored
        case .idle:
            break
        }
        guard let host, host.typingWindowIsOpen else { return .ignored }
        // The guest saw the shortcut's modifiers go down.  It would take them
        // for part of the text, and with a sheet up it would never see them
        // come up again.
        host.typingReleaseInputs()
        guard host.typingMachineIsRunning else { return refuse(.machineNotRunning) }
        switch TypingText.check(host.typingReadClipboard()) {
        case .refused(let reason):
            return refuse(reason)
        case .ready(let text):
            guard text.needsConfirmation else { return start(text) }
            present(TypingWords.confirmation(text, host.typingLanguage)) { [weak self] confirmed in
                if confirmed {
                    _ = self?.start(text)
                }
            }
            return .asked
        }
    }

    /// Stop now.  A run in progress releases what it holds and emits
    /// `type_cancelled`; a sheet is taken away and nothing is typed or
    /// emitted.  Returns whether a run was stopped.
    @discardableResult
    func cancel(_ cause: TypingCancelCause) -> Bool {
        switch phase {
        case .idle:
            return false
        case .sheet:
            generation += 1
            phase = .idle
            host?.typingDismissSheet()
            return false
        case .typing:
            break
        }
        let key = heldKey
        let shift = shiftHeld
        endRun()
        lastCancelCause = cause
        if let host {
            delivering = true
            if let key {
                _ = host.typingDeliver(TypingKeyEvent(.keyUp(key)))
            }
            if shift {
                _ = host.typingDeliver(TypingKeyEvent(.shiftUp))
            }
            host.typingReleaseInputs()
            delivering = false
            host.typingShowProgress(nil)
            host.typingEmit(kind: "type_cancelled", characters: sent)
        }
        return true
    }

    /// The key monitor asks this for every key event that is not one of the
    /// helper's own shortcuts.  A press stops the run and goes on to the
    /// guest.  Releases and repeats of keys that were already down when the
    /// run began are kept from the guest: it was told they came up, and a
    /// shift released in the middle of a capital letter would change it.
    func physicalKey(_ kind: TypingKeyKind, code: UInt16, flags: UInt,
                     isRepeat: Bool) -> TypingKeyVerdict {
        if delivering { return .passOn }
        if phase == .sheet { return .leaveAlone }
        switch kind {
        case .keyUp:
            return phase == .typing ? .swallow : .passOn
        case .keyDown:
            if phase == .typing {
                if isRepeat { return .swallow }
                cancel(.key)
            }
            cancelledByModifier = false
            return .passOn
        case .flagsChanged:
            let modifiersHeld = flags & TypingModifiers.anyMask != 0
            if !modifiersHeld { cancelledByModifier = false }
            guard phase == .typing else { return .passOn }
            guard TypingModifiers.isPress(code: code, flags: flags) else { return .swallow }
            cancel(.key)
            cancelledByModifier = modifiersHeld
            return .passOn
        }
    }

    private func refuse(_ reason: TypingRefusal) -> TypingRequestOutcome {
        if let host {
            present(TypingWords.refusal(reason, host.typingLanguage)) { _ in }
        }
        return .refused(reason)
    }

    private func present(_ sheet: TypingSheet, then: @escaping (Bool) -> Void) {
        generation += 1
        let current = generation
        phase = .sheet
        host?.typingPresent(sheet) { [weak self] confirmed in
            guard let self, self.phase == .sheet, self.generation == current else { return }
            self.phase = .idle
            then(confirmed)
        }
    }

    private func start(_ text: TypingText) -> TypingRequestOutcome {
        guard phase == .idle, let host, host.typingWindowIsOpen else { return .ignored }
        guard host.typingMachineIsRunning else { return refuse(.machineNotRunning) }
        steps = TypingPace.steps(for: text)
        guard !steps.isEmpty else { return .ignored }
        generation += 1
        phase = .typing
        nextStep = 0
        total = text.characters.count
        sent = 0
        lastCancelCause = nil
        clock.runChanged(active: true)
        showProgress(on: host)
        scheduleNextStep()
        return .started
    }

    private func scheduleNextStep() {
        let current = generation
        timer = clock.after(steps[nextStep].delay) { [weak self] in
            guard let self, self.phase == .typing, self.generation == current else { return }
            self.timer = nil
            self.performStep()
        }
    }

    private func performStep() {
        guard let host, host.typingWindowIsOpen, host.typingMachineIsRunning else {
            cancel(.unavailable)
            return
        }
        let action = steps[nextStep].action
        let current = generation
        switch action {
        case .shiftDown: shiftHeld = true
        case .keyDown(let key): heldKey = key
        case .keyUp, .shiftUp: break
        }
        delivering = true
        let delivered = host.typingDeliver(TypingKeyEvent(action))
        delivering = false
        guard phase == .typing, generation == current else { return }
        guard delivered else {
            cancel(.undeliverable)
            return
        }
        switch action {
        case .shiftDown: break
        case .keyDown: sent += 1
        case .keyUp: heldKey = nil
        case .shiftUp: shiftHeld = false
        }
        nextStep += 1
        if nextStep == steps.count {
            endRun()
            host.typingShowProgress(nil)
            host.typingEmit(kind: "typed", characters: sent)
            return
        }
        if clock.now - lastProgress >= TypingController.progressInterval {
            showProgress(on: host)
        }
        scheduleNextStep()
    }

    private func showProgress(on host: TypingHost) {
        lastProgress = clock.now
        host.typingShowProgress(TypingWords.progress(sent, of: total, host.typingLanguage))
    }

    /// The one way out of a run: no timer and no text stays behind.
    private func endRun() {
        timer?.cancel()
        timer = nil
        generation += 1
        phase = .idle
        steps = []
        nextStep = 0
        heldKey = nil
        shiftHeld = false
        clock.runChanged(active: false)
    }
}
