// S36 show path: the on-screen half of the native-window validation.
//
// This executable is built and invoked only by s36.sh's explicit `show`
// subcommand.  It is the only file in these two spike directories that orders
// a window on screen, activates the application, or reads the host clipboard.
// Do not run it without a person at the console.  `--dry-run` builds the
// menu/window objects without starting a VM or ordering a window in.
//
//   s36.sh show desktop [--regular] [--log <dir>]
//   s36.sh show distro  [--regular] [--log <dir>]
//   s36.sh show desktop --dry-run

import AppKit
import CoreGraphics
import Foundation
import IOSurface
import Virtualization

struct ShowOptions {
    var kind = "desktop"
    var regular = false
    var dryRun = false
    var logDir: URL?
    var workDir: URL?
    var imageDir: URL?
    var controlDir: URL?
    var sshKey: URL?
}

func parseShowOptions() -> ShowOptions {
    var o = ShowOptions()
    let a = Array(CommandLine.arguments.dropFirst())
    var i = 0
    while i < a.count {
        let arg = a[i]
        switch arg {
        case "--kind":
            i += 1
            o.kind = i < a.count ? a[i] : ""
        case "--regular":
            o.regular = true
        case "--dry-run":
            o.dryRun = true
        case "--log":
            i += 1
            if i < a.count { o.logDir = URL(fileURLWithPath: a[i]) }
        case "--work-dir":
            i += 1
            if i < a.count { o.workDir = URL(fileURLWithPath: a[i]) }
        case "--image-dir":
            i += 1
            if i < a.count { o.imageDir = URL(fileURLWithPath: a[i]) }
        case "--control-dir":
            i += 1
            if i < a.count { o.controlDir = URL(fileURLWithPath: a[i]) }
        case "--ssh-key":
            i += 1
            if i < a.count { o.sshKey = URL(fileURLWithPath: a[i]) }
        default:
            fputs("s36 show: unknown argument \(arg)\n", stderr)
            exit(2)
        }
        i += 1
    }
    if o.kind != "desktop" && o.kind != "distro" {
        fputs("s36 show: image must be desktop or distro\n", stderr)
        exit(2)
    }
    if o.logDir == nil {
        o.logDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("s36-show-log-\(getpid())")
    }
    return o
}

func showNowNs() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
func showMs(_ ns: UInt64) -> Double { Double(ns) / 1_000_000.0 }
func showIso(_ date: Date = Date()) -> String {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.string(from: date)
}

final class JSONLineFile {
    let url: URL
    let handle: FileHandle
    init(_ url: URL) throws {
        self.url = url
        FileManager.default.createFile(atPath: url.path, contents: nil)
        self.handle = try FileHandle(forWritingTo: url)
    }
    func write(_ object: [String: Any]) {
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object,
                                                      options: [.sortedKeys, .withoutEscapingSlashes]) else { return }
        handle.write(data)
        handle.write(Data([0x0a]))
    }
    func close() { try? handle.close() }
}

final class ShowRootView: NSView {
    override var isFlipped: Bool { true }
}

