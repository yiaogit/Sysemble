// S36 part A: the parts of native-window validation that must not put a
// window on screen.  Nothing here orders a window in, makes it key, activates
// the application, or reads the host clipboard.  The application policy stays
// .accessory.
//
// Usage (the entry script s36.sh builds the program and supplies the dirs):
//   s36 --mode i    --boot text|efi|desktop --image-dir DIR --work-dir DIR \
//       --out DIR [--control-dir DIR --ssh-key FILE]
//   s36 --mode g    --boot text|efi|desktop ...
//   s36 --mode inject --image-dir DIR --work-dir DIR --out DIR --extra-disk FILE
//
// i: put the view in the off-screen borderless placeholder, move it into a
//    hidden titled, resizable window and back, ten round trips, and read the
//    surface after each move.
// g: change the view's size in a hidden window, turn automatic display
//    reconfiguration on and off, and explicitly ask the display for a size;
//    poll the surface and record when and how the guest's picture follows.
// inject: attach a distribution raw disk to our own init=/bin/bash guest and
//    make its hvc0 getty autologin as root, so the EFI boot can reach the
//    distribution console over the serial port.  Only the temporary clone is
//    changed.

import AppKit
import CryptoKit
import Foundation
import IOSurface
import Virtualization

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var mode = "i"
    var boot = "text"
    var extraDisk: URL?
    var controlDir: URL?
    var sshKey: URL?
    var width = 1024
    var height = 768
    var seconds = 1.0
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
    o.mode = v("--mode") ?? "i"
    o.boot = v("--boot") ?? "text"
    if let p = v("--extra-disk") { o.extraDisk = URL(fileURLWithPath: p) }
    if let p = v("--control-dir") { o.controlDir = URL(fileURLWithPath: p) }
    if let p = v("--ssh-key") { o.sshKey = URL(fileURLWithPath: p) }
    o.width = Int(v("--width") ?? "1024")!
    o.height = Int(v("--height") ?? "768")!
    o.seconds = Double(v("--seconds") ?? "1.0")!
    return o
}

func nowNs() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
func ms(_ ns: UInt64) -> Double { Double(ns) / 1_000_000.0 }
func iso(_ date: Date = Date()) -> String {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.string(from: date)
}
func hex(_ data: Data) -> String {
    return data.map { String(format: "%02x", $0) }.joined()
}
func digest(_ data: Data) -> String { hex(Data(SHA256.hash(data: data))) }

final class Spike: NSObject, NSApplicationDelegate {
    let o: Options
    var vm: VZVirtualMachine!
    var view: VZVirtualMachineView!
    var window: NSWindow!
    var altWindow: NSWindow?
    var display: VZGraphicsDisplay?
    var serialIn: FileHandle!
    var serialLogURL: URL!
    var serialLogHandle: FileHandle!
    let serialWriteQueue = DispatchQueue(label: "s36-serial-write")
    var result: [String: Any] = [:]
    var notes: [String] = []
    var commandIndex = 0
    var started = Date()
    var startedNs = nowNs()
    var finished = false

    // i state
    var moves: [[String: Any]] = []
    var moveSamples: [[String: Any]] = []
    var currentStep = -1
    var stepStartNs: UInt64 = 0
    var stepBefore: FramePoint?
    var stepFirst: FramePoint?
    var stepLast: FramePoint?
    var stepSeedPoints: [[String: Any]] = []
    var stepSampleCount = 0
    var stepSurfaceNil = 0
    var stepFirstSurfaceMs: Double?
    var stepTargetIsAlt = false

    // g state
    var gCases: [[String: Any]] = []
    var gCurrentCase: [String: Any]?
    var gCurrentStartNs: UInt64 = 0
    var gLastPoint: FramePoint?
    var gPoints: [[String: Any]] = []
    var gSavedHashes = Set<String>()

    init(_ options: Options) {
        o = options
        super.init()
    }

    func note(_ text: String) {
        let line = "\(iso()) \(text)\n"
        notes.append(line.trimmingCharacters(in: .newlines))
        FileHandle.standardError.write(line.data(using: .utf8)!)
    }

