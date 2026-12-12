// S32: a workspace-like arm64 VM with a display, a keyboard and a pointing
// device, driven without ever showing a window. Three modes:
//
//   input   boot to a root shell on the serial port, load the input modules,
//           send pointer and key events to the hidden view and read what
//           arrives in the guest (raw evdev bytes).
//   frames  the cost of taking frames from the hidden view, still and with
//           the console scrolling.
//   boot    a normal boot (the image's own init) with or without the display;
//           time to the login prompt on the serial port, memory afterwards.
//
// S32 runs the `frames` mode under three main loops (`--loop app | events |
// runloop`) and with the view in an unseen window or in none (`--window yes
// | no`), to learn which of them keeps the picture coming: the helper keeps
// its own main loop today, and design 0024 has to say what it becomes.
//
// Every result goes to <out>/result.json and the raw serial log to
// <out>/serial.log. Nothing is ordered on screen; the process has no Dock
// item and is never activated.

import AppKit
import Foundation
import IOSurface
import Virtualization

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var mode = "input"
    var width = 1024
    var height = 768
    var display = true
    var memoryMiB = 2048
    var cpus = 2
    var seconds = 30.0
    /// S32: which main loop drives the process — `app` (the framework's
    /// own), `events` (ours: take an event, send it, again), `runloop`
    /// (ours: only the run loop, no events taken).
    var loop = "app"
    /// S32: whether the view is put in a window (off the screen, never
    /// shown) or in none at all.
    var inWindow = true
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
    o.mode = v("--mode") ?? "input"
    o.width = Int(v("--width") ?? "1024")!
    o.height = Int(v("--height") ?? "768")!
    o.display = (v("--display") ?? "on") == "on"
    o.memoryMiB = Int(v("--memory-mb") ?? "2048")!
    o.cpus = Int(v("--cpus") ?? "2")!
    o.seconds = Double(v("--seconds") ?? "30")!
    o.loop = v("--loop") ?? "app"
    o.inWindow = (v("--window") ?? "yes") == "yes"
    return o
}

func cpuSeconds() -> Double {
    var usage = rusage()
    getrusage(RUSAGE_SELF, &usage)
    let user = Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1e6
    let sys = Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1e6
    return user + sys
}

func residentBytes() -> UInt64 {
    var info = mach_task_basic_info()
    var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size) / 4
    let kr = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
            task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
        }
    }
    return kr == KERN_SUCCESS ? UInt64(info.resident_size) : 0
}

func median(_ values: [Double]) -> Double {
    if values.isEmpty { return -1 }
    let s = values.sorted()
    return s[s.count / 2]
}

