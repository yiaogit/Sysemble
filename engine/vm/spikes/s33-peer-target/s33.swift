// S33: what a peer target needs from the virtualization framework before
// design 0025 is settled. One program, three modes:
//
//   fetch  boot a clone of our own image to a root shell on the serial port
//          (init=/bin/bash) with a NAT network card and one shared directory,
//          and run guest/fetch.sh there: it downloads a distribution's arm64
//          cloud image and converts it to a raw disk in the shared directory.
//          The host itself downloads nothing.
//   keys   boot a clone of our own image (kernel + initrd) to the same root
//          shell, with a display, a keyboard and a pointing device behind a
//          window that is never shown, and send key events through the view
//          in one of several ways (--variant). The guest says what arrived:
//          the line read from the first virtual terminal and the raw key
//          codes from the keyboard's event device. Then the same across a
//          pause and a resume of the machine.
//   efi    boot a clone of a raw disk that is not ours through the EFI boot
//          loader with the same devices and no network, and watch the
//          display: when the first picture comes, when a login prompt can be
//          read on it, whether anything arrives on the serial port, whether
//          typed text shows up, and the same after a pause and a resume.
//
// Every result goes to <out>/result.json, frames to <out>/frame-*.png and the
// raw serial log to <out>/serial.log. Nothing is ordered on screen: the
// process has no Dock item and is never activated.

import AppKit
import Foundation
import IOSurface
import Virtualization
import Vision

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var mode = "keys"
    var variant = "changed"
    var flavor = "generic"
    var width = 1024
    var height = 768
    var memoryMiB = 2048
    var cpus = 2
}

func parseOptions() -> Options {
    var o = Options()
    let a = Array(CommandLine.arguments.dropFirst())
    func v(_ name: String) -> String? {
        if let i = a.firstIndex(of: name), i + 1 < a.count { return a[i + 1] }
        return nil
    }
    o.imageDir = URL(fileURLWithPath: v("--image-dir")!)
    o.workDir = URL(fileURLWithPath: v("--work-dir")!)
    o.outDir = URL(fileURLWithPath: v("--out")!)
    o.mode = v("--mode") ?? "keys"
    o.variant = v("--variant") ?? "changed"
    o.flavor = v("--flavor") ?? "generic"
    o.width = Int(v("--width") ?? "1024")!
    o.height = Int(v("--height") ?? "768")!
    o.memoryMiB = Int(v("--memory-mb") ?? "2048")!
    o.cpus = Int(v("--cpus") ?? "2")!
    return o
}

/// One key of an ANSI keyboard: the macOS virtual key code, whether shift is
/// held, what the key gives with and without it.
struct Key {
    let code: UInt16
    let shift: Bool
    let text: String
    let plain: String
}

/// A modifier key: its own key code, its flag, the flag with the bits a real
/// keyboard also sets (the device-dependent "left key" bit and 0x100).
struct Modifier {
    let code: UInt16
    let flag: NSEvent.ModifierFlags
    let rawDown: UInt
    let cg: CGEventFlags
}

let shiftKey = Modifier(code: 56, flag: .shift, rawDown: 0x20102, cg: .maskShift)
let controlKey = Modifier(code: 59, flag: .control, rawDown: 0x40101, cg: .maskControl)
let optionKey = Modifier(code: 58, flag: .option, rawDown: 0x80120, cg: .maskAlternate)
let commandKey = Modifier(code: 55, flag: .command, rawDown: 0x100108, cg: .maskCommand)

let plainCodes: [Character: UInt16] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
    "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
    "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
    "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
    "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47,
    " ": 49, "`": 50, "\n": 36, "\u{1b}": 53,
]

/// What shift gives on each key that has two characters.
let shiftedOf: [Character: Character] = [
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
    "(": "9", ")": "0", "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";",
    "\"": "'", "<": ",", ">": ".", "?": "/", "~": "`",
]

