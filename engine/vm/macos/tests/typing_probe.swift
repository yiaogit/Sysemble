// Static probe for Typing.swift (compiled by tests/vm_test.sh, no VM).
//
//   typing-probe <path of spec/keymap/us-ascii.json>
//
// One process exercises the rules of typing the clipboard's text (MV contract
// 2.8) against a clock that only moves when told to and a guest that turns
// the key events back into text: normalisation, the checks, the confirmation,
// the key events of the whole table, the pace, every way to stop, the
// reported character count, and the key table against the data file.

import Foundation
import Darwin

final class FakeTimer: TypingTimer {
    let due: TimeInterval
    private(set) var action: (() -> Void)?

    init(due: TimeInterval, action: @escaping () -> Void) {
        self.due = due
        self.action = action
    }

    func cancel() {
        action = nil
    }

    func take() -> (() -> Void)? {
        let taken = action
        action = nil
        return taken
    }
}

final class FakeClock: TypingClock {
    var now: TimeInterval = 1000
    /// How late every timer fires, as on a busy main loop.
    var lateness: TimeInterval = 0
    var active = false
    var activeChanges = 0
    private var timers: [FakeTimer] = []

    func after(_ delay: TimeInterval, _ action: @escaping () -> Void) -> TypingTimer {
        let timer = FakeTimer(due: now + delay, action: action)
        timers.append(timer)
        return timer
    }

    func runChanged(active: Bool) {
        self.active = active
        activeChanges += 1
    }

    var waiting: Int {
        timers.filter { $0.action != nil }.count
    }

    /// Fire the earliest timer; false when none waits.
    func fireNext() -> Bool {
        timers = timers.filter { $0.action != nil }
        guard let first = timers.min(by: { $0.due < $1.due }) else { return false }
        now = max(now, first.due + lateness)
        if let action = first.take() {
            action()
        }
        return true
    }

    func runAll() {
        var turns = 0
        while turns < 100_000, fireNext() {
            turns += 1
        }
    }
}

/// The window and the guest behind it.
final class FakeHost: TypingHost {
    let clock: FakeClock
    var typingLanguage = "en"
    var typingWindowIsOpen = true
    var typingMachineIsRunning = true
    var clipboard = TypingClipboard(types: ["public.utf8-plain-text"], text: nil)
    var clipboardReads = 0
    var events: [TypingKeyEvent] = []
    var times: [TimeInterval] = []
    var releases = 0
    var progress: String?
    var progressTexts: [String] = []
    var sheet: TypingSheet?
    var sheetDone: ((Bool) -> Void)?
    var dismissals = 0
    var emitted: [String] = []
    var deliverable = true

    // The guest.
    var guestText = ""
    var guestShift = false
    var guestDown: Set<UInt16> = []

    init(clock: FakeClock) {
        self.clock = clock
    }

    func typingReadClipboard() -> TypingClipboard {
        clipboardReads += 1
        return clipboard
    }

    func typingDeliver(_ event: TypingKeyEvent) -> Bool {
        guard deliverable else { return false }
        events.append(event)
        times.append(clock.now)
        switch event.kind {
        case .flagsChanged:
            guestShift = event.flags & 0x20000 != 0
        case .keyDown:
            guestDown.insert(event.code)
            let shift = guestShift
            if let entry = TypingTable.entries.first(where: {
                $0.code == event.code && $0.shift == shift
            }) {
                guestText.append(entry.character)
            } else {
                guestText.append("?")
                guestText.append("?")
            }
        case .keyUp:
            guestDown.remove(event.code)
        }
        return true
    }

    func typingReleaseInputs() {
        releases += 1
    }

    func typingShowProgress(_ text: String?) {
        progress = text
        if let text {
            progressTexts.append(text)
        }
    }

    func typingPresent(_ sheet: TypingSheet, done: @escaping (Bool) -> Void) {
        self.sheet = sheet
        sheetDone = done
    }

    func typingDismissSheet() {
        dismissals += 1
        sheet = nil
    }

    func typingEmit(kind: String, characters: Int) {
        emitted.append("\(kind):\(characters)")
    }

