// S31: save a running workspace-like arm64 VM with its memory to a file and
// restore it, with the same devices as the real helper (disk, two shared
// directories, a NAT network card, a serial port, an entropy source) and
// optionally a display. Three modes:
//
//   roundtrip  boot to a root shell on the serial port, start a counter,
//              pause, save, stop; wait; build a new machine in the same
//              process, restore, resume, and look at what survived.
//   save       the first half, then exit (the state stays in the work dir).
//   restore    the second half in a fresh process, from what `save` left.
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
    var mode = "roundtrip"
    var width = 1024
    var height = 768
    var display = false
    var shares = true
    var net = true
    var memoryMiB = 2048
    var cpus = 2
    var gap = 20.0
    var stateDir: URL?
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
    o.mode = v("--mode") ?? "roundtrip"
    o.width = Int(v("--width") ?? "1024")!
    o.height = Int(v("--height") ?? "768")!
    o.display = (v("--display") ?? "off") == "on"
    o.shares = (v("--shares") ?? "on") == "on"
    o.net = (v("--net") ?? "on") == "on"
    o.memoryMiB = Int(v("--memory-mb") ?? "2048")!
    o.cpus = Int(v("--cpus") ?? "2")!
    o.gap = Double(v("--gap") ?? "20")!
    if let dir = v("--state-dir") { o.stateDir = URL(fileURLWithPath: dir) }
    return o
}

/// Is this process inside a sandbox? nil when it cannot be told.
func sandboxed() -> Bool? {
    typealias Check = @convention(c) (pid_t, UnsafePointer<CChar>?, Int32) -> Int32
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "sandbox_check") else {
        return nil
    }
    let check = unsafeBitCast(symbol, to: Check.self)
    return check(getpid(), nil, 0) != 0
}

func detail(_ error: Error) -> String {
    let e = error as NSError
    return "\(e.domain) \(e.code) \(e.userInfo)"
}

func problem(_ text: String) -> NSError {
    NSError(domain: "s31", code: 1, userInfo: [NSLocalizedDescriptionKey: text])
}

final class Spike: NSObject, NSApplicationDelegate {
    var o: Options
    var vm: VZVirtualMachine!
    var view: VZVirtualMachineView?
    var window: NSWindow?
    var serialIn: FileHandle!
    var serialLogURL: URL!
    let writeQueue = DispatchQueue(label: "serial-write")
    var result: [String: Any] = [:]
    var before: [String: Any] = [:]
    var after: [String: Any] = [:]
    var notes: [String] = []
    var commandIndex = 0
    var started = Date()
    var finished = false
    var machineID = Data()
    var mac = ""
    var savedEpoch: Double?