func keyFor(_ ch: Character) -> Key? {
    if let code = plainCodes[ch] {
        return Key(code: code, shift: false, text: String(ch), plain: String(ch))
    }
    if let base = shiftedOf[ch], let code = plainCodes[base] {
        return Key(code: code, shift: true, text: String(ch), plain: String(base))
    }
    let lower = Character(String(ch).lowercased())
    if ch.isLetter, ch.isUppercase, let code = plainCodes[lower] {
        return Key(code: code, shift: true, text: String(ch), plain: String(lower))
    }
    return nil
}

/// Keys that print nothing: macOS key code, the character AppKit reports for
/// it, whether it carries the "function" flag, and the Linux key code the
/// guest should see.
let specialKeys: [(String, UInt16, UInt32, Bool, Int)] = [
    ("tab", 48, 0x09, false, 15), ("backspace", 51, 0x7f, false, 14),
    ("escape", 53, 0x1b, false, 1), ("up", 126, 0xF700, true, 103),
    ("down", 125, 0xF701, true, 108), ("left", 123, 0xF702, true, 105),
    ("right", 124, 0xF703, true, 106), ("f1", 122, 0xF704, true, 59),
    ("f5", 96, 0xF708, true, 63), ("f12", 111, 0xF70F, true, 88),
    ("home", 115, 0xF729, true, 102), ("end", 119, 0xF72B, true, 107),
    ("pageup", 116, 0xF72C, true, 104), ("pagedown", 121, 0xF72D, true, 109),
    ("delete", 117, 0xF728, true, 111),
]

let plainLine = "abc xyz 0189 -=[];',./`\\"
let shiftLine = "Ab1 XYZ !@#$%^&*()_+{}|:\"<>?~"

final class Spike: NSObject, NSApplicationDelegate {
    let o: Options
    var vm: VZVirtualMachine!
    var view: VZVirtualMachineView?
    var window: NSWindow?
    var serialIn: FileHandle!
    var serialLogURL: URL!
    let writeQueue = DispatchQueue(label: "serial-write")
    var result: [String: Any] = [:]
    var notes: [String] = []
    var commandIndex = 0
    var started = Date()
    var finished = false

    var shareURL: URL { o.workDir.appendingPathComponent("share") }
    var shareOut: URL { shareURL.appendingPathComponent("out") }

    init(_ options: Options) {
        o = options
        super.init()
    }

    func note(_ text: String) {
        notes.append(text)
        FileHandle.standardError.write("\(text)\n".data(using: .utf8)!)
    }

    func after(_ seconds: Double, _ then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { then() }
    }

    func seconds() -> Double { Date().timeIntervalSince(started) }

    func hidden() -> Bool {
        if let w = window, w.isVisible || w.isKeyWindow || NSApp.isActive {
            note("POLICY violation: visible=\(w.isVisible) key=\(w.isKeyWindow) active=\(NSApp.isActive)")
            return false
        }
        return true
    }

