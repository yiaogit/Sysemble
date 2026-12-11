// S30: a desktop in a workspace-like arm64 VM. Two modes:
//
//   install  boot a clone of the base image to a root shell on the serial
//            port (init=/bin/bash) with a NAT network card and one shared
//            directory, and run guest/install.sh from that directory: it
//            installs a minimal desktop from the distribution's own package
//            source and sets it up to start on boot. The disk is the result.
//   desktop  boot such a disk normally with a display, a keyboard and a
//            pointing device (no network), never showing a window, and
//            measure: time to the desktop, memory, how often the picture
//            changes, whether typed keys and pointer events arrive.
//            --workload <command> is what gets typed into the terminal for
//            the last measurement (default "yes": every line is the same, so
//            the picture hardly changes; "seq 1 99999999" changes every line).
//
//   window   the same disk and devices as `desktop`, but in a visible window
//            that a person uses with the real keyboard and mouse; the
//            program only counts how often the picture changes. Ends when
//            the window is closed.
//
// Every result goes to <out>/result.json, frames to <out>/frame-*.png and the
// raw serial log to <out>/serial.log. Except in `window` mode nothing is
// ordered on screen: the process has no Dock item and is never activated.

import AppKit
import Foundation
import IOSurface
import Virtualization

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var mode = "desktop"
    var variant = "xfce"
    var width = 1920
    var height = 1080
    var memoryMiB = 2048
    var cpus = 2
    var quick = false
    var workload = "yes"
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
    o.mode = v("--mode") ?? "desktop"
    o.variant = v("--variant") ?? "xfce"
    o.width = Int(v("--width") ?? "1920")!
    o.height = Int(v("--height") ?? "1080")!
    o.memoryMiB = Int(v("--memory-mb") ?? "2048")!
    o.cpus = Int(v("--cpus") ?? "2")!
    o.quick = a.contains("--quick")
    o.workload = v("--workload") ?? "yes"
    return o
}