    func answer(_ confirmed: Bool) {
        let done = sheetDone
        sheet = nil
        sheetDone = nil
        done?(confirmed)
    }
}

struct Rig {
    let clock: FakeClock
    let host: FakeHost
    let controller: TypingController

    init(_ text: String?, types: [String] = ["public.utf8-plain-text"]) {
        clock = FakeClock()
        host = FakeHost(clock: clock)
        host.clipboard = TypingClipboard(types: types, text: text)
        controller = TypingController(clock: clock)
        controller.host = host
    }
}

@main
struct TypingProbe {
    static var passed = 0
    static var failed = 0

    static func check(_ name: String, _ condition: Bool, _ detail: String = "") {
        if condition {
            passed += 1
            print("PASS: typing-probe \(name)")
        } else {
            failed += 1
            print("FAIL: typing-probe \(name) \(detail)")
        }
    }

    static func near(_ a: Double, _ b: Double) -> Bool {
        abs(a - b) <= 0.000001
    }

    static func plain(_ text: String) -> TypingClipboard {
        TypingClipboard(types: ["public.utf8-plain-text"], text: text)
    }

    static func readyText(_ text: String) -> TypingText? {
        if case .ready(let ready) = TypingText.check(plain(text)) { return ready }
        return nil
    }

    static func normalized(_ text: String) -> String {
        var result = ""
        for scalar in TypingText.normalize(text) {
            result.unicodeScalars.append(scalar)
        }
        return result
    }

    static func main() {
        normalisation()
        checks()
        confirmation()
        table()
        events()
        runs()
        cancellation()
        physicalKeys()
        requests()
        dataFile()
        print("typing-probe: \(passed) passed, \(failed) failed")
        exit(failed == 0 ? 0 : 1)
    }

    static func normalisation() {
        check("normalise CRLF, CR and LF each to one newline",
              normalized("a\r\nb\rc\nd") == "a\nb\nc\nd")
        check("normalise keeps empty lines", normalized("a\r\n\r\nb\r\rc") == "a\n\nb\n\nc")
        check("normalise LF CR is two newlines", normalized("a\n\rb") == "a\n\nb")
        check("normalise a lone CR at the end", normalized("a\r") == "a\n")
        check("normalise stops at the wanted count",
              TypingText.normalize(String(repeating: "x", count: 5000), atMost: 601).count == 601)
        check("normalise takes the newline that belongs to the last return",
              TypingText.normalize("a\r\nb", atMost: 2).count == 2)
    }

    static func checks() {
        check("no plain text is refused",
              TypingText.check(TypingClipboard(types: ["public.png"], text: nil))
                == .refused(.noText))
        check("empty text is refused as no text",
              TypingText.check(plain("")) == .refused(.noText))
        var allFiles = true
        for type in TypingClipboard.fileTypes {
            let copied = TypingClipboard(types: ["public.utf8-plain-text", type], text: "a.txt")
            if TypingText.check(copied) != .refused(.noText) { allFiles = false }
        }
        check("a copied file with its name as text is no text", allFiles)
        check("600 characters are accepted",
              readyText(String(repeating: "x", count: 600))?.characters.count == 600)
        check("601 characters are too long",
              TypingText.check(plain(String(repeating: "x", count: 601))) == .refused(.tooLong))
        check("the limit counts characters after newlines are normalised",
              readyText(String(repeating: "\r\n", count: 600))?.characters.count == 600
              && TypingText.check(plain(String(repeating: "\r\n", count: 601)))
                == .refused(.tooLong))
        check("a character outside the table is refused with its position",
              TypingText.check(plain("a\r\nb\u{e9}")) == .refused(.outsideTable(position: 4)))
        var allRefused = true
        for bad in ["\u{0}", "\u{1b}", "\u{7f}", "\u{a0}", "中", "e\u{301}", "\u{1f600}",
                    "\u{b}", "\u{2028}"] {
            if readyText(bad) != nil { allRefused = false }
        }
        check("control characters, other scripts and other line separators are refused",
              allRefused)
        check("tab, newline and spaces alone are text",
              readyText(" \t\n")?.characters.count == 3)
    }

