// The workspace's own display (design 0024 §3): `serve --display <W>x<H>`.
//
// A workspace started with a display gets a virtio graphics device, a USB
// keyboard and a pointing device, and the kernel command line says so
// (`sysemble.display=1`); an image with a desktop starts it when it sees that.
// Until a `window` command opens it, the picture lives in a borderless window
// far off the screen that is never ordered in.  A `window` command can move
// the view into a normal resizable window and later back into the hidden one.
// The four states are: no view, hidden (in the placeholder), on screen, and
// destroyed (only when the machine stops).
//
// What makes the picture work was measured (S32): the view must be in a
// window, and the process must take and send application events — turning
// only the run loop is not enough once there is an application object.  So a
// helper with a display pumps events where a helper without one turns the
// run loop; a helper without a display creates no application object and is
// unchanged.

import AppKit
import CoreGraphics
import Foundation
import IOSurface
import Virtualization

/// `--display <W>x<H>`.
struct DisplaySize: Equatable {
    let width: Int
    let height: Int

    static let widthRange = 640...1920
    static let heightRange = 480...1080

    /// Parse `<W>x<H>`; nil when it is not two whole numbers, out of range,
    /// or odd.
    static func parse(_ text: String) -> DisplaySize? {
        let parts = text.split(separator: "x", omittingEmptySubsequences: false)
        guard parts.count == 2,
              let width = Int(parts[0]), let height = Int(parts[1]),
              String(width) == parts[0], String(height) == parts[1],
              widthRange.contains(width), heightRange.contains(height),
              width % 2 == 0, height % 2 == 0
        else {
            return nil
        }
        return DisplaySize(width: width, height: height)
    }
}

/// What asking for a frame came to.
enum FrameOutcome {
    /// The picture is the one named by `known`: nothing was written.
    case unchanged(seed: String, width: Int, height: Int)
    /// The picture was written to the path.
    case written(seed: String, width: Int, height: Int, bytes: Int)
    /// The guest has not lit the display yet (or the surface is gone for the
    /// moment, as after the host slept).
    case noPicture
    case failed(String)
}

final class FlippedContentView: NSView {
    override var isFlipped: Bool { true }
}

final class WorkspaceDisplay: NSObject, NSWindowDelegate, NSMenuDelegate, NSApplicationDelegate {
    let size: DisplaySize

    private var placeholderWindow: NSWindow?
    private var placeholderContent: NSView?
    private var window: NSWindow?
    private var container: FlippedContentView?
    private var view: VZVirtualMachineView?
    private var bar: NSView?
    private var barLabel: NSTextField?
    private var fullScreenMenuItem: NSMenuItem?
    private var menu: NSMenu?
    private var keyMonitor: Any?
    private var windowState: WindowStateModel
    private var keyReleaseGuard = WindowKeyReleaseGuard()
    private var suppressedKeyCodes: Set<UInt16> = []
    private var suppressModifierReleases = false
    private var keyMonitorCallback: ((NSEvent) -> NSEvent?)?
    /// The key event `dispatch` has decided on and is handing to AppKit.
    private var decidedKeyEvent: NSEvent?
    private var testKeyDecisions = 0
    /// False while a typing run is in progress: the run released everything
    /// the user held when it began, and a release now could take the shift
    /// from a capital letter that is being typed.
    var resignMainReleasesModifiers = true
    /// Types the clipboard's text into the guest (contract 2.8).
    private var typing: WindowTyping?
    private var plainTitle = "Sysemble"
    private var typingProgress: String?
    private var lastPointerWindowLocation: NSPoint?
    private var windowRequests: [WindowRequest] = []
    private var activeWindowRequest: WindowRequest?
    private enum FullscreenPhase: String {
        case windowed
        case entering
        case fullscreen
        case exiting
    }
    private struct FullscreenWaiter {
        let token: Int
        let wanted: Bool?
        let cause: String
        var deadline: TimeInterval
        let completion: (Bool) -> Void
    }
    private var fullscreenPhase: FullscreenPhase = .windowed
    private var fullscreenCause = "window"
    private var fullscreenWaiter: FullscreenWaiter?
    private var fullscreenToken = 0
    private var fullscreenToggleCount = 0
    private var windowTimer: Timer?
    private var isServicing = false
    private var displayIsReady = false
    private var didInitialWindowPlacement = false
    private var closeRestoresFocus = false
    private var closingWindow = false
    private var testMinimized = false
    private var testApplicationIsRegular = false
    private var testSurfaceSizeOverride: (width: Int, height: Int)?
    private var testScreenVisibleSize: (width: Double, height: Double)?
    private var testCancelTrackingRequested = false
    private var testTrackingTimer: Timer?
    private var testDeliveredEvents: [[String: Any]] = []
    private var systemTerminationRequested = false
    private var systemTerminationWaitingForReply = false
    private var systemTerminationDeadline: TimeInterval?
    private var currentLanguage = "en"
    private var lastSurfaceSample: TimeInterval = 0
    private static weak var activeDisplay: WorkspaceDisplay?

    // The test-only switches (see README "Test-only overrides").
    private let testOffscreen =
        ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN"] == "1"
    private let testNoScreen =
        ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_NO_SCREEN"] == "1"
    private let testFullscreenUnstable =
        ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_FULLSCREEN_UNSTABLE"] == "1"
    private let testWindowActions =
        ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_ACTIONS"] == "1"

    /// Called on the main thread for every window event, before the reply of
    /// a command that caused it is written.
    var onWindowEvent: (([String: Any]) -> Void)?
    /// Called from the common-mode timer so control commands are serviced
    /// while AppKit runs a menu or resize tracking loop.
    var onServiceTick: (() -> Void)?
    /// Called on the main thread after every modifier, held key and mouse
    /// button was released in the guest (close, loss of main-window status,
    /// the start of typing): what the owner remembers as held no longer is.
    var onInputsReleased: (() -> Void)?
    /// A system power-off/logout request: the owner runs the same orderly
    /// stop as for SIGTERM.
    var onSystemTerminationRequest: (() -> Void)?

    private struct WindowRequest {
        enum Kind {
            case open
            case close
            case toggleFullscreen
        }
        let kind: Kind
        let action: WindowAction
        let fullscreen: Bool?
        let cause: String
        let title: String?
        let lang: String?
        let reply: ((WindowCommandOutcome) -> Void)?
    }

    /// Before the machine is made: the application object, as a program
    /// without a Dock icon that is never activated.
    static func prepareApplication() {
        let application = NSApplication.shared
        NSWindow.allowsAutomaticWindowTabbing = false
        UserDefaults.standard.set(true, forKey: "NSDisabledDictationMenuItem")
        UserDefaults.standard.set(true, forKey: "NSDisabledCharacterPaletteMenuItem")
        application.setActivationPolicy(.accessory)
    }

    /// After the machine is made and before the main loop: the view, in the
    /// placeholder window, plus the hidden native window that a `window` open
    /// will present.
    init(size: DisplaySize, machine: VZVirtualMachine) {
        self.size = size
        self.windowState = WindowStateModel(baseWidth: size.width, baseHeight: size.height)
        super.init()

        let frame = NSRect(x: 0, y: 0, width: CGFloat(size.width), height: CGFloat(size.height))
        let machineView = VZVirtualMachineView(frame: frame)
        machineView.virtualMachine = machine
        machineView.wantsLayer = true
        machineView.capturesSystemKeys = false
        if #available(macOS 14.0, *) {
            // The guest keeps the size it was given; the window never changes it.
            machineView.automaticallyReconfiguresDisplay = false
        }