    func after(_ seconds: Double, _ then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { then() }
    }

    func hidden() -> Bool {
        var ok = !NSApp.isActive
        if let w = window, w.isVisible || w.isKeyWindow { ok = false }
        if let w = altWindow, w.isVisible || w.isKeyWindow { ok = false }
        return ok
    }

    func checkHidden(_ where_: String) {
        if !hidden() {
            note("POLICY violation at \(where_): window visible/key or app active")
            result["policy_violations"] = (result["policy_violations"] as? [String] ?? []) + [where_]
        }
    }

    // ---- boot -------------------------------------------------------------

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        let watchdog = o.mode == "inject" ? 240.0 : 900.0
        DispatchQueue.main.asyncAfter(deadline: .now() + watchdog) {
            self.note("watchdog: not finished after \(Int(watchdog)) s")
            self.finish(9)
        }
        do { try startVM() } catch {
            note("FATAL start: \(error)")
            finish(2)
        }
    }

    func startVM() throws {
        try FileManager.default.createDirectory(at: o.outDir, withIntermediateDirectories: true)
        let logURL = o.outDir.appendingPathComponent("serial.log")
        try? FileManager.default.removeItem(at: logURL)
        FileManager.default.createFile(atPath: logURL.path, contents: nil)
        serialLogURL = logURL
        serialLogHandle = try FileHandle(forWritingTo: logURL)
        let pipe = Pipe()
        serialIn = pipe.fileHandleForWriting

        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = 2
        config.memorySize = 2048 * 1024 * 1024
        if o.boot == "efi" {
            let store = try VZEFIVariableStore(
                creatingVariableStoreAt: o.workDir.appendingPathComponent("efi-vars"),
                options: [.allowOverwrite])
            let boot = VZEFIBootLoader()
            boot.variableStore = store
            config.bootLoader = boot
        } else {
            let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
            boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
            if o.boot == "desktop" {
                boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target sysemble.mode=env sysemble.norepo=1 sysemble.display=1"
            } else {
                boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 init=/bin/bash"
            }
            config.bootLoader = boot
        }
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: o.workDir.appendingPathComponent("disk.img"), readOnly: false)
        var storage = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        if let extra = o.extraDisk {
            let e = try VZDiskImageStorageDeviceAttachment(url: extra, readOnly: false)
            storage.append(VZVirtioBlockDeviceConfiguration(attachment: e))
        }
        config.storageDevices = storage
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading, fileHandleForWriting: serialLogHandle)
        config.serialPorts = [serial]

        var shares: [VZDirectorySharingDeviceConfiguration] = []
        let guestShare = o.workDir.appendingPathComponent("share")
        try FileManager.default.createDirectory(at: guestShare, withIntermediateDirectories: true)
        let shareDevice = VZVirtioFileSystemDeviceConfiguration(tag: "s36")
        shareDevice.share = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: guestShare, readOnly: false))
        shares.append(shareDevice)
        if let c = o.controlDir {
            let control = VZVirtioFileSystemDeviceConfiguration(tag: "sysemble-control")
            control.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: c, readOnly: false))
            shares.append(control)
        }
        config.directorySharingDevices = shares

        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(
            widthInPixels: o.width, heightInPixels: o.height)]
        config.graphicsDevices = [graphics]
        config.keyboards = [VZUSBKeyboardConfiguration()]
        config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        if o.boot == "desktop" {
            let card = VZVirtioNetworkDeviceConfiguration()
            card.attachment = VZNATNetworkDeviceAttachment()
            config.networkDevices = [card]
        }
        try config.validate()
        vm = VZVirtualMachine(configuration: config)

        if #available(macOS 14.0, *) {
            display = vm.graphicsDevices.first?.displays.first
        }

        let frame = NSRect(x: 0, y: 0, width: o.width, height: o.height)
        let v = VZVirtualMachineView(frame: frame)
        v.virtualMachine = vm
        v.wantsLayer = true
        v.capturesSystemKeys = false
        v.automaticallyReconfiguresDisplay = false
        let w = NSWindow(contentRect: NSRect(x: -30000, y: -30000,
                                             width: o.width, height: o.height),
                         styleMask: [.borderless], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = v
        w.orderOut(nil)
        w.makeFirstResponder(v)
        view = v
        window = w
        checkHidden("setup")

        result["mode"] = o.mode
        result["boot"] = o.boot
        result["width"] = o.width
        result["height"] = o.height
        result["memory_mib"] = 2048
        result["started_at"] = iso()
        started = Date()
        startedNs = nowNs()
        vm.start { [weak self] outcome in
            guard let self else { return }
            switch outcome {
            case .failure(let error):
                self.note("FATAL vm.start: \(error)")
                self.finish(2)
            case .success:
                self.result["started_after_s"] = ms(nowNs() - self.startedNs) / 1000.0
                if self.o.mode == "inject" { self.runInject() } else { self.runBoot() }
            }
        }
    }

    func runBoot() {
        if o.boot == "desktop" {
            waitReadyFile()
        } else {
            waitSerial("root@[^ ]*:[^\\n]*# ", from: 0, timeout: 120) { out in
                guard out != nil else {
                    self.note("no root prompt on serial within 120 s")
                    self.finish(3)
                    return
                }
                self.result["shell_prompt_s"] = ms(nowNs() - self.startedNs) / 1000.0
                self.setupTextGuest { ok in
                    guard ok else { self.finish(4); return }
                    if self.o.mode == "i" { self.runI() } else { self.runG() }
                }
            }
        }
    }

    func waitReadyFile() {
        guard let c = o.controlDir else { note("desktop boot needs control dir"); finish(2); return }
        let ready = c.appendingPathComponent("ready")
        let deadline = Date().addingTimeInterval(180)
        func poll() {
            if FileManager.default.fileExists(atPath: ready.path) || Date() > deadline {
                if !FileManager.default.fileExists(atPath: ready.path) {
                    self.note("desktop bootstrap did not write ready within 180 s")
                    self.finish(3)
                    return
                }
                self.result["bootstrap_ready_s"] = ms(nowNs() - self.startedNs) / 1000.0
                self.result["bootstrap_ip"] = (try? String(contentsOf: c.appendingPathComponent("ip.txt"))) ?? ""
                self.waitDesktopThenRun()
            } else {
                self.after(0.2) { poll() }
            }
        }
        poll()
    }

    func waitDesktopThenRun() {
        let deadline = Date().addingTimeInterval(120)
        func poll() {
            let up = self.ssh("systemctl is-active sysemble-desktop.service; echo xorg=$(pgrep -c -x Xorg); echo session=$(pgrep -c -x xfce4-session); echo terminal=$(pgrep -c -x xfce4-terminal); cat /sys/class/graphics/fb0/virtual_size 2>&1")
            if up.contains("active") && !up.contains("xorg=0") {
                self.result["desktop_probe"] = up
                self.result["desktop_ready_s"] = ms(nowNs() - self.startedNs) / 1000.0
                self.after(5.0) {
                    self.result["desktop_probe_later"] = self.ssh("cat /sys/class/graphics/fb0/virtual_size 2>&1")
                    if self.o.mode == "i" { self.runI() } else { self.runG() }
                }
                return
            }
            if Date() > deadline {
                self.result["desktop_probe"] = up
                self.note("desktop did not become active within 120 s")
                self.finish(4)
                return
            }
            self.after(1.0) { poll() }
        }
        poll()
    }

    // ---- serial -----------------------------------------------------------

    func serialText() -> String {
        guard let data = try? Data(contentsOf: serialLogURL) else { return "" }
        return String(decoding: data, as: UTF8.self)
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

    func sh(_ command: String, timeout: Double = 20, then: @escaping (String?) -> Void) {
        commandIndex += 1
        let n = commandIndex
        let from = serialText().utf8.count
        serialWrite("\(command); echo __S36_DONE_\(n)_$?__\n")
        waitSerial("__S36_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
                   every: timeout > 60 ? 1.0 : 0.05) { out in
            if out == nil { self.note("TIMEOUT command \(n): \(command)") }
            then(out)
        }
    }

    func run(_ steps: [(String, String, Double)], at index: Int = 0,
             then: @escaping () -> Void) {
        if index >= steps.count { then(); return }
        let (key, command, timeout) = steps[index]
        sh(command, timeout: timeout) { out in
            self.result[key] = out ?? "TIMEOUT"
            self.run(steps, at: index + 1, then: then)
        }
    }

    func setupTextGuest(_ then: @escaping (Bool) -> Void) {
        let steps: [(String, String, Double)] = [
            ("setup",
             "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
             + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
             + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; "
             + "modprobe -a virtiofs virtio_gpu hid hid_generic usbhid evdev 2>/dev/null; sleep 1; "
             + "date -u +%s", 30),
            ("share", "mkdir -p /mnt/s; mount -t virtiofs s36 /mnt/s 2>&1; echo mount_rc=$?; "
             + "ls /sys/class/graphics/fb0 >/dev/null 2>&1; echo fb_rc=$?; "
             + "cat /sys/class/graphics/fb0/virtual_size 2>&1", 20),
        ]
        run(steps) {
            let s = (self.result["share"] as? String) ?? ""
            if !s.contains("mount_rc=0") || !s.contains("fb_rc=0") {
                self.note("guest setup did not get the share or framebuffer")
                then(false); return
            }
            then(true)
        }
    }

    func ssh(_ command: String) -> String {
        guard let key = o.sshKey, let c = o.controlDir,
              let ip = try? String(contentsOf: c.appendingPathComponent("ip.txt")).trimmingCharacters(in: .whitespacesAndNewlines),
              !ip.isEmpty else { return "" }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/ssh")
        p.arguments = ["-i", key.path, "-o", "StrictHostKeyChecking=no",
                       "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
                       "-o", "ConnectTimeout=5", "-o", "BatchMode=yes",
                       "dev@\(ip)", command]
        let out = Pipe()
        let err = Pipe()
        p.standardOutput = out
        p.standardError = err
        do { try p.run() } catch { note("ssh did not start: \(error)"); return "" }
        p.waitUntilExit()
        let a = out.fileHandleForReading.readDataToEndOfFile()
        let b = err.fileHandleForReading.readDataToEndOfFile()
        let text = String(decoding: a, as: UTF8.self) + String(decoding: b, as: UTF8.self)
        return text
    }

    // ---- the surface ------------------------------------------------------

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

    struct FramePoint: Equatable {
        let width: Int
        let height: Int
        let surfaceID: UInt32
        let seed: UInt32
        let bytes: Int
        let hash: String
        let tNs: UInt64
    }

    func grabFrame() -> FramePoint? {
        guard let s = surface() else { return nil }
        guard s.width > 0, s.height > 0 else { return nil }
        s.lock(options: .readOnly, seed: nil)
        do {
            let count = s.bytesPerRow * s.height
            let data = Data(bytes: s.baseAddress, count: count)
            let p = FramePoint(width: s.width, height: s.height,
                               surfaceID: IOSurfaceGetID(s), seed: s.seed,
                               bytes: count, hash: digest(data), tNs: nowNs())
            s.unlock(options: .readOnly, seed: nil)
            return p
        }
    }

    func pngFromCurrent() -> Data? {
        guard let s = surface() else { return nil }
        s.lock(options: .readOnly, seed: nil)
        defer { s.unlock(options: .readOnly, seed: nil) }
        let w = s.width, h = s.height
        let bpr = s.bytesPerRow
        let data = Data(bytes: s.baseAddress, count: bpr * h)
        let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
            | CGBitmapInfo.byteOrder32Little.rawValue)
        guard let provider = CGDataProvider(data: data as CFData),
              let image = CGImage(width: w, height: h, bitsPerComponent: 8,
                                  bitsPerPixel: 32, bytesPerRow: bpr,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: info,
                                  provider: provider, decode: nil, shouldInterpolate: false,
                                  intent: .defaultIntent) else { return nil }
        return NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    }

    func layerTree() -> [[String: Any]] {
        var rows: [[String: Any]] = []
        func walk(_ layer: CALayer?, _ path: String, _ depth: Int) {
            guard let layer, depth < 7 else { return }
            var row: [String: Any] = ["path": path,
                                      "class": String(describing: type(of: layer)),
                                      "frame": NSStringFromRect(layer.frame),
                                      "bounds": NSStringFromRect(layer.bounds)]
            if let s = layer.contents as? IOSurface {
                row["surface_id"] = IOSurfaceGetID(s)
                row["surface_size"] = "\(s.width)x\(s.height)"
            } else if layer.contents != nil {
                row["contents_class"] = String(describing: type(of: layer.contents!))
            }
            if let name = layer.name { row["name"] = name }
            rows.append(row)
            for (i, sub) in (layer.sublayers ?? []).enumerated() {
                walk(sub, path + ".\(i)", depth + 1)
            }
        }
        walk(view.layer, "view.layer", 0)
        return rows
    }

    func savePNG(_ name: String) {
        if let d = pngFromCurrent() {
            try? d.write(to: o.outDir.appendingPathComponent(name))
        } else { note("no PNG for \(name)") }
    }

    // ---- S36 i ------------------------------------------------------------

    func pointDict(_ p: FramePoint, relativeTo t0: UInt64) -> [String: Any] {
        return ["t_ms": ms(p.tNs > t0 ? p.tNs - t0 : 0), "width": p.width,
                "height": p.height, "surface_id": p.surfaceID,
                "seed": p.seed, "bytes": p.bytes, "sha256": p.hash]
    }

    func moveView(to target: NSWindow, label: String) -> Bool {
        if let old = view.window, old !== target {
            // Hand the view over rather than assigning it while the previous
            // window still owns its content view.
            old.contentView = nil
        }
        target.contentView = view
        target.contentView?.frame = NSRect(x: 0, y: 0, width: o.width, height: o.height)
        target.orderOut(nil)
        _ = target.makeFirstResponder(view)
        let ok = view.window === target && view.superview != nil
        if !ok { note("view did not end up in the \(label) window") }
        checkHidden("after move to \(label)")
        if let w = window, w.isVisible || w.isKeyWindow { note("placeholder is visible or key") }
        if let w = altWindow, w.isVisible || w.isKeyWindow { note("alternate is visible or key") }
        return ok
    }

    func runI() {
        let alt = NSWindow(contentRect: NSRect(x: -30000, y: -30000,
                                               width: o.width, height: o.height),
                           styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        alt.isReleasedWhenClosed = false
        alt.title = "S36 hidden move window"
        alt.orderOut(nil)
        altWindow = alt
        result["layer_tree_before"] = layerTree()

        sh("(i=0; while :; do i=$((i+1)); echo S36-i-watch-$i; sleep 0.02; done) >/dev/tty1 2>&1 & echo started",
           timeout: 15) { out in
            guard out?.contains("started") == true else {
                self.note("could not start the console workload")
                self.finish(4); return
            }
            self.after(1.0) { self.startIMove(0) }
        }
    }

    func startIMove(_ n: Int) {
        if n >= 20 {
            result["moves"] = moves
            result["move_samples"] = moveSamples
            self.finish(0)
            return
        }
        stepBefore = grabFrame()
        if stepBefore == nil { note("no surface just before move \(n + 1)") }
        let toAlt = (n % 2 == 0) // 1st move goes to the titled window, 2nd moves back.
        stepTargetIsAlt = toAlt
        stepStartNs = nowNs()
        let target: NSWindow = toAlt ? altWindow! : window!
        let label = toAlt ? "titled-resizable" : "placeholder-borderless"
        let moved = moveView(to: target, label: label)
        stepFirst = nil
        stepLast = nil
        stepSeedPoints = []
        stepSampleCount = 0
        stepSurfaceNil = 0
        stepFirstSurfaceMs = nil
        currentStep = n
        result["last_move_view_holder_ok"] = moved
        sampleI(n, until: stepStartNs + UInt64(o.seconds * 1_000_000_000))
    }

    func sampleI(_ n: Int, until: UInt64) {
        let t = nowNs()
        stepSampleCount += 1
        if let p = grabFrame() {
            if stepFirst == nil { stepFirst = p; stepFirstSurfaceMs = ms(p.tNs - stepStartNs) }
            if stepLast != p {
                if stepLast == nil || stepLast!.seed != p.seed || stepLast!.surfaceID != p.surfaceID
                    || stepLast!.width != p.width || stepLast!.height != p.height {
                    var d = pointDict(p, relativeTo: stepStartNs)
                    d["sample"] = stepSampleCount
                    stepSeedPoints.append(d)
                }
            }
            stepLast = p
        } else {
            stepSurfaceNil += 1
        }
        if t < until {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.002) { self.sampleI(n, until: until) }
        } else {
            finishIMove(n)
        }
    }

    func finishIMove(_ n: Int) {
        var rec: [String: Any] = [
            "n": n + 1,
            "to": stepTargetIsAlt ? "titled-resizable" : "placeholder-borderless",
            "at_s": ms(stepStartNs - startedNs) / 1000.0,
            "sample_count": stepSampleCount,
            "surface_nil_samples": stepSurfaceNil,
            "target_window_visible": (stepTargetIsAlt ? altWindow!.isVisible : window.isVisible),
            "target_window_is_key": (stepTargetIsAlt ? altWindow!.isKeyWindow : window.isKeyWindow),
            "app_is_active": NSApp.isActive,
        ]
        if let f = stepFirst {
            rec["first_surface_ms"] = stepFirstSurfaceMs ?? -1
            rec["width"] = f.width
            rec["height"] = f.height
            var before: [String: Any] = [:]
            if let b = stepBefore {
                before = ["width": b.width, "height": b.height, "surface_id": b.surfaceID,
                          "seed": b.seed, "sha256": b.hash]
                rec["surface_id_same_as_before"] = b.surfaceID == f.surfaceID
                rec["seed_before"] = b.seed
                rec["seed_first_after"] = f.seed
                rec["seed_delta_from_before"] = Int64(f.seed) - Int64(b.seed)
                rec["first_after_not_older"] = f.seed >= b.seed
            }
            rec["before"] = before
            rec["seed_points"] = stepSeedPoints
            rec["distinct_seed_points"] = stepSeedPoints.count
            rec["distinct_content_hashes"] = Set(stepSeedPoints.compactMap { $0["sha256"] as? String }).count
            let seeds = stepSeedPoints.compactMap { $0["seed"] as? UInt32 }.map(Int64.init)
            rec["seed_nondecreasing"] = zip(seeds, seeds.dropFirst()).allSatisfy { $0 <= $1 }
            rec["content_changed"] = Set(stepSeedPoints.compactMap { $0["sha256"] as? String }).count > 1
        } else {
            rec["width"] = NSNumber(value: 0)
            rec["height"] = NSNumber(value: 0)
            rec["surface_missing"] = true
        }
        moves.append(rec)
        if let p = stepLast { moveSamples.append(pointDict(p, relativeTo: stepStartNs)) }
        if n == 0 { result["layer_tree_after_move_1"] = layerTree() }
        savePNG(String(format: "s36-i-move-%02d.png", n + 1))
        after(0.05) { self.startIMove(n + 1) }
    }

    // ---- S36 g ------------------------------------------------------------

    func recordGCase(_ name: String, action: @escaping () -> Void, wait: Double = 3.0) {
        var c: [String: Any] = ["name": name, "wait_s": wait]
        c["auto_before"] = view.automaticallyReconfiguresDisplay
        c["view_frame_before"] = [view.frame.width, view.frame.height]
        c["window_content_before"] = [window.contentLayoutRect.width,
                                      window.contentLayoutRect.height]
        savePNG("s36-g-\(name)-before.png")
        let before = grabFrame()
        c["before"] = before.map { ["width": $0.width, "height": $0.height,
                                    "surface_id": $0.surfaceID, "seed": $0.seed,
                                    "sha256": $0.hash] } ?? [:]
        if let d = display {
            c["display_size_before"] = ["width": d.sizeInPixels.width,
                                        "height": d.sizeInPixels.height]
        }
        gPoints = []
        gLastPoint = before
        gCurrentStartNs = nowNs()
        gCurrentCase = c
        c["at_s"] = ms(gCurrentStartNs - startedNs) / 1000.0
        action()
        c["auto_after"] = view.automaticallyReconfiguresDisplay
        c["view_frame_after"] = [view.frame.width, view.frame.height]
        c["window_content_after"] = [window.contentLayoutRect.width,
                                     window.contentLayoutRect.height]
        gCurrentCase = c
        pollG(until: gCurrentStartNs + UInt64(wait * 1_000_000_000))
    }

    func pollG(until: UInt64) {
        var c = gCurrentCase!
        if let p = grabFrame() {
            if gLastPoint == nil || p.seed != gLastPoint!.seed || p.surfaceID != gLastPoint!.surfaceID
                || p.width != gLastPoint!.width || p.height != gLastPoint!.height {
                var d = pointDict(p, relativeTo: gCurrentStartNs)
                d["elapsed_ms"] = ms(p.tNs - gCurrentStartNs)
                gPoints.append(d)
                if gSavedHashes.insert(p.hash).inserted {
                    savePNG("s36-g-\(c["name"] as! String)-frame-\(gPoints.count).png")
                }
                gLastPoint = p
            }
        }
        if nowNs() < until {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.005) { self.pollG(until: until) }
        } else {
            c["points"] = gPoints
            c["last"] = gLastPoint.map { ["width": $0.width, "height": $0.height,
                                          "surface_id": $0.surfaceID, "seed": $0.seed,
                                          "sha256": $0.hash] } ?? [:]
            if let d = display {
                c["display_size_after"] = ["width": d.sizeInPixels.width,
                                           "height": d.sizeInPixels.height]
            }
            if let f = gLastPoint {
                c["width_after"] = f.width
                c["height_after"] = f.height
            }
            c["layer_tree_after"] = layerTree()
            gCases.append(c)
            gCurrentCase = nil
            self.probeG(gCases.count - 1) { self.continueG(after: self.gCases.count - 1) }
        }
    }

    func probeG(_ index: Int, then: @escaping () -> Void) {
        func store(_ text: String) {
            var c = gCases[index]
            c["guest_probe"] = text
            gCases[index] = c
        }
        if o.boot == "desktop" {
            let text = ssh("echo virtual_size=$(cat /sys/class/graphics/fb0/virtual_size 2>&1); "
                + "echo which_xrandr=$(command -v xrandr); echo which_xdpyinfo=$(command -v xdpyinfo); "
                + "echo xauth=$(ls -l $HOME/.Xauthority 2>&1); "
                + "DISPLAY=:0 xrandr --query 2>&1 | head -30; "
                + "DISPLAY=:0 xdpyinfo 2>&1 | grep -E 'dimensions|depth of root' | head -3")
            store(text)
            then()
        } else {
            sh("printf 'virtual_size='; cat /sys/class/graphics/fb0/virtual_size 2>&1; echo; "
                + "echo drm_modes:; cat /sys/class/drm/card0-Virtual-1/modes 2>/dev/null | head -20",
               timeout: 10) { out in
                store(out ?? "TIMEOUT")
                then()
            }
        }
    }

    func setViewSize(_ width: Int, _ height: Int) {
        window.setContentSize(NSSize(width: width, height: height))
        view.frame = NSRect(x: 0, y: 0, width: width, height: height)
        window.contentView?.layoutSubtreeIfNeeded()
    }

    func explicitReconfigure(_ width: Int, _ height: Int) {
        guard let d = display else { note("no VZGraphicsDisplay object"); return }
        do {
            try d.reconfigure(sizeInPixels: CGSize(width: width, height: height))
            note("display.reconfigure(\(width)x\(height)) returned")
        } catch {
            note("display.reconfigure(\(width)x\(height)) failed: \(error)")
        }
    }

    var gPlan: [(String, Double, () -> Void)] = []
    var gIndex = 0

    func runG() {
        // The cases run on the main queue, one after the other.  Each starts
        // from the 1024 x 768 baseline.
        gCases = []
        gIndex = 0
        let plan: [(String, Double, () -> Void)] = [
            ("auto-on-view-800x540",
             3.0, { self.view.automaticallyReconfiguresDisplay = true
                    self.setViewSize(800, 540) }),
            ("auto-on-view-back-1024x768",
             3.0, { self.setViewSize(1024, 768) }),
            ("auto-off-and-explicit-baseline-1024x768",
             2.0, { self.view.automaticallyReconfiguresDisplay = false
                    self.explicitReconfigure(1024, 768) }),
            ("auto-off-view-800x600",
             3.0, { self.setViewSize(800, 600) }),
            ("auto-off-view-back-1024x768",
             1.5, { self.setViewSize(1024, 768) }),
            ("explicit-reconfigure-800x600",
             3.0, { self.explicitReconfigure(800, 600) }),
            ("explicit-reconfigure-back-1024x768",
             3.0, { self.explicitReconfigure(1024, 768) }),
        ]
        gPlan = plan
        after(0.5) { self.runGStep() }
    }

    func runGStep() {
        if gIndex >= gPlan.count {
            result["g_cases"] = gCases
            result["final_frame"] = grabFrame().map { ["width": $0.width, "height": $0.height] } ?? [:]
            finish(0)
            return
        }
        let (name, wait, action) = gPlan[gIndex]
        recordGCase(name, action: action, wait: wait)
    }

    func continueG(after index: Int) {
        gIndex = index + 1
        after(0.3) { self.runGStep() }
    }

    // ---- inject -----------------------------------------------------------

    func runInject() {
        let steps: [(String, String, Double)] = [
            ("setup",
             "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
             + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
             + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; sleep 1; "
             + "ls -l /dev/vd* 2>&1; cat /proc/partitions 2>&1", 20),
            ("inject",
             "for p in /dev/vdb*; do t=$(blkid -s TYPE -o value $p 2>/dev/null); echo \"$p:$t\"; "
             + "if [ \"$t\" = ext4 ]; then mkdir -p /mnt/dist; if mount $p /mnt/dist 2>/dev/null; then "
             + "if [ -f /mnt/dist/etc/os-release ]; then echo ROOT=$p; "
             + "d=/mnt/dist/etc/systemd/system/serial-getty@hvc0.service.d; mkdir -p $d; "
             + "printf '[Service]\\nExecStart=\\nExecStart=-/sbin/agetty --autologin root --noclear %%I 115200 vt220\\n' > $d/autologin.conf; "
             + "cat $d/autologin.conf; sync; umount /mnt/dist; echo INJECT_OK; break; "
             + "fi; umount /mnt/dist; fi; fi; done", 30),
        ]
        run(steps) { [weak self] in
            guard let self else { return }
            let s = (self.result["inject"] as? String) ?? ""
            self.result["injected"] = s.contains("INJECT_OK")
            self.finish(s.contains("INJECT_OK") ? 0 : 4)
        }
    }

    // ---- the end ----------------------------------------------------------

    func finish(_ code: Int32) {
        if finished { return }
        finished = true
        result["notes"] = notes
        result["hidden_all_along"] = hidden()
        result["app_activation_policy"] = NSApp.activationPolicy() == .accessory ? "accessory" : "other"
        result["exit"] = Int(code)
        result["total_s"] = ms(nowNs() - startedNs) / 1000.0
        result["finished_at"] = iso()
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
        } else { write() }
    }
}

let app = NSApplication.shared
let options = parseOptions()
let spike = Spike(options)
app.delegate = spike
app.setActivationPolicy(.accessory)
app.run()