    static func confirmation() {
        check("one line needs no confirmation", readyText("ls -l\t")?.needsConfirmation == false)
        check("a newline needs confirmation, at the end too",
              readyText("ls\n")?.needsConfirmation == true
              && readyText("a\rb")?.needsConfirmation == true)
        check("lines are counted without an empty last one",
              readyText("ls\n")?.lineCount == 1 && readyText("a\nb")?.lineCount == 2
              && readyText("a\nb\n")?.lineCount == 2 && readyText("a\n\nb")?.lineCount == 3
              && readyText("a")?.lineCount == 1)
        let long = String(repeating: "a", count: 79) + "\n" + "tail"
        check("the preview is the first 80 characters",
              readyText(long)?.preview == String(repeating: "a", count: 79) + "⏎…")
        check("a short preview is the whole text", readyText("a\tb\nc")?.preview == "a⇥b⏎c")
        if let text = readyText("one\ntwo\nthree") {
            let english = TypingWords.confirmation(text, "en")
            let chinese = TypingWords.confirmation(text, "zh")
            check("the sheet says the number of lines and that each is run",
                  english.message.contains("3") && english.detail.contains("Return")
                  && chinese.message.contains("3") && chinese.detail.contains("每一行会像按了回车一样被执行")
                  && english.detail.contains("one⏎two⏎three") && english.confirm != nil)
        } else {
            check("the sheet says the number of lines and that each is run", false)
        }

        let rig = Rig("one\r\ntwo")
        check("text with a newline asks first",
              rig.controller.chooseItem(byShortcut: true) == .asked
              && rig.host.sheet?.confirm != nil && rig.controller.sheetIsUp)
        rig.clock.runAll()
        check("nothing is typed while the sheet is up",
              rig.host.events.isEmpty && rig.host.releases == 1)
        rig.host.answer(false)
        rig.clock.runAll()
        check("declining types and emits nothing",
              rig.host.events.isEmpty && rig.host.emitted.isEmpty && !rig.controller.sheetIsUp
              && !rig.controller.isTyping)
        _ = rig.controller.chooseItem(byShortcut: false)
        rig.host.answer(true)
        check("confirming starts the run", rig.controller.isTyping)
        rig.clock.runAll()
        check("the confirmed text arrives with one newline",
              rig.host.guestText == "one\ntwo" && rig.host.emitted == ["typed:7"])
    }

    static func table() {
        check("the table has 97 characters, each once",
              TypingTable.entries.count == 97
              && Set(TypingTable.entries.map { $0.character }).count == 97)
        var pairs: Set<String> = []
        for entry in TypingTable.entries {
            pairs.insert("\(entry.code)/\(entry.shift)")
        }
        check("no two characters share a key and shift", pairs.count == 97)
    }

    static func events() {
        var plainOK = true
        var shiftedOK = true
        for entry in TypingTable.entries {
            let text = TypingText(characters: [entry.character])
            let made = TypingPace.steps(for: text).map { TypingKeyEvent($0.action) }
            let codes = made.map { $0.code }
            let kinds = made.map { $0.kind }
            let flags = made.map { $0.flags }
            if entry.shift {
                if kinds != [.flagsChanged, .keyDown, .keyUp, .flagsChanged]
                    || codes != [56, entry.code, entry.code, 56]
                    || flags != [0x20102, 0x20102, 0x20102, 0x100]
                    || made[1].text != String(entry.character)
                    || made[1].plain != String(entry.plain)
                    || made[1].plain == made[1].text {
                    shiftedOK = false
                }
            } else {
                if kinds != [.keyDown, .keyUp] || codes != [entry.code, entry.code]
                    || flags != [0, 0] || made[0].text != String(entry.character)
                    || made[0].plain != made[0].text {
                    plainOK = false
                }
            }
        }
        check("every character without shift is a key down and up", plainOK)
        check("every character with shift has shift around its key", shiftedOK)
    }