func percentile(_ values: [Double], _ p: Double) -> Double {
    if values.isEmpty { return -1 }
    let s = values.sorted()
    return s[min(s.count - 1, Int(Double(s.count) * p))]
}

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
    var lastSeed: UInt32 = 0

    init(_ options: Options) {
        o = options
        super.init()
    }

    func note(_ text: String) {
        notes.append(text)
        FileHandle.standardError.write("\(text)\n".data(using: .utf8)!)
    }

    // ---- the machine ------------------------------------------------------

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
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

        let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
        boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
        let base = "console=hvc0 root=/dev/vda rw rootfstype=ext4"
        boot.commandLine = o.mode == "boot" ? base : base + " init=/bin/bash"

        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = o.cpus
        config.memorySize = UInt64(o.memoryMiB) * 1024 * 1024
        config.bootLoader = boot
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: o.workDir.appendingPathComponent("disk.img"), readOnly: false)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading, fileHandleForWriting: serialLog)
        config.serialPorts = [serial]
        if o.display {
            let graphics = VZVirtioGraphicsDeviceConfiguration()
            graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(
                widthInPixels: o.width, heightInPixels: o.height)]
            config.graphicsDevices = [graphics]
            config.keyboards = [VZUSBKeyboardConfiguration()]
            config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        }
        try config.validate()
        vm = VZVirtualMachine(configuration: config)

        if o.display {
            let frame = NSRect(x: 0, y: 0, width: o.width, height: o.height)
            let v = VZVirtualMachineView(frame: frame)
            v.virtualMachine = vm
            v.wantsLayer = true
            v.capturesSystemKeys = false
            v.automaticallyReconfiguresDisplay = false
            if o.inWindow {
                let w = NSWindow(
                    contentRect: NSRect(x: -30000, y: -30000, width: o.width, height: o.height),
                    styleMask: [.borderless], backing: .buffered, defer: false)
                w.isReleasedWhenClosed = false
                w.contentView = v
                w.orderOut(nil)
                w.makeFirstResponder(v)
                window = w
            }
            view = v
        }
        result["loop"] = o.loop
        result["in_window"] = o.inWindow
        result["mode"] = o.mode
        result["display"] = o.display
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
                switch self.o.mode {
                case "boot": self.runBoot()
                case "frames": self.afterShell { self.runFrames() }
                default: self.afterShell { self.runInput() }
                }
            }
        }
    }

    func hidden() -> Bool {
        if let w = window, w.isVisible || w.isKeyWindow || NSApp.isActive {
            note("POLICY violation: visible=\(w.isVisible) key=\(w.isKeyWindow) active=\(NSApp.isActive)")
            return false
        }
        return true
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
    func waitSerial(_ pattern: String, from: Int, timeout: Double,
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
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { poll() }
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
        serialWrite("\(command); echo __S29_DONE_\(n)_$?__\n")
        waitSerial("__S29_DONE_\(n)_[0-9]+__", from: from, timeout: timeout) { out in
            if out == nil { self.note("TIMEOUT command \(n): \(command)") }
            then(out)
        }
    }

    func afterShell(_ then: @escaping () -> Void) {
        // The shell prompt of init=/bin/bash.
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 60) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 60 s")
                self.finish(3)
                return
            }
            self.result["shell_after_s"] = Date().timeIntervalSince(self.started)
            let setup = "mount -t proc proc /proc; mount -t sysfs sys /sys; "
                + "mount -t devtmpfs dev /dev; "
                + "modprobe -a hid hid_generic usbhid evdev virtio_gpu; sleep 1"
            self.sh(setup, timeout: 30) { _ in then() }
        }
    }

    // ---- mode: input ------------------------------------------------------

    func runInput() {
        let find = "K=$(grep -l Keyboard /sys/class/input/event*/device/name | head -1 | cut -d/ -f5); "
            + "P=$(grep -l Digitizer /sys/class/input/event*/device/name | head -1 | cut -d/ -f5); "
            + "echo KBD=$K PTR=$P; cat /proc/bus/input/devices"
        sh(find) { out in
            self.result["devices"] = out ?? ""
            let methods = ["view", "window", "app"]
            self.pointerRound(methods, 0) {
                self.keyboardRound {
                    self.finish(0)
                }
            }
        }
    }

    /// Start a reader on a device in the guest, call `events` once it says it
    /// is reading, and give what it read (hex bytes, as `od` prints them).
    func capture(_ deviceVar: String, seconds: Int, events: @escaping () -> Void,
                 then: @escaping (String?) -> Void) {
        commandIndex += 1
        let n = commandIndex
        let from = serialText().utf8.count
        // The quotes keep the typed line from containing the marker itself.
        serialWrite("echo S29_RE''ADY_\(n); timeout \(seconds) cat /dev/input/$\(deviceVar) "
            + "| od -An -v -tx1; echo __S29_DONE_\(n)_$?__\n")
        waitSerial("S29_READY_\(n)", from: from, timeout: 15) { ready in
            guard ready != nil else {
                self.note("reader \(n) did not start")
                then(nil)
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) {
                events()
                self.waitSerial("__S29_DONE_\(n)_[0-9]+__", from: from,
                                timeout: Double(seconds) + 10) { out in
                    then(out)
                }
            }
        }
    }

    func pointerRound(_ methods: [String], _ index: Int, _ then: @escaping () -> Void) {
        if index >= methods.count { then(); return }
        let method = methods[index]
        let w = Double(o.width), h = Double(o.height)
        // Window coordinates: the origin is the bottom-left corner.
        let points: [(Double, Double)] = [
            (1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2), (w / 2, h / 2),
        ]
        result["pointer_points_window_xy"] = points.map { [$0.0, $0.1] }
        capture("P", seconds: 6, events: {
            var delay = 0.0
            for (x, y) in points {
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                    self.mouse(.mouseMoved, x, y, method)
                }
                delay += 0.25
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                self.mouse(.leftMouseDown, w / 2, h / 2, method)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.15) {
                self.mouse(.leftMouseUp, w / 2, h / 2, method)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.4) {
                self.scroll(method)
            }
        }, then: { out in
            self.result["pointer_\(method)"] = out ?? "TIMEOUT"
            _ = self.hidden()
            self.pointerRound(methods, index + 1, then)
        })
    }

    func mouse(_ type: NSEvent.EventType, _ x: Double, _ y: Double, _ method: String) {
        guard let view, let window else { return }
        guard let event = NSEvent.mouseEvent(
            with: type, location: NSPoint(x: x, y: y), modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0,
            clickCount: type == .mouseMoved ? 0 : 1,
            pressure: type == .leftMouseDown ? 1 : 0) else {
            note("could not build a mouse event")
            return
        }
        switch method {
        case "window": window.sendEvent(event)
        case "app": NSApp.sendEvent(event)
        default:
            switch type {
            case .leftMouseDown: view.mouseDown(with: event)
            case .leftMouseUp: view.mouseUp(with: event)
            default: view.mouseMoved(with: event)
            }
        }
    }

    func scroll(_ method: String) {
        guard let view, let window else { return }
        guard let cg = CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1,
                               wheel1: 3, wheel2: 0, wheel3: 0),
              let event = NSEvent(cgEvent: cg) else {
            note("could not build a scroll event")
            return
        }
        switch method {
        case "window": window.sendEvent(event)
        case "app": NSApp.sendEvent(event)
        default: view.scrollWheel(with: event)
        }
    }

    static let line = "Sysemble-_/|~ 09 az AZ"

    func keyboardRound(_ then: @escaping () -> Void) {
        result["keyboard_sent"] = Spike.line
        capture("K", seconds: 8, events: {
            var delay = 0.0
            for ch in Spike.line {
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { self.key(ch) }
                delay += 0.12
            }
        }, then: { out in
            self.result["keyboard"] = out ?? "TIMEOUT"
            then()
        })
    }

    // macOS virtual key codes of an ANSI keyboard.
    static let keyCodes: [Character: (UInt16, Bool)] = {
        var m: [Character: (UInt16, Bool)] = [:]
        let plain: [(Character, UInt16)] = [
            ("a", 0), ("s", 1), ("d", 2), ("f", 3), ("h", 4), ("g", 5), ("z", 6), ("x", 7),
            ("c", 8), ("v", 9), ("b", 11), ("q", 12), ("w", 13), ("e", 14), ("r", 15),
            ("y", 16), ("t", 17), ("1", 18), ("2", 19), ("3", 20), ("4", 21), ("6", 22),
            ("5", 23), ("=", 24), ("9", 25), ("7", 26), ("-", 27), ("8", 28), ("0", 29),
            ("]", 30), ("o", 31), ("u", 32), ("[", 33), ("i", 34), ("p", 35), ("l", 37),
            ("j", 38), ("'", 39), ("k", 40), (";", 41), ("\\", 42), (",", 43), ("/", 44),
            ("n", 45), ("m", 46), (".", 47), (" ", 49), ("`", 50),
        ]
        for (c, code) in plain { m[c] = (code, false) }
        for (c, code) in plain where c.isLetter {
            m[Character(String(c).uppercased())] = (code, true)
        }
        m["_"] = (27, true)
        m["|"] = (42, true)
        m["~"] = (50, true)
        return m
    }()

    func key(_ ch: Character) {
        guard let view, let window, let (code, shift) = Spike.keyCodes[ch] else {
            note("no key code for \(ch)")
            return
        }
        let now = ProcessInfo.processInfo.systemUptime
        func flags(_ on: Bool) {
            if let e = NSEvent.keyEvent(
                with: .flagsChanged, location: .zero, modifierFlags: on ? [.shift] : [],
                timestamp: now, windowNumber: window.windowNumber, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 56) {
                view.flagsChanged(with: e)
            }
        }
        if shift { flags(true) }
        let text = String(ch)
        for type in [NSEvent.EventType.keyDown, NSEvent.EventType.keyUp] {
            if let e = NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: shift ? [.shift] : [],
                timestamp: now, windowNumber: window.windowNumber, context: nil,
                characters: text, charactersIgnoringModifiers: text.lowercased(),
                isARepeat: false, keyCode: code) {
                if type == .keyDown { view.keyDown(with: e) } else { view.keyUp(with: e) }
            }
        }
        if shift { flags(false) }
    }

    // ---- mode: frames -----------------------------------------------------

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
        lastSeed = s.seed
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

    /// Take frames as fast as the main loop allows for `seconds`.
    func measure(_ label: String, seconds: Double, then: @escaping () -> Void) {
        var grabMs: [Double] = []
        var changed = 0
        var last: UInt32? = nil
        var sample: (Data, Int, Int, Int)? = nil
        let begin = Date()
        let cpu0 = cpuSeconds()
        func step() {
            if Date().timeIntervalSince(begin) >= seconds {
                let wall = Date().timeIntervalSince(begin)
                var entry: [String: Any] = [
                    "frames": grabMs.count,
                    "frames_per_s": Double(grabMs.count) / wall,
                    "frames_changed": changed,
                    "grab_ms_median": median(grabMs),
                    "grab_ms_p95": percentile(grabMs, 0.95),
                    "cpu_percent": (cpuSeconds() - cpu0) / wall * 100,
                ]
                if let sample {
                    var encodeMs: [Double] = []
                    var bytes = 0
                    for _ in 0..<10 {
                        let t = Date()
                        if let p = self.png(sample) { bytes = p.count }
                        encodeMs.append(Date().timeIntervalSince(t) * 1000)
                    }
                    entry["png_ms_median"] = median(encodeMs)
                    entry["png_bytes"] = bytes
                    entry["surface"] = "\(sample.1)x\(sample.2)"
                    if let p = self.png(sample) {
                        try? p.write(to: self.o.outDir.appendingPathComponent("frame-\(label).png"))
                    }
                } else {
                    entry["surface"] = "none"
                }
                self.result["frames_\(label)"] = entry
                then()
                return
            }
            let t = Date()
            if let frame = self.grab() {
                grabMs.append(Date().timeIntervalSince(t) * 1000)
                // The surface's seed changes whenever its contents do.
                if self.lastSeed != last { changed += 1; last = self.lastSeed }
                sample = frame
            }
            // Give the main loop a turn: the view only gets new frames there.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.001) { step() }
        }
        step()
    }

    func runFrames() {
        sh("ls -l /dev/fb0 /dev/tty0 2>&1; cat /sys/class/graphics/fb0/virtual_size 2>&1") { out in
            self.result["framebuffer"] = out ?? ""
            self.measure("still", seconds: self.o.seconds) {
                // Keep the console on the display busy.
                self.sh("(while :; do dmesg; done > /dev/tty0 2>/dev/null &) ; echo started") { _ in
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
                        self.measure("scrolling", seconds: self.o.seconds) {
                            self.result["resident_mib"] = Double(residentBytes()) / 1048576
                            _ = self.hidden()
                            self.finish(0)
                        }
                    }
                }
            }
        }
    }

    // ---- mode: boot -------------------------------------------------------

    func runBoot() {
        waitSerial("login: ", from: 0, timeout: 120) { out in
            guard out != nil else {
                self.note("no login prompt within 120 s")
                self.result["login_after_s"] = -1
                self.finish(3)
                return
            }
            self.result["login_after_s"] = Date().timeIntervalSince(self.started)
            DispatchQueue.main.asyncAfter(deadline: .now() + 30) {
                self.result["resident_mib_30s_after_login"] = Double(residentBytes()) / 1048576
                self.finish(0)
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
switch options.loop {
case "events":
    // Our own loop, the way a program that keeps its own main loop does
    // it: the delegate hears of the launch, then events are taken and sent
    // one by one, with a limit on each wait.
    app.finishLaunching()
    while true {
        autoreleasepool {
            if let event = app.nextEvent(
                matching: .any, until: Date(timeIntervalSinceNow: 0.05),
                inMode: .default, dequeue: true)
            {
                app.sendEvent(event)
            }
            app.updateWindows()
        }
    }
case "runloop":
    // Only the run loop is turned, in slices; no event is ever taken. This
    // is what the helper's main loop does today.
    app.finishLaunching()
    while true {
        autoreleasepool {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
        }
    }
default:
    app.run()
}