    // ---- the machine ------------------------------------------------------

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        let limit = o.mode == "fetch" ? 2700.0 : (o.mode == "efi" ? 480.0 : 420.0)
        DispatchQueue.main.asyncAfter(deadline: .now() + limit) {
            self.note("watchdog: not finished after \(Int(limit)) s")
            self.saveFrame("watchdog")
            self.finish(9)
        }
        do { try startVM() } catch {
            note("FATAL start: \(error)")
            finish(2)
        }
    }

    func startVM() throws {
        try FileManager.default.createDirectory(at: o.outDir, withIntermediateDirectories: true)
        let pipe = Pipe()
        serialIn = pipe.fileHandleForWriting
        serialLogURL = o.outDir.appendingPathComponent("serial.log")
        FileManager.default.createFile(atPath: serialLogURL.path, contents: nil)
        let serialLog = try FileHandle(forWritingTo: serialLogURL)
        let fetch = o.mode == "fetch"
        let efi = o.mode == "efi"

        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = o.cpus
        config.memorySize = UInt64(o.memoryMiB) * 1024 * 1024
        if efi {
            let store = try VZEFIVariableStore(
                creatingVariableStoreAt: o.workDir.appendingPathComponent("efi-vars"),
                options: [.allowOverwrite])
            let boot = VZEFIBootLoader()
            boot.variableStore = store
            config.bootLoader = boot
        } else {
            let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
            boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
            boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 init=/bin/bash"
            config.bootLoader = boot
        }
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: o.workDir.appendingPathComponent("disk.img"), readOnly: false)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading, fileHandleForWriting: serialLog)
        config.serialPorts = [serial]
        if !efi {
            let share = VZVirtioFileSystemDeviceConfiguration(tag: "s33")
            share.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: shareURL, readOnly: false))
            config.directorySharingDevices = [share]
        }
        if fetch {
            let card = VZVirtioNetworkDeviceConfiguration()
            card.attachment = VZNATNetworkDeviceAttachment()
            config.networkDevices = [card]
        } else {
            let graphics = VZVirtioGraphicsDeviceConfiguration()
            graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(
                widthInPixels: o.width, heightInPixels: o.height)]
            config.graphicsDevices = [graphics]
            config.keyboards = [VZUSBKeyboardConfiguration()]
            config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        }
        try config.validate()
        vm = VZVirtualMachine(configuration: config)

        if !fetch {
            let frame = NSRect(x: 0, y: 0, width: o.width, height: o.height)
            let v = VZVirtualMachineView(frame: frame)
            v.virtualMachine = vm
            v.wantsLayer = true
            v.capturesSystemKeys = false
            v.automaticallyReconfiguresDisplay = false
            let w = NSWindow(
                contentRect: NSRect(x: -30000, y: -30000, width: o.width, height: o.height),
                styleMask: [.borderless], backing: .buffered, defer: false)
            w.isReleasedWhenClosed = false
            w.contentView = v
            w.orderOut(nil)
            w.makeFirstResponder(v)
            view = v
            window = w
        }
        result["mode"] = o.mode
        result["variant"] = o.variant
        result["flavor"] = o.flavor
        result["width"] = o.width
        result["height"] = o.height
        result["memory_mib"] = o.memoryMiB
        started = Date()
        vm.start { [weak self] outcome in
            guard let self else { return }
            switch outcome {
            case .failure(let error):
                self.note("FATAL vm.start: \(error)")
                self.finish(2)
            case .success:
                self.result["started_after_s"] = self.seconds()
                if fetch {
                    self.runFetch()
                } else if efi {
                    self.runEFI()
                } else {
                    self.runKeys()
                }
            }
        }
    }

    // ---- the serial port --------------------------------------------------

    func serialText() -> String {
        guard let data = try? Data(contentsOf: serialLogURL) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }

    /// Write slowly: the guest's console drops or doubles characters that
    /// arrive in one burst.
    func serialWrite(_ text: String) {
        let bytes = Array(text.utf8)
        let handle = serialIn!
        writeQueue.async {
            var i = 0
            while i < bytes.count {
                let end = min(i + 8, bytes.count)
                handle.write(Data(bytes[i..<end]))
                usleep(8000)
                i = end
            }
        }
    }

    /// Call `then` when `pattern` (a regular expression) is in the serial log
    /// after position `from`; with `nil` when `timeout` passes first.
    func waitSerial(_ pattern: String, from: Int, timeout: Double, every: Double = 0.05,
                    then: @escaping (String?) -> Void) {
        let deadline = Date().addingTimeInterval(timeout)
        func poll() {
            let text = self.serialText()
            let tail = String(text.utf8.dropFirst(from)) ?? ""
            if tail.range(of: pattern, options: .regularExpression) != nil {
                then(tail)
            } else if Date() > deadline {
                then(nil)
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + every) { poll() }
            }
        }
        poll()
    }

    /// Run one command in the guest's shell; gives what it printed (with the
    /// echo of the command line itself in front) or nil on timeout.
    func sh(_ command: String, timeout: Double = 20, then: @escaping (String?) -> Void) {
        commandIndex += 1
        let n = commandIndex
        let from = serialText().utf8.count
        serialWrite("\(command); echo __S33_DONE_\(n)_$?__\n")
        waitSerial("__S33_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
                   every: timeout > 60 ? 1.0 : 0.05) { out in
            if out == nil { self.note("TIMEOUT command \(n): \(command)") }
            then(out)
        }
    }

    /// Run the commands one after another, keeping what each printed.
    func run(_ steps: [(String, String, Double)], at index: Int = 0, then: @escaping () -> Void) {
        if index >= steps.count {
            then()
            return
        }
        let (key, command, timeout) = steps[index]
        sh(command, timeout: timeout) { out in
            self.result[key] = out ?? "TIMEOUT"
            self.run(steps, at: index + 1, then: then)
        }
    }


    // ---- the display, the keyboard, the pointer ---------------------------

    func surface() -> IOSurface? {
        func find(_ layer: CALayer?, _ depth: Int) -> IOSurface? {
            guard let layer, depth < 5 else { return nil }
            if let s = layer.contents as? IOSurface { return s }
            for sub in layer.sublayers ?? [] {
                if let s = find(sub, depth + 1) { return s }
            }
            return nil
        }
        return find(view?.layer, 0)
    }

    /// Copy the pixels of the current frame; nil when there is no surface.
    func grab() -> (Data, Int, Int, Int)? {
        guard let s = surface() else { return nil }
        s.lock(options: .readOnly, seed: nil)
        defer { s.unlock(options: .readOnly, seed: nil) }
        let count = s.bytesPerRow * s.height
        return (Data(bytes: s.baseAddress, count: count), s.width, s.height, s.bytesPerRow)
    }

    func png(_ frame: (Data, Int, Int, Int)) -> Data? {
        let (data, width, height, bytesPerRow) = frame
        let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
            | CGBitmapInfo.byteOrder32Little.rawValue)
        guard let provider = CGDataProvider(data: data as CFData),
              let image = CGImage(width: width, height: height, bitsPerComponent: 8,
                                  bitsPerPixel: 32, bytesPerRow: bytesPerRow,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: info,
                                  provider: provider, decode: nil, shouldInterpolate: false,
                                  intent: .defaultIntent) else { return nil }
        return NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    }

    func saveFrame(_ name: String) {
        guard let frame = grab(), let data = png(frame) else {
            note("no frame for \(name)")
            return
        }
        try? data.write(to: o.outDir.appendingPathComponent("frame-\(name).png"))
    }

    func cgImage(_ frame: (Data, Int, Int, Int)) -> CGImage? {
        let (data, width, height, bytesPerRow) = frame
        let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
            | CGBitmapInfo.byteOrder32Little.rawValue)
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        return CGImage(width: width, height: height, bitsPerComponent: 8,
                       bitsPerPixel: 32, bytesPerRow: bytesPerRow,
                       space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: info,
                       provider: provider, decode: nil, shouldInterpolate: false,
                       intent: .defaultIntent)
    }

    /// True when the current frame has something on it that is not black.
    func hasPicture() -> Bool {
        guard let frame = grab() else { return false }
        let data = frame.0
        let count = data.count
        return data.withUnsafeBytes { (p: UnsafeRawBufferPointer) -> Bool in
            var i = 0
            while i + 2 < count {
                if p[i] > 40 || p[i + 1] > 40 || p[i + 2] > 40 { return true }
                i += 4 * 61
            }
            return false
        }
    }

    /// Note once when the view first has a surface and when it first shows
    /// something that is not black.
    func watchPicture() {
        if finished { return }
        if result["first_surface_s"] == nil, surface() != nil {
            result["first_surface_s"] = seconds()
        }
        if hasPicture() {
            result["first_picture_s"] = seconds()
            saveFrame("first")
            return
        }
        after(0.25) { self.watchPicture() }
    }

    /// The text read on the current frame, one string for each line found.
    func readScreen() -> [String] {
        guard let frame = grab(), let image = cgImage(frame) else { return [] }
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = false
        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        do {
            try handler.perform([request])
        } catch {
            note("reading the screen failed: \(error)")
            return []
        }
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
    }

    /// Call `then` with the time when a line on the screen satisfies `test`,
    /// or with nil after `timeout`; either way with the lines last read.
    func waitScreen(timeout: Double, _ test: @escaping (String) -> Bool,
                    then: @escaping (Double?, [String]) -> Void) {
        let deadline = Date().addingTimeInterval(timeout)
        func poll() {
            let lines = self.readScreen()
            if lines.contains(where: test) {
                then(self.seconds(), lines)
            } else if Date() > deadline {
                then(nil, lines)
            } else {
                self.after(2) { poll() }
            }
        }
        poll()
    }

    // ---- keys through the view --------------------------------------------

    /// The events still to send, in order.
    var queue: [() -> Void] = []

    /// Send the queued events, `gap` seconds apart, then call `then`.
    func drain(gap: Double, then: @escaping () -> Void) {
        if queue.isEmpty {
            then()
            return
        }
        let next = queue.removeFirst()
        next()
        after(gap) { self.drain(gap: gap, then: then) }
    }

    func keyEvent(_ type: NSEvent.EventType, code: UInt16, flags: NSEvent.ModifierFlags,
                  text: String, plain: String) -> NSEvent? {
        NSEvent.keyEvent(
            with: type, location: .zero, modifierFlags: flags,
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window?.windowNumber ?? 0, context: nil,
            characters: text, charactersIgnoringModifiers: plain,
            isARepeat: false, keyCode: code)
    }

    func deliver(_ event: NSEvent?) {
        guard let view, let event else {
            note("an event could not be built")
            return
        }
        switch event.type {
        case .keyDown: view.keyDown(with: event)
        case .keyUp: view.keyUp(with: event)
        case .flagsChanged: view.flagsChanged(with: event)
        default: note("an event of an unexpected type \(event.type.rawValue)")
        }
    }

    /// A modifier key going down or up, in the way the variant says:
    ///   flags       nothing for the modifier itself (only the flag on the key)
    ///   keydown     an ordinary key-down / key-up with the modifier's key code
    ///   changed     a "flags changed" event with the modifier's flag
    ///   changedraw  the same with the bits a real keyboard also sets
    ///   cg          a keyboard event built by Core Graphics, typed "flags
    ///               changed", turned into a window event
    func modifier(_ m: Modifier, down: Bool) {
        switch o.variant {
        case "flags":
            return
        case "keydown":
            deliver(keyEvent(down ? .keyDown : .keyUp, code: m.code,
                             flags: down ? m.flag : [], text: "", plain: ""))
        case "changedraw":
            deliver(keyEvent(.flagsChanged, code: m.code,
                             flags: NSEvent.ModifierFlags(rawValue: down ? m.rawDown : 0x100),
                             text: "", plain: ""))
        case "cg":
            let source = CGEventSource(stateID: .privateState)
            guard let e = CGEvent(keyboardEventSource: source, virtualKey: m.code, keyDown: down) else {
                note("Core Graphics gave no event for the modifier")
                return
            }
            e.type = .flagsChanged
            e.flags = down ? m.cg : []
            deliver(NSEvent(cgEvent: e))
        default:
            deliver(keyEvent(.flagsChanged, code: m.code, flags: down ? m.flag : [],
                             text: "", plain: ""))
        }
    }

    /// One key going down or up, with `held` as the modifier held meanwhile.
    func key(_ k: Key, held: Modifier?, down: Bool) {
        if o.variant == "cg" {
            let source = CGEventSource(stateID: .privateState)
            guard let e = CGEvent(keyboardEventSource: source, virtualKey: k.code, keyDown: down) else {
                note("Core Graphics gave no event for key \(k.code)")
                return
            }
            e.flags = held?.cg ?? []
            deliver(NSEvent(cgEvent: e))
            return
        }
        var flags: NSEvent.ModifierFlags = held?.flag ?? []
        if o.variant == "changedraw", let held {
            flags = NSEvent.ModifierFlags(rawValue: held.rawDown)
        }
        deliver(keyEvent(down ? .keyDown : .keyUp, code: k.code, flags: flags,
                         text: k.text, plain: k.plain))
    }

    /// Queue the keys of `text`; shift goes down and up around each character
    /// that needs it.
    func enqueue(_ text: String) {
        for ch in text {
            guard let k = keyFor(ch) else {
                note("no key for \(ch)")
                continue
            }
            let held: Modifier? = k.shift ? shiftKey : nil
            if k.shift { queue.append { self.modifier(shiftKey, down: true) } }
            queue.append { self.key(k, held: held, down: true) }
            queue.append { self.key(k, held: held, down: false) }
            if k.shift { queue.append { self.modifier(shiftKey, down: false) } }
        }
    }

    /// Queue one key held together with a modifier (ctrl+c and the like).
    func enqueueCombo(_ m: Modifier, _ ch: Character?) {
        queue.append { self.modifier(m, down: true) }
        if let ch, let k = keyFor(ch) {
            queue.append { self.key(k, held: m, down: true) }
            queue.append { self.key(k, held: m, down: false) }
        }
        queue.append { self.modifier(m, down: false) }
    }

    func enqueueSpecial() {
        for (_, code, scalar, function, _) in specialKeys {
            let text = String(UnicodeScalar(scalar)!)
            let flags: NSEvent.ModifierFlags = function ? [.function] : []
            queue.append {
                self.deliver(self.keyEvent(.keyDown, code: code, flags: flags, text: text, plain: text))
            }
            queue.append {
                self.deliver(self.keyEvent(.keyUp, code: code, flags: flags, text: text, plain: text))
            }
        }
    }

    func enqueueEnter() {
        let enter = keyFor("\n")!
        queue.append { self.key(enter, held: nil, down: true) }
        queue.append { self.key(enter, held: nil, down: false) }
    }

    /// Pause the machine for three seconds, try to type "lost" meanwhile,
    /// resume, and call `then`.
    func pauseAndResume(then: @escaping () -> Void) {
        vm.pause { outcome in
            if case .failure(let error) = outcome { self.note("pause failed: \(error)") }
            self.result["paused"] = self.vm.state == .paused
            self.after(3) {
                self.result["frame_while_paused"] = self.grab() != nil
                self.saveFrame("paused")
                self.enqueue("lost")
                self.drain(gap: 0.03) {
                    self.vm.resume { outcome in
                        if case .failure(let error) = outcome { self.note("resume failed: \(error)") }
                        self.result["resumed"] = self.vm.state == .running
                        self.after(1.5) { then() }
                    }
                }
            }
        }
    }

    // ---- what the guest saw (mode keys) -----------------------------------

    func shareText(_ name: String) -> String {
        guard let data = try? Data(contentsOf: shareOut.appendingPathComponent(name)) else {
            return "(no file \(name))"
        }
        return String(decoding: data, as: UTF8.self)
    }

    /// The Linux key codes that went down, in order, from "code:value ...".
    func downs(_ events: String) -> [Int] {
        events.split(separator: " ").compactMap { pair -> Int? in
            let parts = pair.split(separator: ":")
            guard parts.count == 2, parts[1] == "1" else { return nil }
            return Int(parts[0])
        }
    }

    /// Have the guest read one line and the raw key events, send what `fill`
    /// queues (and Enter), and give back the line and the events.
    func guestTest(_ name: String, fill: @escaping () -> Void,
                   then: @escaping (String, String) -> Void) {
        sh("bash /mnt/s/keys.sh arm \(name) /mnt/s/out", timeout: 20) { _ in
            fill()
            self.enqueueEnter()
            self.drain(gap: 0.03) {
                self.after(1.0) {
                    self.saveFrame(name)
                    self.sh("bash /mnt/s/keys.sh collect \(name) /mnt/s/out", timeout: 20) { _ in
                        then(self.shareText("\(name).line"), self.shareText("\(name).events"))
                    }
                }
            }
        }
    }

    func runKeys() {
        watchPicture()
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 90) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 90 s")
                self.saveFrame("noprompt")
                self.finish(3)
                return
            }
            self.result["shell_prompt_s"] = self.seconds()
            let steps: [(String, String, Double)] = [
                ("setup",
                 "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
                 + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
                 + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; modprobe virtiofs; sleep 1; date", 30),
                ("share", "mkdir -p /mnt/s; mount -t virtiofs s33 /mnt/s; echo mount_rc=$?; ls /mnt/s", 20),
                ("prepare", "bash /mnt/s/keys.sh prepare x /mnt/s/out; echo prepare_rc=$?", 90),
            ]
            self.run(steps) {
                self.result["prepare_txt"] = self.shareText("prepare.txt")
                let text = (self.result["prepare"] as? String) ?? ""
                guard text.contains("prepare_rc=0") else {
                    self.note("the guest found no keyboard (see serial.log and input-devices.txt)")
                    self.saveFrame("nokeyboard")
                    self.finish(4)
                    return
                }
                self.after(1) { self.testPlain() }
            }
        }
    }

    func testPlain() {
        guestTest("plain", fill: { self.enqueue(plainLine) }) { line, events in
            self.result["plain"] = [
                "expected": plainLine, "line": line, "match": line == plainLine, "events": events,
            ] as [String: Any]
            self.testShift()
        }
    }

    func testShift() {
        guestTest("shift", fill: { self.enqueue(shiftLine) }) { line, events in
            self.result["shift"] = [
                "expected": shiftLine, "line": line, "match": line == shiftLine, "events": events,
                "shift_key_seen": self.downs(events).contains(42),
            ] as [String: Any]
            self.testSpecial()
        }
    }

    func testSpecial() {
        guestTest("special", fill: { self.enqueueSpecial() }) { _, events in
            let expected = specialKeys.map { $0.4 }
            let got = Array(self.downs(events).filter { $0 != 28 })
            var missing: [String] = []
            for (name, _, _, _, code) in specialKeys where !got.contains(code) { missing.append(name) }
            self.result["special"] = [
                "expected": expected, "got": got, "match": got == expected, "missing": missing,
            ] as [String: Any]
            self.testCombo()
        }
    }

    func testCombo() {
        guestTest("combo", fill: {
            self.enqueueCombo(controlKey, "c")
            self.enqueueCombo(optionKey, "f")
            self.enqueueCombo(commandKey, nil)
        }) { _, events in
            // left ctrl 29 + c 46, left alt 56 + f 33, left meta 125
            let expected = [29, 46, 56, 33, 125]
            let got = Array(self.downs(events).filter { $0 != 28 })
            self.result["combo"] = ["expected": expected, "got": got, "match": got == expected] as [String: Any]
            self.testPause()
        }
    }

    func testPause() {
        sh("bash /mnt/s/keys.sh arm pause /mnt/s/out", timeout: 20) { _ in
            self.pauseAndResume {
                self.enqueue("after")
                self.enqueueEnter()
                self.drain(gap: 0.03) {
                    self.after(1.0) {
                        self.saveFrame("pause")
                        self.sh("bash /mnt/s/keys.sh collect pause /mnt/s/out", timeout: 20) { _ in
                            let line = self.shareText("pause.line")
                            self.result["pause"] = [
                                "typed_while_paused": "lost", "typed_after": "after", "line": line,
                                "after_arrived": line.hasSuffix("after"),
                                "paused_keys_arrived": line.contains("lost"),
                            ] as [String: Any]
                            self.finish(0)
                        }
                    }
                }
            }
        }
    }

    // ---- mode: efi --------------------------------------------------------

    func runEFI() {
        watchPicture()
        after(10) { self.saveFrame("10s") }
        after(30) { self.saveFrame("30s") }
        let isPrompt: (String) -> Bool = { line in
            let l = line.lowercased().trimmingCharacters(in: .whitespaces)
            return l.hasSuffix("login:") || l.hasSuffix("login")
        }
        waitScreen(timeout: 300, isPrompt) { at, lines in
            self.result["login_prompt_s"] = at ?? -1
            self.result["screen_at_login"] = lines
            self.result["serial_bytes_at_login"] = self.serialText().utf8.count
            self.saveFrame("login")
            guard at != nil else {
                self.note("no login prompt read on the display within 300 s")
                self.finish(3)
                return
            }
            self.after(2) { self.typeProbe() }
        }
    }

    func typeProbe() {
        let probe = "s33Probe_Ab1"
        enqueue(probe)
        drain(gap: 0.03) {
            self.after(1.5) {
                let lines = self.readScreen()
                self.saveFrame("typed")
                self.result["typed_probe"] = probe
                self.result["screen_after_typing"] = lines
                self.result["typed_seen"] = lines.contains { $0.contains(probe) }
                self.result["typed_seen_ignoring_case"] =
                    lines.contains { $0.lowercased().contains(probe.lowercased()) }
                self.pauseAndResume {
                    self.enqueue("Z9")
                    self.drain(gap: 0.03) {
                        self.after(1.5) {
                            let lines = self.readScreen()
                            self.saveFrame("resumed")
                            self.result["screen_after_resume"] = lines
                            // What follows the probe on its line. Keys sent while the
                            // machine was paused may arrive in between ("lost"), and
                            // the recognizer reads this font's Z as 2: allow both.
                            let tails = lines.compactMap { line -> String? in
                                guard let r = line.range(of: probe) else { return nil }
                                return String(line[r.upperBound...])
                            }
                            self.result["typed_after_resume_seen"] = tails.contains {
                                $0.replacingOccurrences(of: "2", with: "Z").contains("Z9")
                            }
                            self.result["paused_keys_seen"] = tails.contains { $0.hasPrefix("lost") }
                            self.result["serial_bytes_at_end"] = self.serialText().utf8.count
                            self.finish(0)
                        }
                    }
                }
            }
        }
    }

    // ---- mode: fetch ------------------------------------------------------

    func runFetch() {
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 90) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 90 s")
                self.finish(3)
                return
            }
            let steps: [(String, String, Double)] = [
                ("setup",
                 "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
                 + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
                 + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; "
                 + "modprobe -a virtio_net virtiofs; sleep 1; date -u", 30),
                ("net",
                 "IF=$(ls /sys/class/net | grep -v '^lo$' | head -1); ip link set lo up; "
                 + "ip link set $IF up; ip addr add 192.168.64.233/24 dev $IF; "
                 + "ip route add default via 192.168.64.1; rm -f /etc/resolv.conf; "
                 + "echo nameserver 192.168.64.1 > /etc/resolv.conf; sleep 2; "
                 + "ping -c 2 -W 2 192.168.64.1; echo ping_rc=$?", 30),
                ("share", "mkdir -p /mnt/s; mount -t virtiofs s33 /mnt/s; echo mount_rc=$?; ls /mnt/s", 20),
                ("fetch", "sh /mnt/s/fetch.sh \(self.o.flavor) /mnt/s/out; echo script_rc=$?", 2400),
                ("leave", "sync; umount /mnt/s; echo umount_rc=$?", 60),
            ]
            self.run(steps) {
                self.result["fetch_total_s"] = self.seconds()
                let text = (self.result["fetch"] as? String) ?? ""
                self.finish(text.contains("script_rc=0") ? 0 : 4)
            }
        }
    }

    // ---- the end ----------------------------------------------------------

    func finish(_ code: Int32) {
        if finished { return }
        finished = true
        result["notes"] = notes
        result["hidden_all_along"] = hidden()
        result["exit"] = Int(code)
        result["total_s"] = Date().timeIntervalSince(started)
        let write = {
            if let data = try? JSONSerialization.data(
                withJSONObject: self.result, options: [.prettyPrinted, .sortedKeys]) {
                try? data.write(to: self.o.outDir.appendingPathComponent("result.json"))
            }
            exit(code)
        }
        if vm != nil, vm.canStop {
            vm.stop { _ in write() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { write() }
        } else {
            write()
        }
    }
}

let app = NSApplication.shared
let options = parseOptions()
let spike = Spike(options)
app.delegate = spike
app.setActivationPolicy(.accessory)
app.run()