    static func runs() {
        let all = String(TypingTable.entries.map { $0.character }.filter { $0 != "\n" })
        let rig = Rig(all)
        check("text without a newline starts at once",
              rig.controller.chooseItem(byShortcut: false) == .started
              && rig.host.sheet == nil && rig.clock.active)
        check("held inputs are released before the first key",
              rig.host.releases == 1 && rig.host.events.isEmpty)
        check("the title shows progress from the start",
              rig.host.progress?.contains("0/96") == true)
        let began = rig.clock.now
        rig.clock.runAll()
        check("the whole table arrives as typed", rig.host.guestText == all)
        check("the end emits typed once with the count and restores the title",
              rig.host.emitted == ["typed:96"] && rig.host.progress == nil
              && !rig.controller.isTyping && rig.clock.waiting == 0
              && !rig.clock.active && rig.clock.activeChanges == 2)
        check("nothing is left down",
              rig.host.guestDown.isEmpty && !rig.host.guestShift)

        let expected = TypingPace.steps(for: TypingText(characters: Array(all)))
        var paceOK = rig.host.times.count == expected.count
        var previous = began
        for time in rig.host.times {
            if !near(time - previous, 0.005) { paceOK = false }
            previous = time
        }
        check("each step follows the one before by 5 ms", paceOK)
        let progressLimit = Int((rig.clock.now - began) / 0.1) + 2
        check("progress moves, but at most ten times a second",
              rig.host.progressTexts.count > 5
              && rig.host.progressTexts.count <= progressLimit)

        let late = Rig("aB")
        late.clock.lateness = 0.03
        _ = late.controller.chooseItem(byShortcut: false)
        late.clock.runAll()
        var spaced = true
        for index in 1..<late.host.times.count
        where late.host.times[index] - late.host.times[index - 1] < 0.005 {
            spaced = false
        }
        check("a late main loop stretches the pace and never bunches steps",
              spaced && late.host.guestText == "aB")

        let longest = Rig(String(repeating: "x", count: 600))
        _ = longest.controller.chooseItem(byShortcut: false)
        let start = longest.clock.now
        longest.clock.runAll()
        check("600 plain characters take 6 s of steps",
              near(longest.clock.now - start, 6) && longest.host.emitted == ["typed:600"])
    }

    static func cancellation() {
        // "aB\tc" is ten steps: stop after each number of them, from none.
        let text = "aB\tc"
        let steps = TypingPace.steps(for: TypingText(characters: Array(text)))
        var released = true
        var counted = true
        var silent = true
        var once = true
        for stopAfter in 0..<steps.count {
            let rig = Rig(text)
            _ = rig.controller.chooseItem(byShortcut: false)
            for _ in 0..<stopAfter {
                _ = rig.clock.fireNext()
            }
            let before = rig.clock.now
            let downs = rig.host.events.filter { $0.kind == .keyDown }.count
            let stopped = rig.controller.cancel(.hide)
            if !stopped || !rig.host.guestDown.isEmpty || rig.host.guestShift
                || rig.host.releases != 2 || rig.host.progress != nil
                || rig.clock.now != before || rig.clock.active {
                released = false
            }
            if rig.host.emitted != ["type_cancelled:\(downs)"]
                || rig.host.guestText != String(text.prefix(downs)) {
                counted = false
            }
            let sentEvents = rig.host.events.count
            if rig.clock.waiting != 0 { silent = false }
            rig.clock.runAll()
            if rig.host.events.count != sentEvents { silent = false }
            if rig.controller.cancel(.stop) || rig.host.emitted.count != 1 { once = false }
        }
        check("stopping at each point releases the key, shift and the rest at once", released)
        check("stopping at each point reports the characters sent", counted)
        check("no timer and no key is left after stopping", silent)
        check("stopping twice emits once", once)

        let asked = Rig("a\nb")
        _ = asked.controller.chooseItem(byShortcut: false)
        let done = asked.host.sheetDone
        check("hiding while the sheet is up takes it away and emits nothing",
              !asked.controller.cancel(.hide) && asked.host.dismissals == 1
              && asked.host.emitted.isEmpty && !asked.controller.sheetIsUp)
        done?(true)
        check("an answer after that starts nothing",
              !asked.controller.isTyping && asked.clock.waiting == 0)

        let paused = Rig("abc")
        _ = paused.controller.chooseItem(byShortcut: false)
        _ = paused.clock.fireNext()
        paused.host.typingMachineIsRunning = false
        paused.clock.runAll()
        check("a machine that is no longer running ends the run",
              paused.host.emitted == ["type_cancelled:1"]
              && paused.controller.lastCancelCause == .unavailable)

        let broken = Rig("abc")
        broken.host.deliverable = false
        _ = broken.controller.chooseItem(byShortcut: false)
        broken.clock.runAll()
        check("an event that cannot be made ends the run with none sent",
              broken.host.emitted == ["type_cancelled:0"] && broken.clock.waiting == 0)
    }