final class ShowController: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let o: ShowOptions
    let baseTitle: String
    var vm: VZVirtualMachine?
    var view: VZVirtualMachineView!
    var window: NSWindow!
    var placeholder: NSWindow!
    var container: ShowRootView!
    var bar: NSView!
    var barLabel: NSTextField!
    var fullScreenItem: NSMenuItem?
    var mainMenu: NSMenu!
    var isFullScreen = false
    var isWindowVisible = false
    var isHiding = false
    var pendingHideReason: String?

    var isShuttingDown = false
    var terminationRequested = false
    var terminateReplyPending = false
    var shutdownFinished = false
    var signalSources: [DispatchSourceSignal] = []

    var eventLog: JSONLineFile?
    var surfaceLog: JSONLineFile?
    var timedLog: JSONLineFile?
    var eventSeq = 0
    var serialLogURL: URL!
    var serialLogHandle: FileHandle!
    var serialIn: FileHandle!
    let serialWriteQueue = DispatchQueue(label: "s36-show-serial-write")
    var commandIndex = 0
    var sshIP = ""

    var surfaceTimer: Timer?
    var lastSurfaceIdentity = ""
    var surfaceChanges = 0
    var surfaceWidth = 0
    var surfaceHeight = 0
    var surfaceID: UInt32 = 0
    var surfaceSeed: UInt32 = 0
    var lastSurfaceLog = Date()

    var typingActive = false
    var typingGeneration = 0
    var typingSteps: [KeyStep] = []
    var typingStepIndex = 0
    var typingTotal = 0
    var typingSentChars = 0
    var typingStartNs: UInt64 = 0
    var typingOrigin = ""
    var keyMonitor: Any?

    var timedRunning = false
    var timedGeneration = 0
    var timedCount = 0
    var timedStartedNs: UInt64 = 0

    init(_ options: ShowOptions) {
        o = options
        baseTitle = "s36 show \(options.kind) — guest screen; input goes to the guest"
        super.init()
    }

    var readerDir: URL {
        if o.kind == "desktop" {
            return o.controlDir!.appendingPathComponent("out")
        }
        return o.workDir!.appendingPathComponent("share/out")
    }

    func after(_ seconds: Double, _ then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { then() }
    }

    // ---- logs -------------------------------------------------------------

    func prepareLogs() throws {
        let dir = o.logDir!
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        eventLog = try JSONLineFile(dir.appendingPathComponent("window-events.jsonl"))
        surfaceLog = try JSONLineFile(dir.appendingPathComponent("surface.jsonl"))
        timedLog = try JSONLineFile(dir.appendingPathComponent("timed-keys.jsonl"))
    }

    func event(_ kind: String, _ fields: [String: Any] = [:]) {
        guard let eventLog else { return }
        var d = fields
        d["seq"] = eventSeq
        eventSeq += 1
        d["kind"] = kind
        d["time"] = showIso()
        d["unix_ms"] = Int(Date().timeIntervalSince1970 * 1000.0)
        eventLog.write(d)
    }

    func announcePaths() {
        let lines = [
            "s36 show log directory: \(o.logDir!.path)",
            "s36 show guest input bytes: \(o.logDir!.appendingPathComponent("guest-input.raw").path)",
            "s36 show guest input timestamps: \(o.logDir!.appendingPathComponent("guest-input-arrivals.jsonl").path)",
        ]
        FileHandle.standardOutput.write(Data((lines.joined(separator: "\n") + "\n").utf8))
    }

    func writeMeta() {
        let d: [String: Any] = [
            "kind": o.kind, "title": baseTitle, "regular": o.regular,
            "base_width": showBaseWidth, "base_height": showBaseHeight,
            "minimum_content_width": showMinimumContentWidth,
            "minimum_content_height": showMinimumContentHeight,
            "bar_height": showBarHeight, "started_at": showIso(),
        ]
        if let data = try? JSONSerialization.data(withJSONObject: d,
                                                  options: [.prettyPrinted, .sortedKeys]) {
            try? data.write(to: o.logDir!.appendingPathComponent("show-meta.json"))
        }
    }

    func copyGuestFilesToLog() {
        let pairs = [("show-input.raw", "guest-input.raw"),
                     ("show-arrivals.jsonl", "guest-input-arrivals.jsonl"),
                     ("show-reader.meta.json", "guest-input-meta.json"),
                     ("show-reader.done", "guest-input-done.json"),
                     ("show-reader.ready", "guest-input-ready.json"),
                     ("show-reader.stderr", "guest-input-stderr.txt"),
                     ("show-reader.stdout", "guest-input-stdout.txt")]
        for (src, dst) in pairs {
            let s = readerDir.appendingPathComponent(src)
            let d = o.logDir!.appendingPathComponent(dst)
            if FileManager.default.fileExists(atPath: s.path) {
                try? FileManager.default.removeItem(at: d)
                try? FileManager.default.copyItem(at: s, to: d)
            }
        }
    }

    func guestInputReady() {
        copyGuestFilesToLog()
        event("guest_input_ready", ["path": o.logDir!.appendingPathComponent("guest-input.raw").path])
    }

    // ---- menu and window objects -----------------------------------------

    func createMenuObjects() {
        let main = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu(title: "s36 show")
        appItem.title = "s36 show"
        appItem.submenu = appMenu
        let quit = NSMenuItem(title: "Quit s36 show", action: #selector(quitItem(_:)),
                              keyEquivalent: "q")
        quit.keyEquivalentModifierMask = [.command]
        quit.target = self
        appMenu.addItem(quit)
        main.addItem(appItem)

        let editItem = NSMenuItem()
        editItem.title = "Edit"
        let edit = NSMenu(title: "Edit")
        editItem.submenu = edit
        let typeClip = NSMenuItem(title: "Type the clipboard's text into the guest",
                                  action: #selector(typeClipboardItem(_:)), keyEquivalent: "v")
        typeClip.keyEquivalentModifierMask = [.command, .shift]
        typeClip.target = self
        edit.addItem(typeClip)
        main.addItem(editItem)

        let viewItem = NSMenuItem()
        viewItem.title = "View"
        let viewMenu = NSMenu(title: "View")
        viewItem.submenu = viewMenu
        let fs = NSMenuItem(title: "Enter Full Screen", action: #selector(toggleFullScreenItem(_:)),
                            keyEquivalent: "f")
        fs.keyEquivalentModifierMask = [.command, .control]
        fs.target = self
        viewMenu.addItem(fs)
        fullScreenItem = fs
        viewMenu.addItem(NSMenuItem.separator())
        let hide = NSMenuItem(title: "Hide the window", action: #selector(hideWindowItem(_:)),
                              keyEquivalent: "")
        hide.target = self
        viewMenu.addItem(hide)
        let show = NSMenuItem(title: "Show the window", action: #selector(showWindowItem(_:)),
                              keyEquivalent: "")
        show.target = self
        viewMenu.addItem(show)
        viewMenu.addItem(NSMenuItem.separator())
        let timed = NSMenuItem(title: "Send 30 timed keys",
                               action: #selector(sendTimedKeysItem(_:)), keyEquivalent: "")
        timed.target = self
        viewMenu.addItem(timed)
        main.addItem(viewItem)
        mainMenu = main
        NSApp.mainMenu = main
    }

    func createWindowObjects() {
        container = ShowRootView(frame: NSRect(x: 0, y: 0, width: showBaseWidth,
                                              height: showBaseHeight))
        container.wantsLayer = true
        container.layer?.backgroundColor = NSColor.black.cgColor
        view = VZVirtualMachineView(frame: NSRect(x: 0, y: 0, width: showBaseWidth,
                                                 height: showBaseHeight))
        view.wantsLayer = true
        view.capturesSystemKeys = false
        view.automaticallyReconfiguresDisplay = false
        bar = NSView(frame: NSRect(x: 0, y: 0, width: showBaseWidth, height: showBarHeight))
        bar.wantsLayer = true
        bar.layer?.backgroundColor = NSColor(calibratedWhite: 0.12, alpha: 1).cgColor
        bar.isHidden = true
        barLabel = NSTextField(labelWithString: baseTitle)
        barLabel.textColor = .white
        barLabel.font = NSFont.systemFont(ofSize: 13)
        barLabel.lineBreakMode = .byTruncatingTail
        barLabel.frame = NSRect(x: 10, y: 3, width: showBaseWidth - 20, height: 16)
        bar.addSubview(barLabel)
        container.addSubview(view)
        container.addSubview(bar)

        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: showBaseWidth,
                                             height: showBaseHeight),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = baseTitle
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.contentView = container
        window.contentMinSize = NSSize(width: showMinimumContentWidth,
                                       height: showMinimumContentHeight)
        window.collectionBehavior.insert(.fullScreenPrimary)
        window.center()
        window.orderOut(nil)

        placeholder = NSWindow(contentRect: NSRect(x: -30000, y: -30000,
                                                   width: showBaseWidth, height: showBaseHeight),
                               styleMask: [.borderless], backing: .buffered, defer: false)
        placeholder.isReleasedWhenClosed = false
        placeholder.contentView = view
        placeholder.orderOut(nil)
        isWindowVisible = false
        layoutView()
    }

    func layoutView() {
        guard container != nil, view != nil else { return }
        let b = container.bounds
        let g = showGeometry(contentWidth: Double(b.width), contentHeight: Double(b.height),
                             fullscreen: isFullScreen,
                             baseWidth: showBaseWidth, baseHeight: showBaseHeight)
        bar.isHidden = !isFullScreen
        if isFullScreen {
            bar.frame = NSRect(x: 0, y: 0, width: b.width, height: CGFloat(showBarHeight))
            barLabel.frame = NSRect(x: 10, y: 3, width: max(0, b.width - 20), height: 16)
        } else {
            bar.frame = .zero
        }
        view.frame = NSRect(x: CGFloat(g.x), y: CGFloat(g.y),
                            width: CGFloat(g.width), height: CGFloat(g.height))
    }

    func setWindowTitle(_ title: String) {
        window?.title = title
        barLabel?.stringValue = title
    }

    // ---- dry-run ----------------------------------------------------------

    func runDryRun() {
        createMenuObjects()
        createWindowObjects()
        let names = ["s36 show", "Edit", "View"]
        let sub = mainMenu.items.compactMap { $0.submenu?.items.map { $0.title } }
        print("s36 show dry-run ok")
        print("title=\(baseTitle)")
        print("styleMask=titled,closable,miniaturizable,resizable")
        print("content=\(Int(showBaseWidth))x\(Int(showBaseHeight))")
        print("contentMinSize=\(Int(showMinimumContentWidth))x\(Int(showMinimumContentHeight))")
        let menuNames = names.joined(separator: ",")
        print("menus=\(menuNames)")
        for (i, row) in sub.enumerated() {
            let joined = row.joined(separator: " | ")
            print("menu[\(i)]=\(joined)")
        }
        print("geometry.windowed=\(showGeometry(contentWidth: showBaseWidth, contentHeight: showBaseHeight, fullscreen: false).scale)")
        print("geometry.fullscreen1512x982=\(showGeometry(contentWidth: 1512, contentHeight: 982, fullscreen: true).scale)")
        print("dry-run: no VM started, no window ordered in, no activation")
    }

    // ---- window show / hide / fullscreen ---------------------------------

    func presentWindow(reason: String) {
        if isHiding { return }
        if !isWindowVisible {
            placeholder.contentView = nil
            if view.superview !== container {
                view.removeFromSuperview()
                container.addSubview(view, positioned: .below, relativeTo: bar)
            }
            layoutView()
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(view)
            isWindowVisible = true
            event("show", ["reason": reason, "content_width": Double(window.contentView!.bounds.width),
                           "content_height": Double(window.contentView!.bounds.height)])
        } else {
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(view)
        }
    }

    @discardableResult
    func cancelTyping(reason: String) -> Bool {
        guard typingActive else { return false }
        let sent = typingSentChars
        typingActive = false
        typingGeneration += 1
        setWindowTitle(baseTitle)
        event("typing_cancelled", ["chars": sent, "reason": reason])
        releaseAllInputs(reason: "cancelTyping")
        return true
    }

    func beginHide(reason: String) {
        if isShuttingDown || isHiding || !isWindowVisible { return }
        isHiding = true
        pendingHideReason = reason
        _ = cancelTyping(reason: "hide")
        releaseAllInputs(reason: "hide")
        abortTimedKeys(reason: "hide")
        event("hide_started", ["reason": reason])
        if isFullScreen {
            window.toggleFullScreen(nil)
            return
        }
        finishHide(reason: reason)
    }

    func finishHide(reason: String) {
        guard isHiding else { return }
        view.removeFromSuperview()
        placeholder.contentView = view
        view.frame = NSRect(x: 0, y: 0, width: showBaseWidth, height: showBaseHeight)
        placeholder.orderOut(nil)
        window.orderOut(nil)
        isWindowVisible = false
        isHiding = false
        pendingHideReason = nil
        setWindowTitle(baseTitle)
        event("hide", ["reason": reason])
    }

    // ---- window delegate ------------------------------------------------

    func windowDidBecomeKey(_ notification: Notification) { event("became_key") }
    func windowDidResignKey(_ notification: Notification) { event("resigned_key") }

    func windowDidResize(_ notification: Notification) {
        guard window != nil, window.contentView != nil else { return }
        let size = window.contentView!.bounds.size
        event("content_size_changed", ["width": Double(size.width),
                                       "height": Double(size.height),
                                       "fullscreen": isFullScreen])
        layoutView()
    }

    func windowDidMove(_ notification: Notification) {
        guard window != nil else { return }
        let f = window.frame
        event("window_moved", ["x": Double(f.origin.x), "y": Double(f.origin.y),
                               "width": Double(f.width), "height": Double(f.height)])
    }

    func windowDidMiniaturize(_ notification: Notification) { event("miniaturized") }
    func windowDidDeminiaturize(_ notification: Notification) { event("deminiaturized") }

    func windowDidEnterFullScreen(_ notification: Notification) {
        isFullScreen = true
        fullScreenItem?.title = "Exit Full Screen"
        layoutView()
        event("fullscreen_entered",
              ["content_width": Double(window.contentView!.bounds.width),
               "content_height": Double(window.contentView!.bounds.height)])
    }

    func windowDidExitFullScreen(_ notification: Notification) {
        isFullScreen = false
        fullScreenItem?.title = "Enter Full Screen"
        layoutView()
        event("fullscreen_exited")
        if isHiding {
            finishHide(reason: pendingHideReason ?? "hide")
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if isShuttingDown { return true }
        event("close_button")
        beginHide(reason: "closeButton")
        return false
    }

    // ---- menu actions -----------------------------------------------------

    func menuClicked(_ title: String) { event("menu_item_clicked", ["item": title]) }

    @objc func quitItem(_ sender: Any?) {
        menuClicked("Quit s36 show")
        NSApp.terminate(nil)
    }

    @objc func toggleFullScreenItem(_ sender: Any?) {
        let title = fullScreenItem?.title ?? "Enter Full Screen"
        menuClicked(title)
        guard isWindowVisible, !isHiding else { return }
        window.toggleFullScreen(nil)
    }

    @objc func hideWindowItem(_ sender: Any?) {
        menuClicked("Hide the window")
        beginHide(reason: "menu-hide")
    }

    @objc func showWindowItem(_ sender: Any?) {
        menuClicked("Show the window")
        if !isWindowVisible { presentWindow(reason: "menu-show") }
    }

    @objc func sendTimedKeysItem(_ sender: Any?) {
        menuClicked("Send 30 timed keys")
        startTimedKeys()
    }

    @objc func typeClipboardItem(_ sender: Any?) {
        menuClicked("Type the clipboard's text into the guest")
        if typingActive {
            _ = cancelTyping(reason: "menu_second_click")
            return
        }
        beginTypeFromClipboard()
    }

    // ---- clipboard text ---------------------------------------------------

    func normalizeClipboard(_ text: String) -> String {
        return text.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
    }

    func showMessage(_ message: String, informative: String = "") {
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = informative
        alert.addButton(withTitle: "OK")
        if window != nil, window.isVisible {
            alert.beginSheetModal(for: window, completionHandler: nil)
        } else {
            alert.runModal()
        }
    }

    func beginTypeFromClipboard() {
        guard !isShuttingDown else { return }
        let pb = NSPasteboard.general
        guard pb.availableType(from: [.string]) != nil,
              let raw = pb.string(forType: .string), !raw.isEmpty else {
            event("typing_refused", ["reason": "no_text_on_clipboard"])
            showMessage("No text on the clipboard")
            return
        }
        let text = normalizeClipboard(raw)
        let chars = Array(text)
        if chars.count > 1024 {
            event("typing_refused", ["reason": "too_long", "chars": chars.count])
            showMessage("The text is too long.",
                        informative: "It has \(chars.count) characters after normalizing newlines; the limit is 1024.")
            return
        }
        let allowed = Set(charTableText)
        if let bad = chars.firstIndex(where: { !allowed.contains($0) }) {
            event("typing_refused", ["reason": "outside_table", "position_1based": bad + 1])
            showMessage("The text contains a character outside the table.",
                        informative: "First one is at character \(bad + 1). Nothing was sent.")
            return
        }
        let lineCount = chars.filter { $0 == "\n" }.count + 1
        if text.contains("\n") {
            let preview = String(text.prefix(80))
            let alert = NSAlert()
            alert.messageText = "The text has \(lineCount) lines."
            alert.informativeText = "\(preview)\n\neach line will be run as if you pressed Return"
            alert.addButton(withTitle: "Type")
            alert.addButton(withTitle: "Cancel")
            event("typing_confirmed_needed", ["line_count": lineCount, "chars": chars.count])
            alert.beginSheetModal(for: window) { [weak self] response in
                guard let self else { return }
                if response == .alertFirstButtonReturn {
                    if self.isWindowVisible && !self.isHiding && !self.isShuttingDown {
                        self.startTyping(text, origin: "clipboard-confirm")
                    } else {
                        self.event("typing_cancelled", ["chars": 0, "reason": "window_unavailable"])
                    }
                } else {
                    self.event("typing_cancelled", ["chars": 0, "reason": "confirmCancel"])
                }
            }
        } else {
            startTyping(text, origin: "clipboard")
        }
    }

    // ---- typing at 2 + 2 ms on the main loop -----------------------------

    func startTyping(_ text: String, origin: String) {
        if isShuttingDown || isHiding || !isWindowVisible || typingActive { return }
        let steps = stepsFor(text, hold: 0.002, gap: 0.002)
        guard !steps.isEmpty else { return }
        typingGeneration += 1
        let gen = typingGeneration
        typingSteps = steps
        typingStepIndex = 0
        typingTotal = text.count
        typingSentChars = 0
        typingOrigin = origin
        typingStartNs = showNowNs()
        typingActive = true
        event("typing_started", ["chars": typingTotal, "origin": origin])
        setWindowTitle("\(baseTitle) — typing \(typingSentChars)/\(typingTotal)")
        scheduleTypingStep(gen, after: steps[0].delay)
    }

    func scheduleTypingStep(_ gen: Int, after delay: Double) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, self.typingActive, self.typingGeneration == gen else { return }
            self.performTypingStep(gen)
        }
    }

    func performTypingStep(_ gen: Int) {
        guard typingActive, typingGeneration == gen, typingStepIndex < typingSteps.count else { return }
        let step = typingSteps[typingStepIndex]
        sendKeyStep(step, to: view, windowNumber: view.window?.windowNumber ?? window.windowNumber)
        typingStepIndex += 1
        let lastForChar = typingStepIndex >= typingSteps.count
            || typingSteps[typingStepIndex].charIndex != step.charIndex
        if lastForChar, step.charIndex + 1 > typingSentChars {
            typingSentChars = step.charIndex + 1
            setWindowTitle("\(baseTitle) — typing \(typingSentChars)/\(typingTotal)")
        }
        if typingStepIndex >= typingSteps.count {
            typingActive = false
            typingGeneration += 1
            setWindowTitle(baseTitle)
            event("typing_finished", ["chars": typingTotal,
                                      "duration_ms": showMs(showNowNs() - typingStartNs)])
            return
        }
        scheduleTypingStep(gen, after: typingSteps[typingStepIndex].delay)
    }

    // ---- release all input state ------------------------------------------

    func allModifierKeys() -> [Modifier] {
        return [shiftKey, Modifier(code: 60, flag: .shift, rawDown: 0x20102, cg: .maskShift),
                controlKey, Modifier(code: 62, flag: .control, rawDown: 0x40101, cg: .maskControl),
                optionKey, Modifier(code: 61, flag: .option, rawDown: 0x80120, cg: .maskAlternate),
                commandKey, Modifier(code: 54, flag: .command, rawDown: 0x100108, cg: .maskCommand)]
    }

    func releaseAllInputs(reason: String) {
        guard view != nil else { return }
        let wn = view.window?.windowNumber ?? window.windowNumber
        for m in allModifierKeys() { sendModifierEvent(m, down: false, to: view, windowNumber: wn) }
        let p = NSPoint(x: view.bounds.midX, y: view.bounds.midY)
        let now = ProcessInfo.processInfo.systemUptime
        let types: [(NSEvent.EventType, (NSEvent?) -> Void)] = [
            (.leftMouseUp, { self.view.mouseUp(with: $0!) }),
            (.rightMouseUp, { self.view.rightMouseUp(with: $0!) }),
            (.otherMouseUp, { self.view.otherMouseUp(with: $0!) }),
        ]
        for (type, send) in types {
            if let e = NSEvent.mouseEvent(with: type, location: p, modifierFlags: [],
                                          timestamp: now, windowNumber: wn, context: nil,
                                          eventNumber: 0, clickCount: 0, pressure: 0) {
                send(e)
            }
        }
        event("released_all_input", ["reason": reason])
    }

    // ---- send 30 timed keys ----------------------------------------------

    func startTimedKeys() {
        guard !isShuttingDown, isWindowVisible else { return }
        if typingActive { _ = cancelTyping(reason: "send_timed_keys") }
        setWindowTitle(baseTitle)
        timedGeneration += 1
        let gen = timedGeneration
        timedRunning = true
        timedCount = 0
        timedStartedNs = showNowNs()
        event("timed_keys_started", ["count": 30, "interval_ms": 1000, "key": "x"])
        after(1.0) { [weak self] in self?.sendTimedKey(0, gen) }
    }

    func abortTimedKeys(reason: String) {
        if timedRunning {
            timedRunning = false
            timedGeneration += 1
            setWindowTitle(baseTitle)
            event("timed_keys_cancelled", ["reason": reason, "sent": timedCount])
        }
    }

    func sendTimedKey(_ index: Int, _ gen: Int) {
        guard timedRunning, timedGeneration == gen, !isShuttingDown else { return }
        guard isWindowVisible else { abortTimedKeys(reason: "window_hidden"); return }
        let n = index + 1
        let down = Date()
        timedCount = n
        let rec: [String: Any] = ["n": n, "key": "x", "time": showIso(down),
                                  "unix_ms": Int(down.timeIntervalSince1970 * 1000.0)]
        timedLog?.write(rec)
        event("timed_key_sent", rec)
        guard let k = keyFor("x") else { return }
        let wn = view.window?.windowNumber ?? window.windowNumber
        setWindowTitle("timed key \(n) sent")
        sendKeyEventFor(k, down: true, held: nil, to: view, windowNumber: wn)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.002) { [weak self] in
            guard let self else { return }
            let wn2 = self.view.window?.windowNumber ?? self.window.windowNumber
            sendKeyEventFor(k, down: false, held: nil, to: self.view, windowNumber: wn2)
        }
        if n >= 30 {
            timedRunning = false
            timedGeneration += 1
            let restoreGen = timedGeneration
            event("timed_keys_finished", ["count": n,
                                           "duration_ms": showMs(showNowNs() - timedStartedNs)])
            after(1.0) { [weak self] in
                guard let self, self.timedGeneration == restoreGen, !self.typingActive else { return }
                self.setWindowTitle(self.baseTitle)
            }
        } else {
            after(1.0) { [weak self] in self?.sendTimedKey(index + 1, gen) }
        }
    }

    // ---- surface sampler --------------------------------------------------

    func surface() -> IOSurface? {
        func find(_ layer: CALayer?, _ depth: Int) -> IOSurface? {
            guard let layer, depth < 5 else { return nil }
            if let s = layer.contents as? IOSurface { return s }
            for sub in layer.sublayers ?? [] {
                if let s = find(sub, depth + 1) { return s }
            }
            return nil
        }
        return find(view.layer, 0)
    }

    func startSurfaceSampler() {
        lastSurfaceLog = Date()
        let timer = Timer(timeInterval: 0.01, repeats: true) { [weak self] _ in
            self?.sampleSurface()
        }
        RunLoop.main.add(timer, forMode: .common)
        surfaceTimer = timer
    }

    func sampleSurface() {
        if let s = surface() {
            let id = IOSurfaceGetID(s)
            let seed = s.seed
            let key = "\(id):\(seed):\(s.width):\(s.height)"
            if key != lastSurfaceIdentity {
                lastSurfaceIdentity = key
                surfaceChanges += 1
            }
            surfaceID = id
            surfaceSeed = seed
            surfaceWidth = s.width
            surfaceHeight = s.height
        }
        let now = Date()
        if now.timeIntervalSince(lastSurfaceLog) >= 1.0 {
            surfaceLog?.write(["time": showIso(now),
                               "unix_ms": Int(now.timeIntervalSince1970 * 1000.0),
                               "changes": surfaceChanges,
                               "width": surfaceWidth, "height": surfaceHeight,
                               "surface_id": Int(surfaceID), "seed": Int(surfaceSeed),
                               "visible": isWindowVisible, "fullscreen": isFullScreen])
            surfaceChanges = 0
            lastSurfaceLog = now
            copyGuestFilesToLog()
        }
    }

    // ---- VM setup and boot -----------------------------------------------

    func applicationDidFinishLaunching(_ notification: Notification) {
        if o.dryRun { runDryRun(); exit(0) }
        do {
            try prepareLogs()
            writeMeta()
            createMenuObjects()
            createWindowObjects()
            announcePaths()
            installSignalHandlers()
            installKeyMonitor()
            startSurfaceSampler()
            try startVirtualMachine()
        } catch {
            fputs("s36 show: start failed: \(error)\n", stderr)
            event("error", ["message": String(describing: error)])
            shutdownAfterFailure()
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if shutdownFinished { return .terminateNow }
        if terminateReplyPending { return .terminateCancel }
        terminateReplyPending = true
        DispatchQueue.main.async { self.beginShutdown(reason: "applicationShouldTerminate") }
        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        // Logging is closed in finishShutdown; nothing to do here.
    }

    func installSignalHandlers() {
        for sig in [SIGINT, SIGTERM] {
            signal(sig, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            source.setEventHandler { [weak self] in
                self?.event("signal", ["signal": sig])
                NSApp.terminate(nil)
            }
            source.resume()
            signalSources.append(source)
        }
    }

    func installKeyMonitor() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] e in
            guard let self, self.typingActive else { return e }
            if e.type == .keyDown,
               e.modifierFlags.contains(.command),
               e.modifierFlags.contains(.shift),
               e.charactersIgnoringModifiers?.lowercased() == "v" {
                // Let the Edit menu's key equivalent cancel the active typing
                // in typeClipboardItem; do not cancel it twice here.
                return e
            }
            _ = self.cancelTyping(reason: "physical_key")
            return e
        }
    }

    func startVirtualMachine() throws {
        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = 2
        config.memorySize = 2048 * 1024 * 1024
        if o.kind == "distro" {
            let store = try VZEFIVariableStore(
                creatingVariableStoreAt: o.workDir!.appendingPathComponent("efi-vars"),
                options: [.allowOverwrite])
            let boot = VZEFIBootLoader()
            boot.variableStore = store
            config.bootLoader = boot
        } else {
            let boot = VZLinuxBootLoader(kernelURL: o.imageDir!.appendingPathComponent("vmlinuz"))
            boot.initialRamdiskURL = o.imageDir!.appendingPathComponent("initrd.img")
            boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target sysemble.mode=env sysemble.norepo=1 sysemble.display=1"
            config.bootLoader = boot
        }
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: o.workDir!.appendingPathComponent("disk.img"), readOnly: false)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]

        let serialLog = o.logDir!.appendingPathComponent("serial.log")
        try? FileManager.default.removeItem(at: serialLog)
        FileManager.default.createFile(atPath: serialLog.path, contents: nil)
        serialLogURL = serialLog
        serialLogHandle = try FileHandle(forWritingTo: serialLog)
        let pipe = Pipe()
        serialIn = pipe.fileHandleForWriting
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading,
            fileHandleForWriting: serialLogHandle)
        config.serialPorts = [serial]

        var shares: [VZDirectorySharingDeviceConfiguration] = []
        let shareRoot = o.workDir!.appendingPathComponent("share")
        try FileManager.default.createDirectory(at: shareRoot, withIntermediateDirectories: true)
        let shareDevice = VZVirtioFileSystemDeviceConfiguration(tag: "s36show")
        shareDevice.share = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: shareRoot, readOnly: false))
        shares.append(shareDevice)
        if let control = o.controlDir {
            let d = VZVirtioFileSystemDeviceConfiguration(tag: "sysemble-control")
            d.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: control, readOnly: false))
            shares.append(d)
        }
        config.directorySharingDevices = shares

        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: 1024,
                                                                 heightInPixels: 768)]
        config.graphicsDevices = [graphics]
        config.keyboards = [VZUSBKeyboardConfiguration()]
        config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        if o.kind == "desktop" {
            let card = VZVirtioNetworkDeviceConfiguration()
            card.attachment = VZNATNetworkDeviceAttachment()
            config.networkDevices = [card]
        }
        try config.validate()
        vm = VZVirtualMachine(configuration: config)
        view.virtualMachine = vm
        presentWindow(reason: "startup")
        vm!.start { [weak self] outcome in
            guard let self else { return }
            switch outcome {
            case .failure(let error):
                self.event("vm_start_failed", ["message": String(describing: error)])
                self.shutdownAfterFailure()
            case .success:
                self.event("vm_started")
                if self.o.kind == "desktop" { self.bootDesktopFlow() }
                else { self.bootDistroFlow() }
            }
        }
    }

    func failBoot(_ message: String) {
        fputs("s36 show: \(message)\n", stderr)
        event("boot_failed", ["message": message])
        showMessage("s36 show could not prepare the guest.", informative: message)
    }

    func waitForFile(_ url: URL, timeout: Double, _ then: @escaping (Bool) -> Void) {
        let deadline = Date().addingTimeInterval(timeout)
        func poll() {
            if FileManager.default.fileExists(atPath: url.path) { then(true); return }
            if Date() > deadline { then(false); return }
            self.after(0.1) { poll() }
        }
        poll()
    }

    // ---- desktop boot -----------------------------------------------------

    func bootDesktopFlow() {
        guard let control = o.controlDir else { failBoot("no control dir"); return }
        let ready = control.appendingPathComponent("ready")
        waitForFile(ready, timeout: 180) { ok in
            guard ok else { self.failBoot("desktop bootstrap did not become ready"); return }
            self.sshIP = (try? String(contentsOf: control.appendingPathComponent("ip.txt")))?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            self.waitDesktopReady()
        }
    }

    func ssh(_ command: String) -> String {
        guard let key = o.sshKey, !sshIP.isEmpty else { return "" }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/ssh")
        p.arguments = ["-i", key.path, "-o", "StrictHostKeyChecking=no",
                       "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
                       "-o", "ConnectTimeout=5", "-o", "BatchMode=yes",
                       "dev@\(sshIP)", command]
        let out = Pipe()
        let err = Pipe()
        p.standardOutput = out
        p.standardError = err
        do { try p.run() } catch { return "" }
        p.waitUntilExit()
        return String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            + String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    }

    func waitDesktopReady() {
        let deadline = Date().addingTimeInterval(120)
        func poll() {
            let up = self.ssh("echo active=$(systemctl is-active sysemble-desktop.service 2>&1); "
                + "echo xorg=$(pgrep -c -x Xorg); echo session=$(pgrep -c -x xfce4-session); "
                + "echo terminal=$(pgrep -c -x xfce4-terminal)")
            if up.contains("active=active") && !up.contains("xorg=0") && !up.contains("session=0") {
                self.event("desktop_ready")
                self.after(2.0) { self.startDesktopReader() }
                return
            }
            if Date() > deadline {
                self.event("desktop_ready_timeout", ["probe": up])
                self.failBoot("desktop session did not become active")
                return
            }
            self.after(1.0) { poll() }
        }
        poll()
    }

    func startDesktopReader() {
        guard let c = o.controlDir else { return }
        let out = c.appendingPathComponent("out")
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        for n in ["show-reader.ready", "show-reader.stop", "show-reader.done",
                  "show-reader.meta.json", "show-input.raw", "show-arrivals.jsonl",
                  "show-reader.stderr", "show-reader.stdout"] {
            try? FileManager.default.removeItem(at: out.appendingPathComponent(n))
        }
        let script = c.appendingPathComponent("start-reader.sh")
        let text = "#!/bin/sh\nexec /usr/bin/python3 /run/sysemble/rawio.py "
            + "--out /run/sysemble/out/show-input.raw "
            + "--arrivals /run/sysemble/out/show-arrivals.jsonl "
            + "--ready /run/sysemble/out/show-reader.ready "
            + "--stop-file /run/sysemble/out/show-reader.stop "
            + "--done /run/sysemble/out/show-reader.done "
            + "--meta /run/sysemble/out/show-reader.meta.json "
            + ">/run/sysemble/out/show-reader.stdout 2>/run/sysemble/out/show-reader.stderr\n"
        try? text.write(to: script, atomically: true, encoding: .utf8)
        try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        try? FileManager.default.setAttributes([.posixPermissions: 0o644],
                                                ofItemAtPath: c.appendingPathComponent("rawio.py").path)
        let command = "pkill -x xfce4-terminal 2>/dev/null || true; sleep 0.5; "
            + "DISPLAY=:0 nohup xfce4-terminal --disable-server --command=/run/sysemble/start-reader.sh "
            + ">/tmp/s36-show-term.log 2>&1 </dev/null & echo terminal_started"
        _ = ssh(command)
        waitForFile(out.appendingPathComponent("show-reader.ready"), timeout: 25) { ok in
            if ok {
                self.event("desktop_terminal_reader_ready")
                self.guestInputReady()
            } else {
                self.event("desktop_terminal_reader_failed",
                           ["diagnostic": self.ssh("pgrep -a xfce4-terminal; cat /tmp/s36-show-term.log 2>&1")])
                self.failBoot("desktop terminal reader did not become ready")
            }
        }
    }

    // ---- distro boot ------------------------------------------------------

    func bootDistroFlow() {
        waitSerial("root@[^ ]*:[^\\n]*# ", from: 0, timeout: 120) { out in
            guard out != nil else { self.failBoot("no root serial prompt within 120 s"); return }
            self.sh("modprobe virtiofs 2>/dev/null || true; mkdir -p /mnt/s36show; "
                    + "mount -t virtiofs s36show /mnt/s36show 2>&1; echo mount_rc=$?; "
                    + "ls /mnt/s36show/rawio.py >/dev/null 2>&1; echo rawio_rc=$?", timeout: 20) { text in
                guard (text ?? "").contains("mount_rc=0") && (text ?? "").contains("rawio_rc=0") else {
                    self.failBoot("could not mount the s36show share in the guest")
                    return
                }
                self.startDistroReader()
            }
        }
    }

    func startDistroReader() {
        let cmd = "systemctl stop getty@tty1.service >/dev/null 2>&1 || true; "
            + "pkill -x agetty >/dev/null 2>&1 || true; sleep 0.3; "
            + "python3 /mnt/s36show/rawio.py --device /dev/tty1 "
            + "--out /mnt/s36show/out/show-input.raw "
            + "--arrivals /mnt/s36show/out/show-arrivals.jsonl "
            + "--ready /mnt/s36show/out/show-reader.ready "
            + "--stop-file /mnt/s36show/out/show-reader.stop "
            + "--done /mnt/s36show/out/show-reader.done "
            + "--meta /mnt/s36show/out/show-reader.meta.json "
            + ">/mnt/s36show/out/show-reader.stdout 2>/mnt/s36show/out/show-reader.stderr & echo reader_started"
        sh(cmd, timeout: 15) { _ in
            self.waitForFile(self.readerDir.appendingPathComponent("show-reader.ready"), timeout: 8) { ok in
                if ok {
                    self.event("distro_console_reader_ready")
                    self.guestInputReady()
                } else {
                    self.event("distro_console_reader_failed")
                    self.failBoot("distro console raw reader did not become ready")
                }
            }
        }
    }

    // ---- serial helpers ---------------------------------------------------

    func serialText() -> String {
        guard let d = try? Data(contentsOf: serialLogURL) else { return "" }
        return String(decoding: d, as: UTF8.self)
    }

    func serialWrite(_ text: String) {
        let bytes = Array(text.utf8)
        let handle = serialIn!
        serialWriteQueue.async {
            var i = 0
            while i < bytes.count {
                let end = min(i + 8, bytes.count)
                handle.write(Data(bytes[i..<end]))
                usleep(8000)
                i = end
            }
        }
    }

    func waitSerial(_ pattern: String, from: Int, timeout: Double, every: Double = 0.05,
                    then: @escaping (String?) -> Void) {
        let deadline = Date().addingTimeInterval(timeout)
        func poll() {
            let text = self.serialText()
            let tail = String(text.utf8.dropFirst(from)) ?? ""
            if tail.range(of: pattern, options: .regularExpression) != nil { then(tail) }
            else if Date() > deadline { then(nil) }
            else { DispatchQueue.main.asyncAfter(deadline: .now() + every) { poll() } }
        }
        poll()
    }

    func sh(_ command: String, timeout: Double = 20, then: @escaping (String?) -> Void) {
        commandIndex += 1
        let n = commandIndex
        let from = serialText().utf8.count
        serialWrite("\(command); echo __S36S_DONE_\(n)_$?__\n")
        waitSerial("__S36S_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
                   every: timeout > 60 ? 1.0 : 0.05) { out in
            then(out)
        }
    }

    // ---- shutdown ---------------------------------------------------------

    func shutdownAfterFailure() {
        event("shutdown_after_failure")
        if vm != nil, vm!.canStop { vm!.stop { _ in self.reallyFinishShutdown() } }
        else { reallyFinishShutdown() }
    }

    func beginShutdown(reason: String) {
        if isShuttingDown { return }
        isShuttingDown = true
        terminationRequested = true
        event("shutdown_started", ["reason": reason])
        _ = cancelTyping(reason: "shutdown")
        abortTimedKeys(reason: "shutdown")
        releaseAllInputs(reason: "shutdown")
        surfaceTimer?.invalidate()
        surfaceTimer = nil
        copyGuestFilesToLog()
        if vm != nil, vm!.canStop {
            vm!.stop { [weak self] _ in self?.reallyFinishShutdown() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 12) { [weak self] in
                self?.reallyFinishShutdown()
            }
        } else {
            reallyFinishShutdown()
        }
    }

    func reallyFinishShutdown() {
        if shutdownFinished { return }
        shutdownFinished = true
        copyGuestFilesToLog()
        event("shutdown_finished")
        eventLog?.close(); surfaceLog?.close(); timedLog?.close()
        if let f = keyMonitor { NSEvent.removeMonitor(f); keyMonitor = nil }
        if let w = o.workDir, FileManager.default.fileExists(atPath: w.path) {
            try? FileManager.default.removeItem(at: w)
        }
        if terminateReplyPending {
            NSApp.reply(toApplicationShouldTerminate: true)
        } else if terminationRequested {
            // applicationShouldTerminate sets the reply path before this call
            // in the normal menu-key path; as a fallback, terminate normally.
            NSApp.reply(toApplicationShouldTerminate: true)
        } else {
            exit(0)
        }
    }
}

@main
struct ShowMain {
    static func main() {
        let app = NSApplication.shared
        let options = parseShowOptions()
        let controller = ShowController(options)
        if options.dryRun {
            app.setActivationPolicy(.accessory)
            controller.runDryRun()
            exit(0)
        }
        app.delegate = controller
        app.setActivationPolicy(options.regular ? .regular : .accessory)
        app.run()
    }
}