func cpuSeconds() -> Double {
    var usage = rusage()
    getrusage(RUSAGE_SELF, &usage)
    let user = Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1e6
    let sys = Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1e6
    return user + sys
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

/// The host's processes that run virtual machines: "pid rss time command".
func vmProcesses() -> [String] {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/ps")
    process.arguments = ["-axo", "pid=,rss=,time=,comm="]
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = FileHandle.nullDevice
    do { try process.run() } catch { return ["ps did not run: \(error)"] }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    return String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
        .filter { $0.contains("Virtualization.VirtualMachine") }
}

final class Spike: NSObject, NSApplicationDelegate, NSWindowDelegate {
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
        NSApp.setActivationPolicy(o.mode == "window" ? .regular : .accessory)
        let limit = o.mode == "install" ? 3600.0 : (o.mode == "window" ? 1800.0 : 600.0)
        DispatchQueue.main.asyncAfter(deadline: .now() + limit) {
            self.note("watchdog: not finished after \(Int(limit)) s")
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
        let install = o.mode == "install"
        let visible = o.mode == "window"

        let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
        boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
        let base = "console=hvc0 root=/dev/vda rw rootfstype=ext4"
        boot.commandLine = install
            ? base + " init=/bin/bash" : base + " systemd.unit=multi-user.target"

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
        if install {
            let share = VZVirtioFileSystemDeviceConfiguration(tag: "s30")
            share.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: shareURL, readOnly: false))
            config.directorySharingDevices = [share]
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

        if !install {
            let frame = NSRect(x: 0, y: 0, width: o.width, height: o.height)
            let v = VZVirtualMachineView(frame: frame)
            v.virtualMachine = vm
            v.wantsLayer = true
            v.capturesSystemKeys = visible
            v.automaticallyReconfiguresDisplay = false
            let w = NSWindow(
                contentRect: NSRect(x: visible ? 0 : -30000, y: visible ? 0 : -30000,
                                    width: o.width, height: o.height),
                styleMask: visible ? [.titled, .closable, .miniaturizable] : [.borderless],
                backing: .buffered, defer: false)
            w.isReleasedWhenClosed = false
            w.contentView = v
            if visible {
                w.title = "S30 desktop: close this window to finish"
                w.delegate = self
                w.center()
                w.makeKeyAndOrderFront(nil)
                NSApp.activate(ignoringOtherApps: true)
            } else {
                w.orderOut(nil)
            }
            w.makeFirstResponder(v)
            view = v
            window = w
        }
        result["mode"] = o.mode
        result["variant"] = o.variant
        result["width"] = o.width
        result["height"] = o.height
        result["memory_mib"] = o.memoryMiB
        result["quick"] = o.quick
        started = Date()
        vm.start { [weak self] outcome in
            guard let self else { return }
            switch outcome {
            case .failure(let error):
                self.note("FATAL vm.start: \(error)")
                self.finish(2)
            case .success:
                if install {
                    self.runInstall()
                } else if visible {
                    self.runWindow()
                } else {
                    self.runDesktop()
                }
            }
        }
    }

    func windowWillClose(_ notification: Notification) {
        finish(0)
    }

    func hidden() -> Bool {
        if o.mode == "window" { return false }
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
        serialWrite("\(command); echo __S30_DONE_\(n)_$?__\n")
        waitSerial("__S30_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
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

    // ---- mode: install ----------------------------------------------------

    func runInstall() {
        // The shell prompt of init=/bin/bash.
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 60) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 60 s")
                self.finish(3)
                return
            }
            let steps: [(String, String, Double)] = [
                ("setup",
                 "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
                 + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
                 + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; "
                 + "modprobe -a virtio_net virtiofs; sleep 1; date", 30),
                ("net",
                 "IF=$(ls /sys/class/net | grep -v '^lo$' | head -1); ip link set lo up; "
                 + "ip link set $IF up; ip addr add 192.168.64.232/24 dev $IF; "
                 + "ip route add default via 192.168.64.1; "
                 + "cp -P /etc/resolv.conf /root/s30-resolv.orig; rm -f /etc/resolv.conf; "
                 + "echo nameserver 192.168.64.1 > /etc/resolv.conf; sleep 2; "
                 + "ping -c 2 -W 2 192.168.64.1; echo ping_rc=$?", 30),
                ("share", "mkdir -p /mnt/s; mount -t virtiofs s30 /mnt/s; echo mount_rc=$?; ls /mnt/s", 20),
                ("install", "sh /mnt/s/install.sh \(self.o.variant) /mnt/s/out; echo script_rc=$?", 3000),
                ("seal",
                 "rm -f /etc/resolv.conf; cp -P /root/s30-resolv.orig /etc/resolv.conf; "
                 + "rm -f /root/s30-resolv.orig; umount /mnt/s; sync; mount -o remount,ro /; "
                 + "echo ro_rc=$?", 60),
            ]
            self.run(steps) {
                self.result["install_total_s"] = Date().timeIntervalSince(self.started)
                let text = (self.result["install"] as? String) ?? ""
                self.finish(text.contains("script_rc=0") ? 0 : 4)
            }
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

    /// Watch the picture for `seconds`: how often it changes (the surface's
    /// seed, looked at every 2 ms) and what copying a frame 30 times a second
    /// costs.
    func watch(_ label: String, seconds: Double, then: @escaping () -> Void) {
        var grabMs: [Double] = []
        var changes = 0
        var last: UInt32? = nil
        var lastGrab = Date.distantPast
        let begin = Date()
        let cpu0 = cpuSeconds()
        let vms0 = vmProcesses()
        func step() {
            let now = Date()
            if now.timeIntervalSince(begin) >= seconds {
                let wall = now.timeIntervalSince(begin)
                let s = self.surface()
                self.result["watch_\(label)"] = [
                    "seconds": wall,
                    "changes": changes,
                    "changes_per_s": Double(changes) / wall,
                    "grabs": grabMs.count,
                    "grab_ms_median": median(grabMs),
                    "grab_ms_p95": percentile(grabMs, 0.95),
                    "cpu_percent_this_process": (cpuSeconds() - cpu0) / wall * 100,
                    "surface": s.map { "\($0.width)x\($0.height)" } ?? "none",
                    "vm_processes_before": vms0,
                    "vm_processes_after": vmProcesses(),
                    "report": self.lastReport(),
                ] as [String: Any]
                then()
                return
            }
            if let seed = self.surface()?.seed, seed != last {
                if last != nil { changes += 1 }
                last = seed
            }
            if now.timeIntervalSince(lastGrab) >= 1.0 / 30 {
                lastGrab = now
                let t = Date()
                if self.grab() != nil { grabMs.append(Date().timeIntervalSince(t) * 1000) }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.002) { step() }
        }
        step()
    }

    func mouse(_ type: NSEvent.EventType, _ x: Double, _ y: Double) {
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
        switch type {
        case .leftMouseDown: view.mouseDown(with: event)
        case .leftMouseUp: view.mouseUp(with: event)
        default: view.mouseMoved(with: event)
        }
    }

    /// A point given from the top left of the guest's screen, as the window
    /// counts it (from the bottom left).
    func moveTo(_ x: Double, _ yFromTop: Double) {
        mouse(.mouseMoved, x, Double(o.height) - yFromTop)
    }

    func click(_ x: Double, _ yFromTop: Double) {
        let y = Double(o.height) - yFromTop
        mouse(.mouseMoved, x, y)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { self.mouse(.leftMouseDown, x, y) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { self.mouse(.leftMouseUp, x, y) }
    }

    // macOS virtual key codes of an ANSI keyboard; only keys that need no
    // modifier (S29: a synthetic shift does not reach the guest).
    static let keyCodes: [Character: UInt16] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
        "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
        "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
        "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
        "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47,
        " ": 49, "`": 50, "\n": 36, "\u{1b}": 53,
    ]

    func key(_ ch: Character) {
        guard let view, let window, let code = Spike.keyCodes[ch] else {
            note("no key code for \(ch)")
            return
        }
        let now = ProcessInfo.processInfo.systemUptime
        let text = String(ch)
        for type in [NSEvent.EventType.keyDown, NSEvent.EventType.keyUp] {
            if let e = NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: [],
                timestamp: now, windowNumber: window.windowNumber, context: nil,
                characters: text, charactersIgnoringModifiers: text,
                isARepeat: false, keyCode: code) {
                if type == .keyDown { view.keyDown(with: e) } else { view.keyUp(with: e) }
            }
        }
    }

    func typeText(_ text: String, then: @escaping () -> Void) {
        var delay = 0.0
        for ch in text {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { self.key(ch) }
            delay += 0.08
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.3) { then() }
    }

    // ---- what the guest reports on the serial port ------------------------

    /// The last complete "S30R key=value ..." line.
    func lastReport() -> [String: String] {
        let lines = serialText().components(separatedBy: "\n").dropLast()
        guard let line = lines.last(where: { $0.contains("S30R ") }),
              let range = line.range(of: "S30R ") else { return [:] }
        var report: [String: String] = [:]
        for part in line[range.upperBound...].split(separator: " ") {
            let pair = part.split(separator: "=", maxSplits: 1)
            if pair.count == 2 {
                report[String(pair[0])] = String(pair[1]).trimmingCharacters(in: .whitespacesAndNewlines)
            }
        }
        return report
    }

    /// Seconds since the start when the report first satisfies `test`; nil on
    /// timeout.
    func waitReport(timeout: Double, _ test: @escaping ([String: String]) -> Bool,
                    then: @escaping (Double?) -> Void) {
        let deadline = Date().addingTimeInterval(timeout)
        func poll() {
            if test(self.lastReport()) {
                then(Date().timeIntervalSince(self.started))
            } else if Date() > deadline {
                then(nil)
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { poll() }
            }
        }
        poll()
    }

    func after(_ seconds: Double, _ then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { then() }
    }

    // ---- mode: desktop ----------------------------------------------------

    func runDesktop() {
        waitReport(timeout: 120, { $0["up"] != nil }) { first in
            self.result["first_report_s"] = first ?? -1
            self.waitReport(timeout: 120, { ($0["xorg"] ?? "0") != "0" }) { xorg in
                self.result["xorg_after_s"] = xorg ?? -1
                self.waitReport(timeout: 120, { ($0["term"] ?? "0") != "0" }) { term in
                    self.result["terminal_after_s"] = term ?? -1
                    guard term != nil else {
                        self.note("the desktop did not come up (see serial.log)")
                        self.saveFrame("failed")
                        self.finish(3)
                        return
                    }
                    self.after(6) {
                        self.saveFrame("desktop")
                        self.result["report_at_desktop"] = self.lastReport()
                        if self.o.quick {
                            self.finish(0)
                        } else {
                            self.idle()
                        }
                    }
                }
            }
        }
    }

    func idle() {
        watch("idle", seconds: 60) {
            self.keyboard()
        }
    }

    func keyboard() {
        typeText("touch /tmp/s30ok\n") {
            self.waitReport(timeout: 15, { $0["ok"] == "1" }) { ok in
                self.result["keyboard_ok"] = ok != nil
                self.saveFrame("typed")
                self.pointer()
            }
        }
    }

    func pointer() {
        let cx = Double(o.width) / 2, cy = Double(o.height) / 2
        moveTo(cx, cy)
        after(5) {
            self.result["pointer_center"] = [
                "sent": "x:\(Int(cx)),y:\(Int(cy))", "guest": self.lastReport()["mouse"] ?? "",
            ]
            self.moveTo(200, 300)
            self.after(5) {
                self.result["pointer_200_300"] = [
                    "sent": "x:200,y:300", "guest": self.lastReport()["mouse"] ?? "",
                ]
                // The menu button of the panel: top left in XFCE, bottom left in IceWM.
                if self.o.variant == "xfce" {
                    self.click(40, 14)
                } else {
                    self.click(24, Double(self.o.height) - 12)
                }
                self.after(3) {
                    self.saveFrame("menu")
                    self.key("\u{1b}")
                    self.after(2) { self.scrolling() }
                }
            }
        }
    }

    func scrolling() {
        result["workload"] = o.workload
        typeText(o.workload + "\n") {
            self.after(2) {
                self.watch("scrolling", seconds: 20) {
                    self.saveFrame("scrolling")
                    self.finish(0)
                }
            }
        }
    }

    // ---- mode: window -----------------------------------------------------

    /// A person uses the desktop; every 5 s note how often the picture changed.
    func runWindow() {
        print("The desktop appears in the window in a few seconds. Try the keyboard (capitals and "
            + "symbols too), run `seq 1 999999` in the terminal, move the terminal window around. "
            + "Close the window to finish.")
        var samples: [[String: Any]] = []
        var changes = 0
        var last: UInt32? = nil
        var since = Date()
        func step() {
            if self.finished { return }
            if let seed = self.surface()?.seed, seed != last {
                if last != nil { changes += 1 }
                last = seed
            }
            let now = Date()
            if now.timeIntervalSince(since) >= 5 {
                samples.append([
                    "t": now.timeIntervalSince(self.started),
                    "changes_per_s": Double(changes) / now.timeIntervalSince(since),
                    "report": self.lastReport(),
                    "vm_processes": vmProcesses(),
                ])
                self.result["window_samples"] = samples
                changes = 0
                since = now
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.002) { step() }
        }
        step()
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
app.setActivationPolicy(options.mode == "window" ? .regular : .accessory)
app.run()