    static func physicalKeys() {
        let command: UInt = 0x100108
        let commandShift: UInt = 0x12010A

        let rig = Rig("abcdef")
        _ = rig.controller.chooseItem(byShortcut: true)
        _ = rig.clock.fireNext()
        // The shortcut's own keys come up while the run goes on.
        check("releases of the shortcut's keys stop nothing and stay outside",
              rig.controller.physicalKey(.flagsChanged, code: 55, flags: 0x20102,
                                         isRepeat: false) == .swallow
              && rig.controller.physicalKey(.flagsChanged, code: 56, flags: 0x100,
                                            isRepeat: false) == .swallow
              && rig.controller.physicalKey(.keyUp, code: 9, flags: 0x100,
                                            isRepeat: false) == .swallow
              && rig.controller.physicalKey(.keyDown, code: 9, flags: 0x100,
                                            isRepeat: true) == .swallow
              && rig.controller.isTyping)
        check("a key press stops the run and goes on to the guest",
              rig.controller.physicalKey(.keyDown, code: 0, flags: 0x100,
                                         isRepeat: false) == .passOn
              && !rig.controller.isTyping && rig.host.emitted == ["type_cancelled:1"]
              && rig.controller.lastCancelCause == .key)
        check("its release goes on to the guest too",
              rig.controller.physicalKey(.keyUp, code: 0, flags: 0x100,
                                         isRepeat: false) == .passOn)

        let modifier = Rig("abcdef")
        _ = modifier.controller.chooseItem(byShortcut: false)
        check("a modifier press stops the run",
              modifier.controller.physicalKey(.flagsChanged, code: 55, flags: command,
                                              isRepeat: false) == .passOn
              && !modifier.controller.isTyping)
        _ = modifier.controller.physicalKey(.flagsChanged, code: 56, flags: commandShift,
                                            isRepeat: false)
        check("the rest of that shortcut does not start another run",
              modifier.controller.chooseItem(byShortcut: true) == .ignored
              && !modifier.controller.isTyping)
        check("pressing the shortcut once more does",
              modifier.controller.chooseItem(byShortcut: true) == .started)
        modifier.controller.cancel(.hide)

        let lifted = Rig("abcdef")
        _ = lifted.controller.chooseItem(byShortcut: false)
        _ = lifted.controller.physicalKey(.flagsChanged, code: 55, flags: command,
                                          isRepeat: false)
        _ = lifted.controller.physicalKey(.flagsChanged, code: 55, flags: 0x100,
                                          isRepeat: false)
        check("once the modifiers are up the shortcut starts a run again",
              lifted.controller.chooseItem(byShortcut: true) == .started)
        lifted.controller.cancel(.hide)

        let sheet = Rig("a\nb")
        _ = sheet.controller.chooseItem(byShortcut: true)
        check("keys for the sheet are left alone",
              sheet.controller.physicalKey(.keyDown, code: 36, flags: 0x100,
                                           isRepeat: false) == .leaveAlone
              && sheet.controller.sheetIsUp)

        check("without a run keys pass",
              Rig(nil).controller.physicalKey(.keyDown, code: 0, flags: 0,
                                              isRepeat: true) == .passOn)

        check("modifier presses and releases are told apart, by side too",
              TypingModifiers.isPress(code: 56, flags: 0x20102)
              && !TypingModifiers.isPress(code: 56, flags: 0x100)
              && !TypingModifiers.isPress(code: 56, flags: 0x20104)
              && TypingModifiers.isPress(code: 60, flags: 0x20104)
              && TypingModifiers.isPress(code: 62, flags: 0x42100)
              && !TypingModifiers.isPress(code: 59, flags: 0x42100)
              && TypingModifiers.isPress(code: 58, flags: 0x80120)
              && TypingModifiers.isPress(code: 54, flags: 0x100110)
              && TypingModifiers.isPress(code: 55, flags: 0x100000)
              && TypingModifiers.isPress(code: 57, flags: 0x100))
    }