        let hiddenContent = NSView(frame: frame)
        hiddenContent.addSubview(machineView)
        let hidden = NSWindow(
            contentRect: NSRect(x: -30000, y: -30000, width: CGFloat(size.width),
                                height: CGFloat(size.height)),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        hidden.isReleasedWhenClosed = false
        hidden.contentView = hiddenContent
        hidden.orderOut(nil)

        let root = FlippedContentView(frame: frame)
        root.wantsLayer = true
        root.layer?.backgroundColor = NSColor.black.cgColor
        let strip = NSView(frame: NSRect(x: 0, y: 0, width: CGFloat(size.width), height: 22))
        strip.wantsLayer = true
        strip.layer?.backgroundColor = NSColor(calibratedWhite: 0.12, alpha: 1).cgColor
        strip.isHidden = true
        let label = NSTextField(labelWithString: "")
        label.textColor = .white
        label.font = NSFont.systemFont(ofSize: 13)
        label.lineBreakMode = .byTruncatingTail
        label.frame = NSRect(x: 10, y: 3, width: CGFloat(size.width) - 20, height: 16)
        strip.addSubview(label)
        root.addSubview(strip)

        let nativeWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: CGFloat(size.width),
                                height: CGFloat(size.height)),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false
        )
        nativeWindow.title = "Sysemble"
        nativeWindow.isReleasedWhenClosed = false
        nativeWindow.delegate = self
        nativeWindow.contentView = root
        nativeWindow.contentMinSize = NSSize(
            width: WindowLayout.minimumContentSize(baselineWidth: size.width,
                                                   baselineHeight: size.height).width,
            height: WindowLayout.minimumContentSize(baselineWidth: size.width,
                                                    baselineHeight: size.height).height
        )
        nativeWindow.collectionBehavior.insert(.fullScreenPrimary)
        nativeWindow.tabbingMode = .disallowed
        nativeWindow.orderOut(nil)

        self.placeholderWindow = hidden
        self.placeholderContent = hiddenContent
        self.window = nativeWindow
        self.container = root
        self.view = machineView
        self.bar = strip
        self.barLabel = label

        typing = WindowTyping(
            display: self, offscreen: testOffscreen, testActions: testWindowActions
        )
        rebuildMenu(language: currentLanguage)
        installKeyMonitor()
        NSApplication.shared.delegate = self
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(handleWillPowerOff(_:)),
            name: NSWorkspace.willPowerOffNotification, object: nil
        )
        installServiceTimer()
        WorkspaceDisplay.activeDisplay = self
        NSApplication.shared.finishLaunching()
    }

    private func installServiceTimer() {
        let timer = Timer(timeInterval: 0.02, repeats: true) { [weak self] _ in
            self?.serviceTick()
        }
        RunLoop.main.add(timer, forMode: .common)
        windowTimer = timer
    }

    /// Called by the common-mode timer and at the end of a pump.  The guard
    /// makes nested event turns harmless.
    private func serviceTick() {
        guard !isServicing else { return }
        isServicing = true
        onServiceTick?()
        tick()
        isServicing = false
    }

    func cancelMenuTrackingIfStopping() {
        NSApplication.shared.mainMenu?.cancelTracking()
        testCancelTrackingRequested = true
    }

    /// The owner calls this when its ready event is about to be sent.  A
    /// picture-size change seen before then is adopted without a transition.
    func markReady() {
        displayIsReady = true
    }

    /// One turn of the main loop for a helper with a display: wait at most
    /// `interval` for an application event, send it and whatever else is
    /// already there, and let the windows update. The run loop (and with it
    /// the main queue: the machine's callbacks, the signal sources) is turned
    /// by the wait itself.
    static func pump(_ interval: TimeInterval) {
        autoreleasepool {
            let application = NSApplication.shared
            var until = Date(timeIntervalSinceNow: interval)
            while let event = application.nextEvent(
                matching: .any, until: until, inMode: .default, dequeue: true
            ) {
                if let display = activeDisplay {
                    display.dispatch(event)
                } else {
                    application.sendEvent(event)
                }
                // What is already queued is taken without waiting again.
                until = Date.distantPast
            }
            application.updateWindows()
            activeDisplay?.serviceTick()
        }
    }

    /// Hand an application event on.  Key events are decided on here, before
    /// AppKit has them.  The local monitor alone is not enough: on macOS 27.3
    /// `sendEvent` was seen to give the keys straight to the view, for as
    /// long as the window was open, without calling the monitor or looking at
    /// the menu's key equivalents.  Every shortcut then reached the guest as
    /// plain keys.  The monitor stays for the events that a loop of AppKit's
    /// own (a menu, a resize) takes from the queue itself.
    private func dispatch(_ event: NSEvent) {
        let application = NSApplication.shared
        guard [.keyDown, .keyUp, .flagsChanged].contains(event.type),
              let decide = keyMonitorCallback else {
            application.sendEvent(event)
            return
        }
        guard let passed = decide(event) else { return }
        decidedKeyEvent = passed
        application.sendEvent(passed)
        decidedKeyEvent = nil
    }

    /// Whether AppKit's monitor is shown an event `dispatch` has already
    /// decided on.  A key is not decided on twice.
    private func isDecided(_ event: NSEvent) -> Bool {
        guard let decided = decidedKeyEvent else { return false }
        return decided === event
            || (decided.type == event.type && decided.keyCode == event.keyCode
                && decided.timestamp == event.timestamp)
    }

    /// The number of the window that holds the view, for the events made for
    /// the view (a peer target's keys and pointer).
    var windowNumber: Int {
        view?.window?.windowNumber ?? window?.windowNumber ?? 0
    }

    /// Hand an input event to the machine's view, as the window would hand
    /// it a real one (a peer target's keys and pointer; MP contract item 4).
    func deliver(_ event: NSEvent) {
        guard let view else { return }
        if testWindowActions {
            testDeliveredEvents.append(testEventDescription(event))
        }
        if ![.keyDown, .keyUp, .flagsChanged].contains(event.type) {
            lastPointerWindowLocation = event.locationInWindow
        }
        switch event.type {
        case .keyDown: view.keyDown(with: event)
        case .keyUp: view.keyUp(with: event)
        case .flagsChanged: view.flagsChanged(with: event)
        case .mouseMoved: view.mouseMoved(with: event)
        case .leftMouseDown: view.mouseDown(with: event)
        case .leftMouseUp: view.mouseUp(with: event)
        case .leftMouseDragged: view.mouseDragged(with: event)
        case .rightMouseDown: view.rightMouseDown(with: event)
        case .rightMouseUp: view.rightMouseUp(with: event)
        case .rightMouseDragged: view.rightMouseDragged(with: event)
        case .otherMouseDown: view.otherMouseDown(with: event)
        case .otherMouseUp: view.otherMouseUp(with: event)
        case .otherMouseDragged: view.otherMouseDragged(with: event)
        case .scrollWheel: view.scrollWheel(with: event)
        default: writeStderr("sysemble-vm: warning: an input event of an unexpected type \(event.type.rawValue)")
        }
    }

    /// Whether the window is actually visible on the host.  It says nothing
    /// about whether the application is active.
    var shown: Bool {
        window?.isVisible == true
    }

    var currentDisplaySize: DisplaySize {
        DisplaySize(width: windowState.snapshot.width, height: windowState.snapshot.height)
    }

    var windowSnapshot: WindowSnapshot {
        windowState.snapshot
    }

    func windowJSON() -> [String: Any] {
        windowState.snapshot.object
    }

    /// A guest pixel in the window coordinates expected by an NSEvent made
    /// for the view.  The guest range is the current picture size; the view
    /// range is its (possibly uniformly scaled) bounds.
    func pointerWindowLocation(x: Int, y: Int, screenWidth: Int, screenHeight: Int) -> NSPoint {
        guard let view else { return .zero }
        let local = windowPointerPoint(
            x: x, y: y, screenWidth: screenWidth, screenHeight: screenHeight,
            viewWidth: Double(view.bounds.width), viewHeight: Double(view.bounds.height)
        )
        return view.convert(NSPoint(x: local.x, y: local.y), to: nil)
    }

    /// Queue a window command.  Window commands run one at a time and their
    /// replies leave in that order; other commands do not queue behind them.
    func submitWindowCommand(_ command: WindowCommand,
                             reply: @escaping (WindowCommandOutcome) -> Void) {
        // A close may have to wait behind another command; typing may not.
        if command.action == .close { typing?.cancel(.hide) }
        windowRequests.append(WindowRequest(
            kind: command.action == .open ? .open : .close,
            action: command.action, fullscreen: command.fullscreen, cause: command.cause,
            title: command.title, lang: command.lang, reply: reply
        ))
        runNextWindowRequest()
    }

    private func enqueueHumanRequest(_ request: WindowRequest) {
        windowRequests.append(request)
        runNextWindowRequest()
    }

    /// A human close (the close button or menu) is not a control command and
    /// has no reply.  It is still serialized with the other window actions.
    private func enqueueHumanClose() {
        guard windowState.snapshot.open else { return }
        typing?.cancel(.hide)
        enqueueHumanRequest(WindowRequest(
            kind: .close, action: .close, fullscreen: nil, cause: "window",
            title: nil, lang: nil, reply: nil
        ))
    }

    /// The menu item and the key monitor enqueue this action, never an open.
    /// Its target is calculated when the action reaches the head of the
    /// queue, not when it was enqueued.
    private func enqueueHumanFullscreenToggle() {
        guard windowState.snapshot.open else { return }
        enqueueHumanRequest(WindowRequest(
            kind: .toggleFullscreen, action: .open, fullscreen: nil, cause: "window",
            title: nil, lang: nil, reply: nil
        ))
    }

    private func runNextWindowRequest() {
        guard activeWindowRequest == nil, !windowRequests.isEmpty else { return }
        activeWindowRequest = windowRequests.removeFirst()
        guard let request = activeWindowRequest else { return }
        switch request.kind {
        case .open: executeWindowOpen(request)
        case .close: executeWindowClose(request)
        case .toggleFullscreen: executeWindowToggleFullscreen(request)
        }
    }

    private func finishWindowRequest(_ outcome: WindowCommandOutcome) {
        guard let request = activeWindowRequest else { return }
        activeWindowRequest = nil
        request.reply?(outcome)
        runNextWindowRequest()
    }

    private func successOutcome() -> WindowCommandOutcome {
        WindowCommandOutcome(ok: true, error: nil, window: windowState.snapshot)
    }

    private func failureOutcome(_ message: String) -> WindowCommandOutcome {
        WindowCommandOutcome(ok: false, error: message, window: windowState.snapshot)
    }

    private func executeWindowOpen(_ request: WindowRequest) {
        if let requestedTitle = request.title, let language = request.lang {
            applyTitle(requestedTitle + titleSuffix(language), language: language)
        }

        if !windowState.snapshot.open {
            guard screenAvailable else {
                finishWindowRequest(failureOutcome("no screen"))
                return
            }
            prepareFirstWindowPlacement()
            attachViewToWindow()
            layoutView()
            guard presentOnScreen() else {
                returnViewToPlaceholder()
                window?.orderOut(nil)
                makeAccessoryAfterClose()
                finishWindowRequest(failureOutcome("the window is not visible"))
                return
            }
            if let snapshot = windowState.opened() {
                emitWindowEvent(kind: "open", cause: request.cause, window: snapshot)
            }
        } else {
            // An open while open brings the window forward.  Its full-screen
            // state stays as it is unless this command asks for a change.
            guard presentOnScreen() else {
                finishWindowRequest(failureOutcome("the window is not visible"))
                return
            }
        }

        if let wanted = request.fullscreen {
            requestFullscreenChange(wanted: wanted, cause: request.cause) { [weak self] settled in
                guard let self else { return }
                if settled {
                    self.finishWindowRequest(self.successOutcome())
                } else {
                    self.finishWindowRequest(self.failureOutcome("fullscreen did not settle"))
                }
            }
        } else {
            finishWindowRequest(successOutcome())
        }
    }

    private func executeWindowToggleFullscreen(_ request: WindowRequest) {
        // Nothing happens while closed: this action is not a way to open.
        guard windowState.snapshot.open else {
            finishWindowRequest(successOutcome())
            return
        }
        let wanted: Bool
        switch fullscreenPhase {
        case .entering: wanted = false
        case .exiting: wanted = true
        case .windowed: wanted = true
        case .fullscreen: wanted = false
        }
        requestFullscreenChange(wanted: wanted, cause: "window") { [weak self] settled in
            guard let self else { return }
            self.finishWindowRequest(settled
                ? self.successOutcome()
                : self.failureOutcome("fullscreen did not settle"))
        }
    }

    private func executeWindowClose(_ request: WindowRequest) {
        guard windowState.snapshot.open else {
            finishWindowRequest(successOutcome())
            return
        }
        // The first step of hiding.  It also takes a sheet away: a window
        // that has one must not be ordered out.
        typing?.cancel(.hide)
        closingWindow = true
        closeRestoresFocus = view != nil && window?.firstResponder === view
        _ = window?.makeFirstResponder(nil)
        // Begin hiding immediately: the view may not receive input while the
        // full-screen exit (if any) is animated.
        releaseAllInputs(reason: "close")
        if fullscreenPhase == .entering || fullscreenPhase == .exiting {
            waitUntilFullscreenSettled { [weak self] settled in
                guard let self else { return }
                if settled {
                    self.continueWindowClose(request)
                } else {
                    self.failWindowClose("fullscreen did not settle")
                }
            }
        } else {
            continueWindowClose(request)
        }
    }

    private func continueWindowClose(_ request: WindowRequest) {
        if windowState.snapshot.fullscreen {
            requestFullscreenChange(wanted: false, cause: request.cause) { [weak self] settled in
                guard let self else { return }
                if settled {
                    self.finishWindowClose(request)
                } else {
                    self.failWindowClose("fullscreen did not settle")
                }
            }
        } else {
            finishWindowClose(request)
        }
    }

    private func failWindowClose(_ message: String) {
        closingWindow = false
        if closeRestoresFocus, windowState.snapshot.open, let view {
            _ = window?.makeFirstResponder(view)
        }
        closeRestoresFocus = false
        finishWindowRequest(failureOutcome(message))
    }

    private func finishWindowClose(_ request: WindowRequest) {
        // The transition can have taken time; give the view one more clean
        // release immediately before it leaves the window.
        releaseAllInputs(reason: "close-before-move")
        returnViewToPlaceholder()
        clearMinimizedState()
        window?.orderOut(nil)
        if let snapshot = windowState.closed() {
            emitWindowEvent(kind: "close", cause: request.cause, window: snapshot)
            updateFullscreenMenuItem()
        }
        makeAccessoryAfterClose()
        closingWindow = false
        closeRestoresFocus = false
        finishWindowRequest(successOutcome())
    }

    private func attachViewToWindow() {
        guard let view, let container, let bar else { return }
        view.removeFromSuperview()
        container.addSubview(view, positioned: .below, relativeTo: bar)
        recordTest("view-to-window")
    }

    private func returnViewToPlaceholder() {
        guard let view, let placeholderContent else { return }
        view.removeFromSuperview()
        placeholderContent.addSubview(view)
        layoutView()
        recordTest("view-to-placeholder")
    }

    private var screenAvailable: Bool {
        if testNoScreen { return false }
        if testOffscreen { return true }
        return !NSScreen.screens.isEmpty
    }

    /// The first show fits the baseline into the screen's visible area and
    /// centres the window.  Later opens leave the user's window where it is.
    private func prepareFirstWindowPlacement() {
        guard !didInitialWindowPlacement else { return }
        didInitialWindowPlacement = true
        guard let window else { return }
        let visibleWidth: Double
        let visibleHeight: Double
        if let override = testScreenVisibleSize {
            visibleWidth = override.width
            visibleHeight = override.height
        } else if let screen = window.screen ?? NSScreen.main ?? NSScreen.screens.first {
            visibleWidth = Double(screen.visibleFrame.width)
            visibleHeight = Double(screen.visibleFrame.height)
        } else {
            return
        }
        let contentHeight = Double(window.contentView?.bounds.height ?? CGFloat(size.height))
        let chrome = max(0, Double(window.frame.height) - contentHeight)
        let fitted = WindowLayout.fittedContentSize(
            baselineWidth: Double(size.width), baselineHeight: Double(size.height),
            visibleWidth: visibleWidth, visibleHeight: visibleHeight, chromeHeight: chrome
        )
        window.setContentSize(NSSize(width: fitted.width, height: fitted.height))
        window.center()
        recordTest("window-fit-and-center content=\(Int(fitted.width))x\(Int(fitted.height))")
    }

    private func clearMinimizedState() {
        if window?.isMiniaturized == true {
            window?.deminiaturize(nil)
        }
        if testMinimized {
            testMinimized = false
            recordTest("deminiaturize")
        }
    }

    /// The one place that switches to the normal application run mode, shows
    /// the window, activates it and gives it the keyboard focus.  It is only
    /// reached from a window command's open path.
    private func presentOnScreen() -> Bool {
        if testOffscreen {
            clearMinimizedState()
            if !applicationIsRegular {
                testApplicationIsRegular = true
                recordTest("activation-policy=regular")
            }
            recordTest("activate")
            recordTest("order-front")
            recordTest("main-window")
            if let view { window?.makeFirstResponder(view) }
            recordTest("focus-view")
            recordTest("window-visible")
            return true
        }
        let application = NSApplication.shared
        // An open while open: setting the mode it already has answers false.
        if !applicationIsRegular {
            let policyResult = application.setActivationPolicy(.regular)
            writeStderr("sysemble-vm: window: activation policy regular -> \(policyResult)")
        }
        application.activate(ignoringOtherApps: true)
        guard let window else { return false }
        clearMinimizedState()
        window.makeKeyAndOrderFront(nil)
        window.makeMain()
        if let view { window.makeFirstResponder(view) }
        let visible = window.isVisible
        writeStderr("sysemble-vm: window: visible after ordering front -> \(visible)")
        if visible {
            writeStderr("sysemble-vm: window: window is on screen")
        }
        return visible
    }

    /// Whether the application already runs in the normal mode.
    private var applicationIsRegular: Bool {
        if testOffscreen { return testApplicationIsRegular }
        return NSApplication.shared.activationPolicy() == .regular
    }

    private func makeAccessoryAfterClose() {
        if testOffscreen {
            testApplicationIsRegular = false
            recordTest("activation-policy=accessory")
            return
        }
        let result = NSApplication.shared.setActivationPolicy(.accessory)
        writeStderr("sysemble-vm: window: activation policy accessory -> \(result)")
    }

    // MARK: - Env-gated window actions for the offscreen tests

    private func testModifierFlags(_ object: [String: Any]) -> NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        for name in object["modifiers"] as? [String] ?? [] {
            switch name {
            case "shift": flags.insert(.shift)
            case "control": flags.insert(.control)
            case "option": flags.insert(.option)
            case "command": flags.insert(.command)
            default: break
            }
        }
        return flags
    }

    private func testEventDescription(_ event: NSEvent) -> [String: Any] {
        let typeName: String
        switch event.type {
        case .keyDown: typeName = "keyDown"
        case .keyUp: typeName = "keyUp"
        case .flagsChanged: typeName = "flagsChanged"
        case .mouseMoved: typeName = "mouseMoved"
        case .leftMouseDown: typeName = "leftMouseDown"
        case .leftMouseUp: typeName = "leftMouseUp"
        case .leftMouseDragged: typeName = "leftMouseDragged"
        case .rightMouseDown: typeName = "rightMouseDown"
        case .rightMouseUp: typeName = "rightMouseUp"
        case .rightMouseDragged: typeName = "rightMouseDragged"
        case .otherMouseDown: typeName = "otherMouseDown"
        case .otherMouseUp: typeName = "otherMouseUp"
        case .otherMouseDragged: typeName = "otherMouseDragged"
        case .scrollWheel: typeName = "scrollWheel"
        default: typeName = "type-\(event.type.rawValue)"
        }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var names: [String] = []
        for (flag, name) in [(NSEvent.ModifierFlags.shift, "shift"),
                             (.control, "control"), (.option, "option"),
                             (.command, "command")] where flags.contains(flag) {
            names.append(name)
        }
        var row: [String: Any] = [
            "type": typeName,
            "flags": Int(event.modifierFlags.rawValue),
            "modifiers": names,
        ]
        if event.type == .keyDown || event.type == .keyUp || event.type == .flagsChanged {
            row["keyCode"] = Int(event.keyCode)
        }
        if event.type == .keyDown || event.type == .keyUp {
            row["isARepeat"] = event.isARepeat
            if let characters = event.characters { row["characters"] = characters }
        }
        if event.type != .keyDown && event.type != .keyUp && event.type != .flagsChanged {
            row["location"] = [Double(event.locationInWindow.x), Double(event.locationInWindow.y)]
        }
        return row
    }

    private func testWindowInformation() -> [String: Any] {
        let host: String
        if let view, view.superview === placeholderContent {
            host = "placeholder"
        } else if let view, view.superview === container {
            host = "display"
        } else {
            host = "other"
        }
        var info: [String: Any] = [
            "phase": fullscreenPhase.rawValue,
            "viewHost": host,
            "firstResponderIsView": window?.firstResponder === view,
            "windowVisible": window?.isVisible == true,
            "windowMiniaturized": window?.isMiniaturized == true || testMinimized,
            "fullscreenToggleCount": fullscreenToggleCount,
            "keyDecisions": testKeyDecisions,
            "fullscreenWaiter": fullscreenWaiter != nil,
            "activeWindowRequest": activeWindowRequest != nil,
            "pendingWindowRequests": windowRequests.count,
            "windowState": windowState.snapshot.object,
            "displayIsReady": displayIsReady,
            "windowTitle": window?.title ?? "",
            "barTitle": barLabel?.stringValue ?? "",
            "resignMainReleasesModifiers": resignMainReleasesModifiers,
            "dictationMenuDisabled": UserDefaults.standard.bool(forKey: "NSDisabledDictationMenuItem"),
            "characterPaletteMenuDisabled": UserDefaults.standard.bool(forKey: "NSDisabledCharacterPaletteMenuItem"),
        ]
        if let view {
            info["viewFrame"] = [
                Double(view.frame.origin.x), Double(view.frame.origin.y),
                Double(view.frame.size.width), Double(view.frame.size.height),
            ]
        }
        if let window {
            info["windowContentSize"] = [
                Double(window.contentView?.bounds.width ?? 0),
                Double(window.contentView?.bounds.height ?? 0),
            ]
        }
        let menus = NSApplication.shared.mainMenu?.items.map {
            $0.submenu?.title ?? $0.title
        } ?? []
        info["menuTitles"] = menus
        if let menu = NSApplication.shared.mainMenu {
            var items: [String] = []
            for top in menu.items {
                for item in top.submenu?.items ?? [] { items.append(item.title) }
            }
            info["menuItems"] = items
        }
        return info
    }

    private func testSubmenu(_ name: String) -> NSMenu? {
        guard let main = NSApplication.shared.mainMenu else { return nil }
        switch name {
        case "app": return main.items.first?.submenu
        case "edit": return main.items.dropFirst().first?.submenu
        case "view": return main.items.dropFirst(2).first?.submenu
        default: return nil
        }
    }

    private func testTrackingLoop(seconds: Double) {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline && !testCancelTrackingRequested {
            RunLoop.current.run(mode: .eventTracking, before: Date().addingTimeInterval(0.02))
        }
        testCancelTrackingRequested = false
    }

    /// Control-channel test hook.  The caller has already checked the
    /// environment variable that turns it on.
    func testWindowAction(_ object: [String: Any]) -> [String: Any] {
        let action = object["do"] as? String ?? ""
        func failure(_ message: String) -> [String: Any] {
            ["ok": false, "do": action, "error": message]
        }
        switch action {
        case "state":
            return ["ok": true, "do": action, "info": testWindowInformation()]
        case "events":
            let reply: [String: Any] = ["ok": true, "do": action, "events": testDeliveredEvents]
            if object["clear"] as? Bool == true { testDeliveredEvents.removeAll() }
            return reply
        case "clear-events":
            testDeliveredEvents.removeAll()
            return ["ok": true, "do": action]
        case "pointer":
            guard let x = (object["x"] as? NSNumber)?.doubleValue,
                  let y = (object["y"] as? NSNumber)?.doubleValue else {
                return failure("pointer needs x and y")
            }
            guard let event = NSEvent.mouseEvent(
                with: .mouseMoved, location: NSPoint(x: x, y: y),
                modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: windowNumber, context: nil,
                eventNumber: 0, clickCount: 0, pressure: 0
            ) else { return failure("cannot make a mouse event") }
            deliver(event)
            return ["ok": true, "do": action]
        case "key":
            guard let code = object["keyCode"] as? Int, code >= 0, code <= 65535 else {
                return failure("key needs keyCode")
            }
            let eventType: NSEvent.EventType
            if let typeName = object["type"] as? String {
                switch typeName {
                case "flagsChanged": eventType = .flagsChanged
                case "keyDown": eventType = .keyDown
                case "keyUp": eventType = .keyUp
                default: return failure("key type must be flagsChanged, keyDown or keyUp")
                }
            } else {
                guard let down = object["down"] as? Bool else {
                    return failure("key needs down or type")
                }
                eventType = down ? .keyDown : .keyUp
            }
            let chars = object["characters"] as? String ?? ""
            let plain = object["charactersIgnoringModifiers"] as? String ?? chars
            guard let event = NSEvent.keyEvent(
                with: eventType, location: .zero,
                modifierFlags: testModifierFlags(object),
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: windowNumber, context: nil,
                characters: chars, charactersIgnoringModifiers: plain,
                isARepeat: object["isARepeat"] as? Bool ?? false,
                keyCode: UInt16(code)
            ) else { return failure("cannot make a key event") }
            guard let monitor = keyMonitorCallback else {
                return failure("the key monitor is not installed")
            }
            if let passed = monitor(event) {
                deliver(passed)
                return ["ok": true, "do": action, "consumed": false]
            }
            return ["ok": true, "do": action, "consumed": true]
        case "post-key":
            // Through the application's queue and the main loop, as a real
            // key comes.  `decisions` in the state counts who decided.
            guard let code = object["keyCode"] as? Int,
                  let down = object["down"] as? Bool else {
                return failure("post-key needs keyCode and down")
            }
            let chars = object["characters"] as? String ?? ""
            guard let event = NSEvent.keyEvent(
                with: down ? .keyDown : .keyUp, location: .zero,
                modifierFlags: testModifierFlags(object),
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: windowNumber, context: nil,
                characters: chars, charactersIgnoringModifiers: chars,
                isARepeat: false, keyCode: UInt16(code)
            ) else { return failure("cannot make a key event") }
            NSApplication.shared.postEvent(event, atStart: false)
            return ["ok": true, "do": action]
        case "drop-local-monitor":
            // What macOS 27.3 was seen to do: AppKit calls the monitor no more.
            if let keyMonitor {
                NSEvent.removeMonitor(keyMonitor)
                self.keyMonitor = nil
            }
            return ["ok": true, "do": action]
        case "restore-local-monitor":
            if keyMonitor == nil { installKeyMonitor() }
            return ["ok": true, "do": action]
        case "close-button":
            guard let window else { return failure("no window") }
            return ["ok": true, "do": action, "handled": windowShouldClose(window)]
        case "menu-fullscreen":
            toggleFullScreenFromMenu(nil)
            return ["ok": true, "do": action]
        case "menu-close":
            closeWindowFromMenu(nil)
            return ["ok": true, "do": action]
        case "application-terminate":
            let reply = applicationShouldTerminate(NSApplication.shared)
            let name: String
            switch reply {
            case .terminateCancel: name = "cancel"
            case .terminateNow: name = "now"
            case .terminateLater: name = "later"
            @unknown default: name = "unknown"
            }
            return ["ok": true, "do": action, "terminationReply": name]
        case "system-terminate":
            handleWillPowerOff(Notification(name: NSWorkspace.willPowerOffNotification))
            let reply = applicationShouldTerminate(NSApplication.shared)
            let name: String
            switch reply {
            case .terminateCancel: name = "cancel"
            case .terminateNow: name = "now"
            case .terminateLater: name = "later"
            @unknown default: name = "unknown"
            }
            return ["ok": true, "do": action, "terminationReply": name]
        case "will-power-off":
            handleWillPowerOff(Notification(name: NSWorkspace.willPowerOffNotification))
            return ["ok": true, "do": action]
        case "fullscreen-will-enter":
            windowWillEnterFullScreen(Notification(
                name: NSWindow.willEnterFullScreenNotification, object: window
            ))
            return ["ok": true, "do": action]
        case "fullscreen-did-enter":
            windowDidEnterFullScreen(Notification(
                name: NSWindow.didEnterFullScreenNotification, object: window
            ))
            return ["ok": true, "do": action]
        case "fullscreen-will-exit":
            windowWillExitFullScreen(Notification(
                name: NSWindow.willExitFullScreenNotification, object: window
            ))
            return ["ok": true, "do": action]
        case "fullscreen-did-exit":
            windowDidExitFullScreen(Notification(
                name: NSWindow.didExitFullScreenNotification, object: window
            ))
            return ["ok": true, "do": action]
        case "fullscreen-failed-enter":
            if let window { windowDidFailToEnterFullScreen(window) }
            return ["ok": true, "do": action]
        case "fullscreen-failed-exit":
            if let window { windowDidFailToExitFullScreen(window) }
            return ["ok": true, "do": action]
        case "minimize":
            testMinimized = true
            recordTest("minimized")
            return ["ok": true, "do": action]
        case "resign-main":
            windowDidResignMain(Notification(
                name: NSWindow.didResignMainNotification, object: window
            ))
            return ["ok": true, "do": action]
        case "set-resign-main-release":
            guard let enabled = object["enabled"] as? Bool else {
                return failure("set-resign-main-release needs enabled")
            }
            resignMainReleasesModifiers = enabled
            return ["ok": true, "do": action]
        case "display-size":
            guard let width = object["width"] as? Int,
                  let height = object["height"] as? Int,
                  width > 0, height > 0 else {
                return failure("display-size needs positive width and height")
            }
            testSurfaceSizeOverride = (width, height)
            sampleSurfaceSize(at: ProcessInfo.processInfo.systemUptime)
            return ["ok": true, "do": action]
        case "clear-display-size":
            testSurfaceSizeOverride = nil
            return ["ok": true, "do": action]
        case "screen-size":
            guard let width = (object["width"] as? NSNumber)?.doubleValue,
                  let height = (object["height"] as? NSNumber)?.doubleValue,
                  width > 0, height > 0 else {
                return failure("screen-size needs positive width and height")
            }
            testScreenVisibleSize = (width, height)
            return ["ok": true, "do": action]
        case "menu-inject":
            guard let name = object["menu"] as? String,
                  let submenu = testSubmenu(name),
                  let title = object["title"] as? String else {
                return failure("menu-inject needs menu and title")
            }
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            if let selectorName = object["action"] as? String {
                item.action = NSSelectorFromString(selectorName)
            }
            submenu.addItem(item)
            return ["ok": true, "do": action]
        case "menu-will-open":
            guard let name = object["menu"] as? String,
                  let submenu = testSubmenu(name) else {
                return failure("menu-will-open needs menu")
            }
            menuWillOpen(submenu)
            return ["ok": true, "do": action]
        case "menu-inject-and-will-open":
            guard let name = object["menu"] as? String,
                  let submenu = testSubmenu(name),
                  let title = object["title"] as? String else {
                return failure("menu-inject-and-will-open needs menu and title")
            }
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            if let selectorName = object["action"] as? String {
                item.action = NSSelectorFromString(selectorName)
            }
            submenu.addItem(item)
            let before = submenu.items.map(\.title)
            menuWillOpen(submenu)
            let after = submenu.items.map(\.title)
            return ["ok": true, "do": action, "before": before, "after": after]
        case "event-tracking":
            guard let seconds = object["seconds"] as? Double, seconds > 0 else {
                return failure("event-tracking needs seconds")
            }
            let timer = Timer(timeInterval: 0.02, repeats: false) { [weak self] _ in
                guard let self else { return }
                self.testTrackingTimer = nil
                self.testTrackingLoop(seconds: seconds)
            }
            testTrackingTimer = timer
            RunLoop.main.add(timer, forMode: .common)
            return ["ok": true, "do": action]
        default:
            if let reply = typing?.testAction(object) { return reply }
            return failure("unknown test-window action: \(action)")
        }
    }

    private func recordTest(_ message: String) {
        guard testOffscreen else { return }
        writeStderr("sysemble-vm: window-test: \(message)")
    }

    private func titleSuffix(_ language: String) -> String {
        if language == "en" {
            return " — guest screen; input goes to the guest"
        }
        return " — 客户机画面，输入会送进客户机"
    }

    private func applyTitle(_ title: String, language: String) {
        currentLanguage = language
        plainTitle = title
        refreshTitle()
        recordTest("window-title=\(window?.title ?? "")")
        rebuildMenu(language: language)
    }

    /// The progress of typing comes first, because a long title is cut at
    /// its end.  The strip in full screen shows the same text.
    private func refreshTitle() {
        let title = typingProgress.map { "\($0) — \(plainTitle)" } ?? plainTitle
        window?.title = title
        barLabel?.stringValue = title
    }

    private func rebuildMenu(language: String) {
        let chinese = language != "en"
        let main = NSMenu()

        let appItem = NSMenuItem()
        appItem.submenu = NSMenu(title: "Sysemble")
        appItem.submenu?.delegate = self
        let close = NSMenuItem(
            title: chinese ? "关闭窗口" : "Close Window",
            action: #selector(closeWindowFromMenu(_:)), keyEquivalent: ""
        )
        close.target = self
        appItem.submenu?.addItem(close)
        main.addItem(appItem)

        let editItem = NSMenuItem()
        editItem.submenu = NSMenu(title: chinese ? "编辑" : "Edit")
        editItem.submenu?.delegate = self
        let typeItem = NSMenuItem(
            title: TypingWords.menuTitle(language),
            action: #selector(typeClipboardFromMenu(_:)), keyEquivalent: "v"
        )
        typeItem.keyEquivalentModifierMask = [.command, .shift]
        typeItem.target = self
        editItem.submenu?.addItem(typeItem)
        main.addItem(editItem)

        let viewItem = NSMenuItem()
        viewItem.submenu = NSMenu(title: chinese ? "视图" : "View")
        viewItem.submenu?.delegate = self
        let screen = NSMenuItem(
            title: chinese ? "进入全屏" : "Enter Full Screen",
            action: #selector(toggleFullScreenFromMenu(_:)), keyEquivalent: "f"
        )
        screen.keyEquivalentModifierMask = [.command, .control]
        screen.target = self
        viewItem.submenu?.addItem(screen)
        fullScreenMenuItem = screen
        let closeItem = NSMenuItem(
            title: chinese ? "关闭窗口" : "Close Window",
            action: #selector(closeWindowFromMenu(_:)), keyEquivalent: ""
        )
        closeItem.target = self
        viewItem.submenu?.addItem(closeItem)
        main.addItem(viewItem)

        menu = main
        NSApplication.shared.mainMenu = main
        updateFullscreenMenuItem()
        stripSystemMenuExtras()
        let titles = main.items.compactMap { $0.submenu?.title }.joined(separator: "|")
        recordTest("menu-titles=\(titles)")
        let items = main.items.flatMap { item -> [String] in
            var names = [item.submenu?.title ?? item.title]
            names.append(contentsOf: item.submenu?.items.map(\.title) ?? [])
            return names
        }.joined(separator: "|")
        recordTest("menu-items=\(items)")
    }

    private func updateFullscreenMenuItem() {
        let chinese = currentLanguage != "en"
        fullScreenMenuItem?.title = windowState.snapshot.fullscreen
            ? (chinese ? "退出全屏" : "Exit Full Screen")
            : (chinese ? "进入全屏" : "Enter Full Screen")
    }

    private func stripSystemMenuExtras() {
        guard let main = NSApplication.shared.mainMenu else { return }
        stripSystemMenuExtras(in: main)
    }

    private func stripSystemMenuExtras(in menu: NSMenu) {
        let unwantedTitles = ["show tab bar", "show all tabs", "writing tools", "autofill",
                              "start dictation", "emoji & symbols"]
        let unwantedActions = ["toggletabbar:", "toggletaboverview:",
                               "startdictation:", "orderfrontcharacterpalette:"]
        for item in Array(menu.items) {
            let title = item.title.lowercased()
            let action = item.action.map { NSStringFromSelector($0).lowercased() } ?? ""
            if unwantedTitles.contains(where: title.contains)
                || unwantedActions.contains(action) {
                menu.removeItem(item)
                continue
            }
            if let submenu = item.submenu {
                stripSystemMenuExtras(in: submenu)
            }
        }
    }

    func menuWillOpen(_ menu: NSMenu) {
        stripSystemMenuExtras(in: menu)
    }

    @objc private func toggleFullScreenFromMenu(_ sender: Any?) {
        enqueueHumanFullscreenToggle()
    }

    @objc private func typeClipboardFromMenu(_ sender: Any?) {
        typing?.chooseFromMenu()
    }

    @objc private func closeWindowFromMenu(_ sender: Any?) {
        enqueueHumanClose()
    }

    /// A user quit (Dock, ⌘Q without the guest having focus) is not a
    /// shutdown: hide the window with the normal close path and cancel the
    /// termination.  A system power-off/logout is allowed to continue only
    /// after the same orderly stop as SIGTERM.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if systemTerminationRequested {
            if let deadline = systemTerminationDeadline,
               ProcessInfo.processInfo.systemUptime >= deadline {
                systemTerminationWaitingForReply = false
                return .terminateNow
            }
            systemTerminationWaitingForReply = true
            return .terminateLater
        }
        if windowState.snapshot.open {
            enqueueHumanClose()
        }
        return .terminateCancel
    }

    @objc private func handleWillPowerOff(_ notification: Notification) {
        guard !systemTerminationRequested else { return }
        systemTerminationRequested = true
        systemTerminationDeadline = ProcessInfo.processInfo.systemUptime + 20
        onSystemTerminationRequest?()
    }

    private func expireSystemTerminationReply(at now: TimeInterval) {
        guard systemTerminationWaitingForReply,
              let deadline = systemTerminationDeadline,
              now >= deadline else { return }
        systemTerminationWaitingForReply = false
        systemTerminationDeadline = nil
        NSApplication.shared.reply(toApplicationShouldTerminate: true)
    }

    /// Called after the orderly teardown has finished, before display
    /// objects are released.
    func finishSystemTerminationIfWaiting() {
        guard systemTerminationWaitingForReply else { return }
        systemTerminationWaitingForReply = false
        systemTerminationDeadline = nil
        NSApplication.shared.reply(toApplicationShouldTerminate: true)
    }

    /// The window's close button hides the window (contract 2.4 item 19); it
    /// never destroys it or ends the helper.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard sender === window else { return true }
        enqueueHumanClose()
        return false
    }

    func windowDidResize(_ notification: Notification) {
        layoutView()
    }

    func windowDidChangeScreen(_ notification: Notification) {
        layoutView()
    }

    func windowWillEnterFullScreen(_ notification: Notification) {
        if fullscreenPhase == .windowed {
            fullscreenPhase = .entering
            fullscreenCause = "window"
        }
    }

    func windowWillExitFullScreen(_ notification: Notification) {
        if fullscreenPhase == .fullscreen {
            fullscreenPhase = .exiting
            fullscreenCause = "window"
        }
    }

    func windowDidEnterFullScreen(_ notification: Notification) {
        guard fullscreenPhase == .entering else { return }
        finishFullscreenTransition(entered: true)
    }

    func windowDidExitFullScreen(_ notification: Notification) {
        guard fullscreenPhase == .exiting else { return }
        finishFullscreenTransition(entered: false)
    }

    func windowDidFailToEnterFullScreen(_ window: NSWindow) {
        guard fullscreenPhase == .entering else { return }
        fullscreenPhase = .windowed
        resolveFullscreenWaiter(didSucceed: false)
    }

    func windowDidFailToExitFullScreen(_ window: NSWindow) {
        guard fullscreenPhase == .exiting else { return }
        fullscreenPhase = .fullscreen
        resolveFullscreenWaiter(didSucceed: false)
    }

    func windowDidResignMain(_ notification: Notification) {
        guard windowState.snapshot.open, !closingWindow else { return }
        guard resignMainReleasesModifiers else { return }
        releaseAllInputs(reason: "resign-main")
    }

    private func installFullscreenWaiter(wanted: Bool?, cause: String,
                                         completion: @escaping (Bool) -> Void) {
        fullscreenToken += 1
        fullscreenWaiter = FullscreenWaiter(
            token: fullscreenToken, wanted: wanted, cause: cause,
            deadline: ProcessInfo.processInfo.systemUptime + 5,
            completion: completion
        )
    }

    private func waitUntilFullscreenSettled(completion: @escaping (Bool) -> Void) {
        if fullscreenPhase == .entering || fullscreenPhase == .exiting {
            installFullscreenWaiter(wanted: nil, cause: "window", completion: completion)
        } else {
            completion(true)
        }
    }

    /// Ask for a stable full-screen state.  If a transition is already in
    /// flight, wait for that one first; never toggle based on a stale value.
    private func requestFullscreenChange(wanted: Bool, cause: String,
                                         completion: @escaping (Bool) -> Void) {
        guard windowState.snapshot.open else {
            completion(false)
            return
        }
        if fullscreenPhase == .entering || fullscreenPhase == .exiting {
            installFullscreenWaiter(wanted: wanted, cause: cause, completion: completion)
            return
        }
        if windowState.snapshot.fullscreen == wanted {
            completion(true)
            return
        }
        // A window with a sheet may refuse to change.  A run goes on.
        if typing?.sheetIsUp == true { typing?.cancel(.hide) }
        installFullscreenWaiter(wanted: wanted, cause: cause, completion: completion)
        startFullscreenTransition(wanted: wanted, cause: cause)
    }

    private var windowIsFullScreenNow: Bool {
        if testOffscreen {
            return fullscreenPhase == .fullscreen
        }
        return window?.styleMask.contains(.fullScreen) == true
    }

    private func startFullscreenTransition(wanted: Bool, cause: String) {
        guard fullscreenPhase == .windowed || fullscreenPhase == .fullscreen else { return }
        // Look at the window itself immediately before toggling: a late
        // completion may have left the stable snapshot behind.
        if windowIsFullScreenNow == wanted {
            if let snapshot = windowState.fullscreen(wanted) {
                fullscreenPhase = wanted ? .fullscreen : .windowed
                layoutView()
                updateFullscreenMenuItem()
                emitWindowEvent(kind: wanted ? "fullscreen_enter" : "fullscreen_exit",
                                cause: cause, window: snapshot)
            }
            resolveFullscreenWaiter(didSucceed: true)
            return
        }
        fullscreenPhase = wanted ? .entering : .exiting
        fullscreenCause = cause
        fullscreenToggleCount += 1
        recordTest("fullscreen-toggle=\(fullscreenToggleCount) target=\(wanted)")
        if testOffscreen {
            if !testFullscreenUnstable {
                finishFullscreenTransition(entered: wanted)
            }
            return
        }
        window?.toggleFullScreen(nil)
    }

    private func finishFullscreenTransition(entered: Bool) {
        guard (entered && fullscreenPhase == .entering)
            || (!entered && fullscreenPhase == .exiting) else { return }
        fullscreenPhase = entered ? .fullscreen : .windowed
        let cause = fullscreenCause
        if let snapshot = windowState.fullscreen(entered) {
            layoutView()
            updateFullscreenMenuItem()
            emitWindowEvent(
                kind: entered ? "fullscreen_enter" : "fullscreen_exit",
                cause: cause, window: snapshot
            )
        }
        resolveFullscreenWaiter(didSucceed: true)
    }

    private func resolveFullscreenWaiter(didSucceed: Bool) {
        guard let waiter = fullscreenWaiter else { return }
        if let wanted = waiter.wanted {
            if windowState.snapshot.fullscreen == wanted {
                fullscreenWaiter = nil
                waiter.completion(true)
            } else if didSucceed {
                // The transition that just settled was the opposite one; now
                // start the requested direction with the same cause.
                installFullscreenWaiter(wanted: wanted, cause: waiter.cause,
                                        completion: waiter.completion)
                startFullscreenTransition(wanted: wanted, cause: waiter.cause)
            } else {
                fullscreenWaiter = nil
                waiter.completion(false)
            }
        } else {
            fullscreenWaiter = nil
            waiter.completion(true)
        }
    }

    private func expireFullscreenWaiter(at now: TimeInterval) {
        guard let waiter = fullscreenWaiter, now >= waiter.deadline else { return }
        fullscreenWaiter = nil
        waiter.completion(false)
    }

    private func installKeyMonitor() {
        // This closure is the one local monitor entry.  The test-window key
        // action calls this same stored closure, so the optional chain can
        // not hide a nil that is meant to swallow the event.
        let monitor: (NSEvent) -> NSEvent? = { [weak self] event in
            guard let self else { return event }
            return self.handleMonitoredKeyEvent(event)
        }
        keyMonitorCallback = monitor
        keyMonitor = NSEvent.addLocalMonitorForEvents(
            matching: [.keyDown, .keyUp, .flagsChanged]
        ) { [weak self] event in
            if self?.isDecided(event) == true { return event }
            return monitor(event)
        }
    }

    /// The local event monitor's decision.  The same path is used by the
    /// test-only window action that injects an event before the view.
    private func handleMonitoredKeyEvent(_ event: NSEvent) -> NSEvent? {
        testKeyDecisions += 1
        if event.type == .flagsChanged {
            // Only releases are kept back after a claimed shortcut.  A new
            // press is the user's own: it can stop a typing run, and the
            // guest must see it.
            let isPress = TypingModifiers.isPress(
                code: event.keyCode, flags: event.modifierFlags.rawValue
            )
            if suppressModifierReleases, !isPress {
                let stillHeld = event.modifierFlags.intersection(
                    [.shift, .control, .option, .command]
                )
                if stillHeld.isEmpty { suppressModifierReleases = false }
                // Typing must know when the shortcut's modifiers are up.
                _ = typing?.physicalKey(event)
                return nil
            }
            suppressModifierReleases = false
            return typing?.physicalKey(event) == .swallow ? nil : event
        }
        if event.type == .keyUp {
            if suppressedKeyCodes.remove(event.keyCode) != nil { return nil }
            switch typing?.physicalKey(event) ?? .passOn {
            case .swallow: return nil
            case .leaveAlone: return event
            case .passOn: break
            }
            keyReleaseGuard.sawKeyUp(event.keyCode)
            return event
        }
        guard event.type == .keyDown else { return event }
        if suppressedKeyCodes.contains(event.keyCode) { return nil }
        // Keys for a sheet are neither shortcuts nor keys of the guest.
        if typing?.sheetIsUp == true { return event }
        if windowState.snapshot.open {
            if isToggleFullscreenShortcut(event) {
                suppressedKeyCodes.insert(event.keyCode)
                suppressModifierReleases = true
                typing?.cancel(.key)
                sendAllModifierReleases()
                if !event.isARepeat { enqueueHumanFullscreenToggle() }
                return nil
            }
            if isTypeClipboardShortcut(event) {
                // Claimed before the view would see its "v".  Typing
                // releases the modifiers itself unless it ignores the
                // request.
                suppressedKeyCodes.insert(event.keyCode)
                suppressModifierReleases = true
                let outcome: TypingRequestOutcome = event.isARepeat
                    ? .ignored : (typing?.chooseByShortcut() ?? .ignored)
                if outcome == .ignored { sendAllModifierReleases() }
                return nil
            }
        }
        // A press stops a typing run, which releases what it held; then the
        // same press goes on to the guest.
        switch typing?.physicalKey(event) ?? .passOn {
        case .swallow: return nil
        case .leaveAlone: return event
        case .passOn: break
        }
        keyReleaseGuard.sawKeyDown(
            event.keyCode, at: ProcessInfo.processInfo.systemUptime,
            repeat: event.isARepeat
        )
        return event
    }

    private func isToggleFullscreenShortcut(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        guard flags.contains(.command), flags.contains(.control),
              !flags.contains(.shift), !flags.contains(.option) else {
            return false
        }
        return event.charactersIgnoringModifiers?.lowercased() == "f"
    }

    private func isTypeClipboardShortcut(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        guard flags.contains(.command), flags.contains(.shift),
              !flags.contains(.control), !flags.contains(.option) else {
            return false
        }
        return event.charactersIgnoringModifiers?.lowercased() == "v"
    }

    /// Closing and losing main-window status use this one function.  It
    /// sends all eight modifier key codes with the no-modifier raw flags, a
    /// key-up for every ordinary key the monitor still has as held, and the
    /// three mouse-button ups at the last pointer location.
    private func sendAllModifierReleases() {
        let number = windowNumber
        let none = NSEvent.ModifierFlags(rawValue: 0x100)
        let modifierCodes: [UInt16] = [56, 60, 59, 62, 58, 61, 55, 54]
        for code in modifierCodes {
            if let event = NSEvent.keyEvent(
                with: .flagsChanged, location: .zero, modifierFlags: none,
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: number, context: nil, characters: "",
                charactersIgnoringModifiers: "", isARepeat: false, keyCode: code
            ) {
                deliver(event)
            }
        }
    }

    private func releaseAllInputs(reason: String) {
        guard let view else { return }
        recordTest("release-all-inputs:\(reason)")
        let number = windowNumber
        sendAllModifierReleases()
        for code in keyReleaseGuard.takeAllHeldKeys() {
            sendMissingKeyUp(code: code)
        }
        let point = lastPointerWindowLocation
            ?? view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        let now = ProcessInfo.processInfo.systemUptime
        for type in [NSEvent.EventType.leftMouseUp, .rightMouseUp, .otherMouseUp] {
            if let event = NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [],
                timestamp: now, windowNumber: number, context: nil,
                eventNumber: 0, clickCount: 0, pressure: 0
            ) {
                deliver(event)
            }
        }
        onInputsReleased?()
    }

    private func tick() {
        let now = ProcessInfo.processInfo.systemUptime
        if now - lastSurfaceSample >= 0.05 {
            lastSurfaceSample = now
            sampleSurfaceSize(at: now)
        }
        for code in keyReleaseGuard.takeOverdueKeys(at: now, hardwareIsDown: {
            CGEventSource.keyState(.hidSystemState, key: $0)
        }) {
            sendMissingKeyUp(code: code)
        }
        expireFullscreenWaiter(at: now)
        expireSystemTerminationReply(at: now)
        stripSystemMenuExtras()
    }

    private func sampleSurfaceSize(at time: TimeInterval) {
        let width: Int
        let height: Int
        if let override = testSurfaceSizeOverride {
            width = override.width
            height = override.height
        } else {
            guard let surface = surface(), surface.width > 0, surface.height > 0 else { return }
            width = Int(surface.width)
            height = Int(surface.height)
        }
        if !displayIsReady {
            windowState.adoptSizeBeforeReady(width: width, height: height)
            layoutView()
            return
        }
        if let snapshot = windowState.observeSize(width: width, height: height, at: time) {
            layoutView()
            emitWindowEvent(kind: "resize", cause: nil, window: snapshot)
        }
    }

    private func sendMissingKeyUp(code: UInt16) {
        guard let event = NSEvent.keyEvent(
            with: .keyUp, location: .zero,
            modifierFlags: NSEvent.ModifierFlags(rawValue: 0x100),
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: windowNumber, context: nil, characters: "",
            charactersIgnoringModifiers: "", isARepeat: false, keyCode: code
        ) else { return }
        deliver(event)
    }

    private func layoutView() {
        guard let view else { return }
        // A view in the placeholder uses the origin and the current guest
        // picture size, even if the guest changed its mode while hidden.
        if view.superview === placeholderContent {
            view.frame = NSRect(
                x: 0, y: 0,
                width: CGFloat(windowState.snapshot.width),
                height: CGFloat(windowState.snapshot.height)
            )
            return
        }
        guard let container, let bar, let barLabel else { return }
        let bounds = container.bounds
        let geometry = WindowLayout.geometry(
            contentWidth: Double(bounds.width), contentHeight: Double(bounds.height),
            fullscreen: windowState.snapshot.fullscreen,
            pictureWidth: Double(windowState.snapshot.width),
            pictureHeight: Double(windowState.snapshot.height)
        )
        bar.isHidden = !windowState.snapshot.fullscreen
        if windowState.snapshot.fullscreen {
            bar.frame = NSRect(x: 0, y: 0, width: bounds.width, height: 22)
            barLabel.frame = NSRect(x: 10, y: 3, width: max(0, bounds.width - 20), height: 16)
        } else {
            bar.frame = .zero
        }
        view.frame = NSRect(
            x: CGFloat(geometry.x), y: CGFloat(geometry.y),
            width: CGFloat(geometry.width), height: CGFloat(geometry.height)
        )
    }

    /// `characters` is only for `typed` and `type_cancelled`.
    private func emitWindowEvent(kind: String, cause: String?, window: WindowSnapshot,
                                 characters: Int? = nil) {
        var payload = windowEventPayload(
            kind: kind, cause: cause, at: windowTimestamp(), window: window
        )
        if let characters { payload["chars"] = characters }
        onWindowEvent?(payload)
    }

    private func surface() -> IOSurface? {
        func find(_ layer: CALayer?, _ depth: Int) -> IOSurface? {
            guard let layer, depth < 5 else { return nil }
            if let surface = layer.contents as? IOSurface { return surface }
            for sublayer in layer.sublayers ?? [] {
                if let surface = find(sublayer, depth + 1) { return surface }
            }
            return nil
        }
        return find(view?.layer, 0)
    }

    /// The picture as it is now. `known` is the seed of the picture the
    /// caller already has; when it still names the picture, nothing is
    /// copied or written. Otherwise the picture is written to `path` as a
    /// PNG, through a temporary name beside it.
    func frame(to path: String, known: String?) -> FrameOutcome {
        guard let surface = surface() else { return .noPicture }
        let width = Int(surface.width)
        let height = Int(surface.height)
        guard width > 0, height > 0 else { return .noPicture }
        if !displayIsReady {
            windowState.adoptSizeBeforeReady(width: width, height: height)
            layoutView()
        } else if let snapshot = windowState.observeSize(
            width: width, height: height, at: ProcessInfo.processInfo.systemUptime
        ) {
            layoutView()
            emitWindowEvent(kind: "resize", cause: nil, window: snapshot)
        }
        // The surface's number, its change count and the dimensions together:
        // a count alone starts over when the system gives the view another
        // surface, and the same surface can change size for a new display mode.
        let seed = windowFrameSeed(
            surfaceID: IOSurfaceGetID(surface), changeCount: surface.seed,
            width: width, height: height
        )
        if let known, known == seed {
            return .unchanged(seed: seed, width: width, height: height)
        }

        surface.lock(options: .readOnly, seed: nil)
        let bytesPerRow = surface.bytesPerRow
        let pixels = Data(bytes: surface.baseAddress, count: bytesPerRow * height)
        surface.unlock(options: .readOnly, seed: nil)

        let info = CGBitmapInfo(
            rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
                | CGBitmapInfo.byteOrder32Little.rawValue
        )
        guard let provider = CGDataProvider(data: pixels as CFData),
              let image = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                  bytesPerRow: bytesPerRow, space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: info, provider: provider, decode: nil,
                  shouldInterpolate: false, intent: .defaultIntent
              ),
              let png = NSBitmapImageRep(cgImage: image)
                  .representation(using: .png, properties: [:])
        else {
            return .failed("cannot encode the picture")
        }

        let temporary = path + ".tmp"
        do {
            // Whatever has that name goes first, and the new file is made
            // without following a link: nothing is written through one.
            unlink(temporary)
            try writeNewFile(temporary, png)
        } catch {
            return .failed("cannot write \(temporary): \(error.localizedDescription)")
        }
        guard rename(temporary, path) == 0 else {
            let reason = String(cString: strerror(errno))
            unlink(temporary)
            return .failed("cannot move the picture to \(path): \(reason)")
        }
        return .written(seed: seed, width: width, height: height, bytes: png.count)
    }

    /// Reply to the active window command and every queued one before the
    /// teardown event is written.  The machine is going away, so there is no
    /// further transition and no later reply.
    func failPendingWindowCommands() {
        typing?.cancel(.stop)
        fullscreenWaiter = nil
        let outcome = WindowCommandOutcome(
            ok: false, error: "the machine has stopped", window: windowState.snapshot
        )
        if let request = activeWindowRequest {
            activeWindowRequest = nil
            request.reply?(outcome)
        }
        for request in windowRequests {
            request.reply?(outcome)
        }
        windowRequests.removeAll()
    }

    /// When the machine has stopped: the view lets go of it first, then both
    /// windows are destroyed.  This is not the window-command close (that
    /// only returns the view to the placeholder).
    func destroy() {
        typing?.cancel(.stop)
        typing = nil
        if WorkspaceDisplay.activeDisplay === self {
            WorkspaceDisplay.activeDisplay = nil
        }
        windowTimer?.invalidate()
        windowTimer = nil
        testTrackingTimer?.invalidate()
        testTrackingTimer = nil
        fullscreenWaiter = nil
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        if NSApplication.shared.delegate === self {
            NSApplication.shared.delegate = nil
        }
        window?.delegate = nil
        window?.orderOut(nil)
        view?.removeFromSuperview()
        view?.virtualMachine = nil
        window?.contentView = nil
        window?.close()
        placeholderContent?.subviews.forEach { $0.removeFromSuperview() }
        placeholderWindow?.contentView = nil
        placeholderWindow?.close()
        window = nil
        container = nil
        placeholderWindow = nil
        placeholderContent = nil
        view = nil
        bar = nil
        barLabel = nil
        fullScreenMenuItem = nil
        menu = nil
    }
}

/// What typing the clipboard's text needs from the window (TypingWindow.swift).
extension WorkspaceDisplay: TypingDisplay {
    var typingWindow: NSWindow? { window }
    var typingLanguage: String { currentLanguage }
    var typingWindowIsOpen: Bool { windowState.snapshot.open && !closingWindow }
    var typingMachineIsRunning: Bool { view?.virtualMachine?.state == .running }

    func typingReleaseInputs() {
        releaseAllInputs(reason: "typing")
    }

    /// There is progress to show exactly while a run is in progress.
    func typingShowProgress(_ text: String?) {
        resignMainReleasesModifiers = text == nil
        typingProgress = text
        refreshTitle()
    }

    /// Typing is no change of the window's state: `seq` stays as it is.
    func typingEmit(kind: String, characters: Int) {
        emitWindowEvent(
            kind: kind, cause: "window", window: windowState.snapshot, characters: characters
        )
    }

    /// For the owner, before it pauses or stops the machine.  Nothing
    /// happens without a run or a sheet.
    func cancelTyping(_ cause: TypingCancelCause) {
        typing?.cancel(cause)
    }
}