    /// The saved state, by the real path of its directory (no symbolic links).
    var stateURL: URL {
        let dir = o.stateDir ?? o.workDir
        var buffer = [CChar](repeating: 0, count: Int(PATH_MAX))
        let real = realpath(dir.path, &buffer) != nil ? String(cString: buffer) : dir.path
        return URL(fileURLWithPath: real).appendingPathComponent("state.vzvmsave")
    }
    var metaURL: URL { o.workDir.appendingPathComponent("meta.json") }
    var shareA: URL { o.workDir.appendingPathComponent("share-a") }
    var shareB: URL { o.workDir.appendingPathComponent("share-b") }
    /// Markers of the two processes of a cross-process run must not collide.
    var tag: String { o.mode == "restore" ? "b" : "a" }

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
        DispatchQueue.main.asyncAfter(deadline: .now() + 420) {
            self.note("watchdog: not finished after 420 s")
            self.finish(9)
        }
        do {
            try FileManager.default.createDirectory(at: o.outDir, withIntermediateDirectories: true)
            serialLogURL = o.outDir.appendingPathComponent("serial.log")
            FileManager.default.createFile(atPath: serialLogURL.path, contents: nil)
            if o.mode == "restore" {
                try loadMeta()
                result["same_process"] = false
                restore()
                return
            }
            machineID = VZGenericMachineIdentifier().dataRepresentation
            mac = VZMACAddress.randomLocallyAdministered().string
            try FileManager.default.createDirectory(at: shareA, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: shareB, withIntermediateDirectories: true)
            try "from the host\n".write(
                to: shareB.appendingPathComponent("host.txt"), atomically: true, encoding: .utf8)
            try makeVM()
            started = Date()
            vm.start { [weak self] outcome in
                guard let self else { return }
                switch outcome {
                case .failure(let error):
                    self.note("FATAL vm.start: \(error)")
                    self.finish(2)
                case .success:
                    self.afterShell { self.prepare() }
                }
            }
        } catch {
            note("FATAL start: \(error)")
            finish(2)
        }
    }

    /// A new machine object with the same identity and devices every time:
    /// a saved state can only be restored into an identical configuration.
    func makeVM() throws {
        let pipe = Pipe()
        serialIn = pipe.fileHandleForWriting
        let serialLog = try FileHandle(forWritingTo: serialLogURL)
        serialLog.seekToEndOfFile()

        let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
        boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
        boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 init=/bin/bash"

        let config = VZVirtualMachineConfiguration()
        let platform = VZGenericPlatformConfiguration()
        guard let identifier = VZGenericMachineIdentifier(dataRepresentation: machineID) else {
            throw problem("the machine identifier does not parse")
        }
        platform.machineIdentifier = identifier
        config.platform = platform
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
        if o.shares {
            let a = VZVirtioFileSystemDeviceConfiguration(tag: "s31a")
            a.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: shareA, readOnly: false))
            let b = VZVirtioFileSystemDeviceConfiguration(tag: "s31b")
            b.share = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: shareB, readOnly: true))
            config.directorySharingDevices = [a, b]
        }
        if o.net {
            let card = VZVirtioNetworkDeviceConfiguration()
            card.attachment = VZNATNetworkDeviceAttachment()
            guard let address = VZMACAddress(string: mac) else {
                throw problem("the MAC address does not parse")
            }
            card.macAddress = address
            config.networkDevices = [card]
        }
        if o.display {
            let graphics = VZVirtioGraphicsDeviceConfiguration()
            graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(
                widthInPixels: o.width, heightInPixels: o.height)]
            config.graphicsDevices = [graphics]
            config.keyboards = [VZUSBKeyboardConfiguration()]
            config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        }
        try config.validate()
        do {
            try config.validateSaveRestoreSupport()
            result["validate_save_restore"] = "supported"
        } catch {
            result["validate_save_restore"] = "not supported: \(error)"
        }
        vm = VZVirtualMachine(configuration: config)

        if o.display {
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
            view = v
            window = w
        }
        result["mode"] = o.mode
        result["display"] = o.display
        result["shares"] = o.shares
        result["net"] = o.net
        result["width"] = o.width
        result["height"] = o.height
        result["memory_mib"] = o.memoryMiB
        result["sandboxed"] = sandboxed().map { $0 ? "yes" : "no" } ?? "unknown"
        result["system"] = ProcessInfo.processInfo.operatingSystemVersionString
        result["state_path"] = stateURL.path
    }

    func hidden() -> Bool {
        if let w = window, w.isVisible || w.isKeyWindow || NSApp.isActive {
            note("POLICY violation: visible=\(w.isVisible) key=\(w.isKeyWindow) active=\(NSApp.isActive)")
            return false
        }
        return true
    }

    func writeMeta() {
        let meta: [String: Any] = [
            "machine_id": machineID.base64EncodedString(), "mac": mac,
            "display": o.display, "width": o.width, "height": o.height,
            "shares": o.shares, "net": o.net, "memory_mib": o.memoryMiB, "cpus": o.cpus,
            "saved_epoch": savedEpoch ?? Date().timeIntervalSince1970,
        ]
        if let data = try? JSONSerialization.data(
            withJSONObject: meta, options: [.prettyPrinted, .sortedKeys]) {
            try? data.write(to: metaURL)
        }
    }

    func loadMeta() throws {
        let data = try Data(contentsOf: metaURL)
        guard let meta = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let id = meta["machine_id"] as? String, let idData = Data(base64Encoded: id),
              let address = meta["mac"] as? String
        else { throw problem("meta.json is not what `save` writes") }
        machineID = idData
        mac = address
        o.display = meta["display"] as? Bool ?? false
        o.width = meta["width"] as? Int ?? 1024
        o.height = meta["height"] as? Int ?? 768
        o.shares = meta["shares"] as? Bool ?? true
        o.net = meta["net"] as? Bool ?? true
        o.memoryMiB = meta["memory_mib"] as? Int ?? 2048
        o.cpus = meta["cpus"] as? Int ?? 2
        savedEpoch = meta["saved_epoch"] as? Double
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
        let n = "\(tag)\(commandIndex)"
        let from = serialText().utf8.count
        serialWrite("\(command); echo __S31_DONE_\(n)_$?__\n")
        waitSerial("__S31_DONE_\(n)_[0-9]+__", from: from, timeout: timeout) { out in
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
                + "modprobe -a virtio_net virtiofs virtio_gpu; sleep 1"
            self.sh(setup, timeout: 30) { out in
                self.before["setup"] = out ?? "TIMEOUT"
                then()
            }
        }
    }

    func put(_ group: String, _ key: String, _ value: Any) {
        if group == "before" { before[key] = value } else { after[key] = value }
    }

    /// Run the commands one after another, keeping what each printed.
    func run(_ steps: [(String, String, Double)], into group: String, at index: Int = 0,
             then: @escaping () -> Void) {
        if index >= steps.count {
            then()
            return
        }
        let (key, command, timeout) = steps[index]
        sh(command, timeout: timeout) { out in
            self.put(group, key, out ?? "TIMEOUT")
            self.run(steps, into: group, at: index + 1, then: then)
        }
    }

    /// The guest's clock and its hardware clock next to the host's clock.
    func clock(_ group: String, _ key: String, then: @escaping () -> Void) {
        sh("date +%s.%N; cat /sys/class/rtc/rtc0/since_epoch", timeout: 10) { out in
            let entry: [String: Any] = [
                "raw": out ?? "TIMEOUT", "host_epoch": Date().timeIntervalSince1970,
            ]
            self.put(group, key, entry)
            then()
        }
    }

    // ---- the display ------------------------------------------------------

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

    /// Does the picture change when the guest writes on its console?
    func displayCheck(_ group: String, then: @escaping () -> Void) {
        guard o.display else {
            then()
            return
        }
        let seedBefore = Int(surface()?.seed ?? 0)
        sh("for i in 1 2 3 4 5; do echo s31-$i > /dev/tty0; sleep 0.2; done", timeout: 15) { _ in
            let s = self.surface()
            let entry: [String: Any] = [
                "surface": s.map { "\($0.width)x\($0.height)" } ?? "none",
                "seed_before": seedBefore, "seed_after": Int(s?.seed ?? 0),
            ]
            self.put(group, "display", entry)
            then()
        }
    }

    // ---- before the save --------------------------------------------------

    func prepare() {
        var steps: [(String, String, Double)] = []
        if o.shares {
            steps.append(("shares",
                "mkdir -p /mnt/a /mnt/b; mount -t virtiofs s31a /mnt/a; echo rc_a=$?; "
                + "mount -t virtiofs s31b /mnt/b; echo rc_b=$?; "
                + "echo before > /mnt/a/before.txt; cat /mnt/b/host.txt", 20))
        }
        if o.net {
            steps.append(("net",
                "IF=$(ls /sys/class/net | grep -v '^lo$' | head -1); GW=192.168.64.1; "
                + "ip link set $IF up; ip addr add 192.168.64.231/24 dev $IF; sleep 2; "
                + "ping -c 2 -W 2 $GW; echo ping_rc=$?; "
                + "timeout 3 bash -c \"echo > /dev/tcp/$GW/53\"; echo tcp_rc=$?; ip neigh show", 30))
        }
        steps.append(("counter_start",
            "(i=0; while :; do i=$((i+1)); echo $i >> /counter.log; sleep 0.2; done) & "
            + "CPID=$!; echo CPID=$CPID", 10))
        steps.append(("counter", "sleep 2; tail -1 /counter.log; cat /proc/uptime", 15))
        run(steps, into: "before") {
            self.displayCheck("before") {
                self.clock("before", "clock") { self.save() }
            }
        }
    }

    func save() {
        let t0 = Date()
        vm.pause { outcome in
            if case .failure(let error) = outcome {
                self.note("FATAL pause: \(error)")
                self.finish(4)
                return
            }
            let t1 = Date()
            try? FileManager.default.removeItem(at: self.stateURL)
            self.vm.saveMachineStateTo(url: self.stateURL) { error in
                if let error {
                    self.note("FATAL save to \(self.stateURL.path): \(detail(error))")
                    self.finish(4)
                    return
                }
                let t2 = Date()
                self.result["pause_s"] = t1.timeIntervalSince(t0)
                self.result["save_s"] = t2.timeIntervalSince(t1)
                let attributes = try? FileManager.default.attributesOfItem(
                    atPath: self.stateURL.path)
                self.result["state_bytes"] =
                    (attributes?[.size] as? NSNumber)?.int64Value ?? -1
                let values = try? self.stateURL.resourceValues(
                    forKeys: [.totalFileAllocatedSizeKey])
                self.result["state_allocated_bytes"] = values?.totalFileAllocatedSize ?? -1
                self.savedEpoch = t2.timeIntervalSince1970
                self.vm.stop { error in
                    if let error { self.note("stop after the save: \(error)") }
                    self.afterSave()
                }
            }
        }
    }

    func afterSave() {
        writeMeta()
        if o.mode == "save" {
            finish(0)
            return
        }
        result["same_process"] = true
        DispatchQueue.main.asyncAfter(deadline: .now() + o.gap) { self.restore() }
    }

    // ---- the restore ------------------------------------------------------

    func restore() {
        view?.virtualMachine = nil
        view = nil
        window = nil
        vm = nil
        do {
            try makeVM()
        } catch {
            note("FATAL configuration for the restore: \(error)")
            finish(5)
            return
        }
        if let savedEpoch { result["gap_s"] = Date().timeIntervalSince1970 - savedEpoch }
        let t0 = Date()
        vm.restoreMachineStateFrom(url: stateURL) { error in
            if let error {
                self.note("FATAL restore from \(self.stateURL.path): \(detail(error))")
                self.finish(5)
                return
            }
            let t1 = Date()
            self.result["restore_s"] = t1.timeIntervalSince(t0)
            self.result["state_after_restore"] = self.vm.state.rawValue
            self.vm.resume { outcome in
                if case .failure(let error) = outcome {
                    self.note("FATAL resume: \(error)")
                    self.finish(5)
                    return
                }
                self.result["resume_s"] = Date().timeIntervalSince(t1)
                self.check()
            }
        }
    }

    /// What survived: the shell, the counter, the shares, the network, the
    /// clock, the display.
    func check() {
        let resumed = Date()
        sh("echo S31_ALIVE", timeout: 30) { out in
            guard out != nil else {
                self.result["first_response_s"] = -1
                self.finish(6)
                return
            }
            self.result["first_response_s"] = Date().timeIntervalSince(resumed)
            self.clock("after", "clock_0") {
                var steps: [(String, String, Double)] = [
                    ("counter",
                     "tail -1 /counter.log; kill -0 $CPID && echo SAMEPID; cat /proc/uptime; "
                     + "sleep 2; tail -1 /counter.log", 15),
                ]
                if self.o.shares {
                    try? "host after restore\n".write(
                        to: self.shareA.appendingPathComponent("host-after.txt"),
                        atomically: true, encoding: .utf8)
                    steps.append(("shares",
                        "cat /mnt/a/before.txt; cat /mnt/a/host-after.txt; "
                        + "echo guest-after > /mnt/a/guest-after.txt; echo w_rc=$?; "
                        + "cat /mnt/b/host.txt; echo r_rc=$?", 20))
                }
                if self.o.net {
                    steps.append(("net",
                        "ping -c 2 -W 2 $GW; echo ping_rc=$?; "
                        + "timeout 3 bash -c \"echo > /dev/tcp/$GW/53\"; echo tcp_rc=$?; "
                        + "ip neigh show", 20))
                }
                self.run(steps, into: "after") {
                    if self.o.shares {
                        let text = try? String(
                            contentsOf: self.shareA.appendingPathComponent("guest-after.txt"),
                            encoding: .utf8)
                        self.after["host_sees_guest_after"] = text ?? "MISSING"
                    }
                    self.displayCheck("after") {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 30) {
                            self.clock("after", "clock_30") { self.finish(0) }
                        }
                    }
                }
            }
        }
    }

    // ---- the end ----------------------------------------------------------

    func finish(_ code: Int32) {
        if finished { return }
        finished = true
        result["notes"] = notes
        result["before"] = before
        result["after"] = after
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
let spike = Spike(parseOptions())
app.delegate = spike
app.setActivationPolicy(.accessory)
app.run()