    static func requests() {
        let rig = Rig("abcdef")
        _ = rig.controller.chooseItem(byShortcut: false)
        _ = rig.clock.fireNext()
        _ = rig.clock.fireNext()
        rig.host.clipboard = plain("zzz")
        check("a second request stops the run and does not start its own",
              rig.controller.chooseItem(byShortcut: true) == .cancelled
              && !rig.controller.isTyping && rig.host.clipboardReads == 1
              && rig.host.emitted == ["type_cancelled:1"]
              && rig.controller.lastCancelCause == .menu)
        rig.clock.runAll()
        check("nothing of the second text is typed", rig.host.guestText == "a")

        let asked = Rig("a\nb")
        _ = asked.controller.chooseItem(byShortcut: false)
        check("a second request under a sheet is ignored",
              asked.controller.chooseItem(byShortcut: false) == .ignored
              && asked.host.clipboardReads == 1)

        var refusals = true
        let cases: [(String?, TypingRefusal)] = [
            (nil, .noText),
            (String(repeating: "x", count: 601), .tooLong),
            ("ab\u{e9}", .outsideTable(position: 3)),
        ]
        for (text, reason) in cases {
            for language in ["zh", "en"] {
                let refused = Rig(text)
                refused.host.typingLanguage = language
                let outcome = refused.controller.chooseItem(byShortcut: true)
                refused.clock.runAll()
                if outcome != .refused(reason) || !refused.host.events.isEmpty
                    || !refused.host.emitted.isEmpty
                    || refused.host.sheet != TypingWords.refusal(reason, language)
                    || refused.host.sheet?.confirm != nil {
                    refusals = false
                }
                refused.host.answer(false)
                if refused.controller.sheetIsUp || refused.controller.isTyping {
                    refusals = false
                }
            }
        }
        check("each refusal sends no key and says why on the window", refusals)

        let paused = Rig("abc")
        paused.host.typingMachineIsRunning = false
        check("a paused machine is not typed into",
              paused.controller.chooseItem(byShortcut: false) == .refused(.machineNotRunning))

        let closed = Rig("abc")
        closed.host.typingWindowIsOpen = false
        check("without a window nothing happens",
              closed.controller.chooseItem(byShortcut: false) == .ignored
              && closed.host.sheet == nil && closed.host.clipboardReads == 0)

        check("the item is worded in both languages",
              TypingWords.menuTitle("zh") == "把剪贴板里的文字敲进去"
              && TypingWords.menuTitle("en").contains("Clipboard"))
    }

    static func rows(_ object: Any) -> [String]? {
        guard let root = object as? [String: Any], root["layout"] as? String == "us",
              let entries = root["entries"] as? [[String: Any]] else { return nil }
        var result: [String] = []
        for entry in entries {
            guard let character = entry["char"] as? String,
                  let code = entry["mac_key_code"] as? Int,
                  let shift = entry["shift"] as? Bool else { return nil }
            result.append("\(character)|\(code)|\(shift)")
        }
        return result
    }

    static func dataFile() {
        let name = "the printed table equals the data file"
        guard CommandLine.arguments.count == 2,
              let data = FileManager.default.contents(atPath: CommandLine.arguments[1]),
              let file = try? JSONSerialization.jsonObject(with: data),
              let wanted = rows(file) else {
            check(name, false, "cannot read the data file given as the only argument")
            return
        }
        guard let printed = try? JSONSerialization.data(withJSONObject: TypingTable.jsonObject()),
              let parsed = try? JSONSerialization.jsonObject(with: printed),
              let own = rows(parsed) else {
            check(name, false, "cannot print the own table")
            return
        }
        check(name, own.count == 97 && own == wanted)
    }
}
