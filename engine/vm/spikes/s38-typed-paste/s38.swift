// S38 part A: type text into a guest through an unseen VZVirtualMachineView.
// No window is ordered in, made key, or activated; the application policy is
// .accessory.  Keys are synthetic NSEvents handed directly to the view, the
// same route S33 verified (flagsChanged with the raw modifier bits).
//
// Usage (s38.sh supplies the directories):
//   s38 --mode all --boot desktop|efi|text --image-dir DIR --work-dir DIR \
//       --out DIR [--control-dir DIR --ssh-key FILE] [--hold-ms N]
//   s38 --mode a|b|c|d|g --boot ... ...
//   s38 --mode inject --boot text --work-dir DIR --out DIR --extra-disk FILE
//   s38 --mode table --out DIR
//
// a: send the 97-character table and a fixed 200-character mixed text.
// b: six hold+gap tiers, 1024 characters, three passes each.
// c: the same 1024-character send while another queue reads the surface every
//    200 ms (latency recorded); uses the fastest tier proved by b in `all`.
// d: cancel half way while Shift is down; try a lowercase probe without and
//    with releasing all modifiers.
// g: load a non-US console layout and repeat the 97-character table.

import AppKit
import CryptoKit
import Foundation
import IOSurface
import Virtualization

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var mode = "all"
    var boot = "text"
    var extraDisk: URL?
    var controlDir: URL?
    var sshKey: URL?
    var width = 1024
    var height = 768
    var holdMs: Double?
}

func parseOptions() -> Options {
    var o = Options()
    let a = Array(CommandLine.arguments.dropFirst())
    func v(_ name: String) -> String? {
        if let i = a.firstIndex(of: name), i + 1 < a.count { return a[i + 1] }
        return nil
    }
    if let x = v("--image-dir") { o.imageDir = URL(fileURLWithPath: x) }
    if let x = v("--work-dir") { o.workDir = URL(fileURLWithPath: x) }
    if let x = v("--out") { o.outDir = URL(fileURLWithPath: x) }
    o.mode = v("--mode") ?? "all"
    o.boot = v("--boot") ?? "text"
    if let p = v("--extra-disk") { o.extraDisk = URL(fileURLWithPath: p) }
    if let p = v("--control-dir") { o.controlDir = URL(fileURLWithPath: p) }
    if let p = v("--ssh-key") { o.sshKey = URL(fileURLWithPath: p) }
    o.width = Int(v("--width") ?? "1024")!
    o.height = Int(v("--height") ?? "768")!
    if let h = v("--hold-ms") { o.holdMs = Double(h) }
    return o
}

func nowNs() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
func msec(_ ns: UInt64) -> Double { Double(ns) / 1_000_000.0 }
func iso(_ date: Date = Date()) -> String {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.string(from: date)
}
func hex(_ data: Data) -> String { data.map { String(format: "%02x", $0) }.joined() }
func digest(_ data: Data) -> String { hex(Data(SHA256.hash(data: data))) }

struct Key {
    let code: UInt16
    let shift: Bool
    let text: String
    let plain: String
}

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

// Copied from crates/sysemble-runtime/src/target/keys.rs (read only): key code
// on a US keyboard.  The table is exported again in --mode table.
let plainCodes: [Character: UInt16] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
    "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
    "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
    "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
    "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47,
    " ": 49, "`": 50, "\n": 36, "\t": 48, "\u{1b}": 53,
]
let shiftedOf: [Character: Character] = [
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
    "(": "9", ")": "0", "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";",
    "\"": "'", "<": ",", ">": ".", "?": "/", "~": "`",
]

func keyFor(_ ch: Character) -> Key? {
    if ch == "\r" {
        return Key(code: 36, shift: false, text: "\n", plain: "\n")
    }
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

let charTableText: String = {
    var s = ""
    for v in 32...126 { s.append(Character(UnicodeScalar(v)!)) }
    s += "\t\n"
    return s
}()

let mixed200Base64 = "ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ent8fX4JClRoZSA1IFFVSUNLIGJyb3duIEZveGVzIEpVTVAgb3ZlciAxMyBsYXp5IGRvZ3MhIFRoZSA1IFFVSUNLIGJyb3duIEZveGVzIEpVTVAgb3ZlciAxMyBsYXp5IGRvZ3MhIFRoZSA1IFE="
let speed1024Base64 = "YUFiY0JkZUNmZ2hEaWpFa2xGbW5vR3BxSHJzSXR1dkp3eEt5ekwwMTJNMzRONTZPNzg5UCAsUS47UicvLVM9W1RdYFVcYWJWY2RXZWZYZ2hpWWprWmxtfm5vcCFxckBzdCN1dnckeHklejBeMTIzJjQ1KjY3KDg5ICksLl87JysvLT17W119YFx8YWJjOmRlImZnPGhpaj5rbD9tbkFvcHFCcnNDdHVEdnd4RXl6RjAxRzIzNEg1Nkk3OEo5ICxLLjtMJy9NLT1bTl1gT1xhUGJjZFFlZlJnaFNpamtUbG1Vbm9WcHFyV3N0WHV2WXd4eVp6MH4xMiEzNDVANjcjODkkICwuJTsnXi8tJj1bXSpgXChhYiljZGVfZmcraGl7amtsfW1ufG9wOnFycyJ0dTx2dz54eXo/MDFBMjNCNDU2Qzc4RDkgRSwuO0YnL0ctPUhbXWBJXGFKYmNLZGVmTGdoTWlqTmtsbU9ub1BwcVFyc3RSdXZTd3hUeXowVTEyVjM0VzU2N1g4OVkgLFouOyd+Ly0hPVtAXWBcI2FiJGNkJWVmZ15oaSZqaypsbW4ob3ApcXJfc3R1K3Z3e3h5fXowMXwyMzo0NSI2Nzg8OSA+LC4/OycvQS09QltdQ2BcYURiY0VkZUZmZ2hHaWpIa2xJbW5vSnBxS3JzTHR1dk13eE55ek8wMTJQMzRRNTZSNzg5UyAsVC47VScvLVY9W1ddYFhcYWJZY2RaZWZ+Z2hpIWprQGxtI25vcCRxciVzdF51dncmeHkqejAoMTIzKTQ1XzY3Kzg5IHssLn07J3wvLT06W10iYFw8YWJjPmRlP2ZnQWhpakJrbENtbkRvcHFFcnNGdHVHdnd4SHl6STAxSjIzNEs1Nkw3OE05ICxOLjtPJy9QLT1bUV1gUlxhU2JjZFRlZlVnaFZpamtXbG1Ybm9ZcHFyWnN0fnV2IXd4eUB6MCMxMiQzNDUlNjdeODkmICwuKjsnKC8tKT1bXV9gXCthYntjZGV9Zmd8aGk6amtsIm1uPG9wPnFycz90dUF2d0J4eXpDMDFEMjNFNDU2Rjc4RzkgSCwuO0knL0otPUtbXWBMXGFNYmNOZGVmT2doUGlqUWtsbVJub1NwcVRyc3RVdXZWd3hXeXowWDEyWTM0WjU2N344OSEgLEAuOycjLy0kPVslXWBcXmFiJmNkKmVmZyhoaSlqa19sbW4rb3B7cXJ9c3R1fHZ3Onh5InowMTwyMz40NT82NzhBOSBCLC5DOycvRC09RVtdRmBcYUdiY0hkZUlmZ2hKaWpLa2xMbW5vTXBxTnJzT3R1dlB3eFF5elIwMTJTMzRUNTZVNzg5ViAsVy47WCcvLVk9Ww=="

let mixed200: String = String(data: Data(base64Encoded: mixed200Base64)!, encoding: .utf8)!
let speed1024: String = String(data: Data(base64Encoded: speed1024Base64)!, encoding: .utf8)!

struct KeyStep {
    let delay: Double
    let kind: String
    let key: Key?
    let modifier: Modifier?
    let charIndex: Int
}

func stepsFor(_ text: String, hold: Double, gap: Double) -> [KeyStep] {
    var out: [KeyStep] = []
    var delay = 0.0
    for (index, ch) in text.enumerated() {
        guard let k = keyFor(ch) else { continue }
        if k.shift {
            out.append(KeyStep(delay: delay, kind: "shiftdown", key: nil,
                               modifier: shiftKey, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keydown", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keyup", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: gap, kind: "shiftup", key: nil,
                               modifier: shiftKey, charIndex: index))
            delay = gap
        } else {
            out.append(KeyStep(delay: delay, kind: "keydown", key: k,
                               modifier: nil, charIndex: index))
            out.append(KeyStep(delay: hold, kind: "keyup", key: k,
                               modifier: nil, charIndex: index))
            delay = gap
        }
    }
    return out
}

func normalizeNewlines(_ bytes: [UInt8]) -> [UInt8] {
    var out: [UInt8] = []
    var i = 0
    while i < bytes.count {
        if bytes[i] == 13 {
            out.append(10)
            if i + 1 < bytes.count && bytes[i + 1] == 10 { i += 1 }
        } else { out.append(bytes[i]) }
        i += 1
    }
    return out
}

func jsonWrite(_ object: Any, _ url: URL) {
    if let data = try? JSONSerialization.data(withJSONObject: object,
                                              options: [.prettyPrinted, .sortedKeys]) {
        try? data.write(to: url)
    }
}

final class Spike: NSObject, NSApplicationDelegate {
    let o: Options
    var vm: VZVirtualMachine!
    var view: VZVirtualMachineView!
    var window: NSWindow!
    var display: VZGraphicsDisplay?
    var serialIn: FileHandle!
    var serialLogURL: URL!
    var serialLogHandle: FileHandle!
    let serialWriteQueue = DispatchQueue(label: "s38-serial-write")
    var result: [String: Any] = [:]
    var notes: [String] = []
    var commandIndex = 0
    var started = Date()
    var startedNs = nowNs()
    var finished = false

    // typing state returned to callers through a closure
    var bEntries: [[String: Any]] = []
    var fastestTier: Double?
    var cSamples: [[String: Any]] = []
    var cTimer: DispatchSourceTimer?
    var cRunning = false
    var cStartNs: UInt64 = 0
    var cStopWall = 0.0

    var readerDir: URL {
        if o.boot == "desktop" { return o.controlDir!.appendingPathComponent("out") }
        return o.workDir.appendingPathComponent("share/out")
    }
    var rawURL: URL { readerDir.appendingPathComponent("received.raw") }
    var rawData: Data { (try? Data(contentsOf: rawURL)) ?? Data() }

    init(_ options: Options) { o = options; super.init() }

    func note(_ text: String) {
        let line = "\(iso()) \(text)\n"
        notes.append(line.trimmingCharacters(in: .newlines))
        FileHandle.standardError.write(line.data(using: .utf8)!)
    }
    func after(_ seconds: Double, _ then: @escaping () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { then() }
    }
    func hidden() -> Bool {
        return !NSApp.isActive && !window.isVisible && !window.isKeyWindow
    }
    func checkHidden(_ where_: String) {
        if !hidden() {
            note("POLICY violation at \(where_)")
            result["policy_violations"] = (result["policy_violations"] as? [String] ?? []) + [where_]
        }
    }

    // ---- boot -------------------------------------------------------------

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        if o.mode == "table" {
            do {
                try FileManager.default.createDirectory(at: o.outDir, withIntermediateDirectories: true)
                exportKeymap()
                exit(0)
            } catch { note("table export failed: \(error)"); exit(2) }
        }
        let watchdog = o.mode == "inject" ? 240.0 : 3000.0
        DispatchQueue.main.asyncAfter(deadline: .now() + watchdog) {
            self.note("watchdog: not finished after \(Int(watchdog)) s")
            self.finish(9)
        }
        do { try startVM() } catch { note("FATAL start: \(error)"); finish(2) }
    }

    func startVM() throws {
        try FileManager.default.createDirectory(at: o.outDir, withIntermediateDirectories: true)
        exportKeymap()
        try? FileManager.default.removeItem(at: rawURL)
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
        let shareDevice = VZVirtioFileSystemDeviceConfiguration(tag: "s38")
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
        display = vm.graphicsDevices.first?.displays.first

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
                self.note("FATAL vm.start: \(error)"); self.finish(2)
            case .success:
                self.result["started_after_s"] = msec(nowNs() - self.startedNs) / 1000.0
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
                    self.note("no root prompt on serial within 120 s"); self.finish(3); return
                }
                self.result["shell_prompt_s"] = msec(nowNs() - self.startedNs) / 1000.0
                self.setupTextGuest { ok in
                    guard ok else { self.finish(4); return }
                    self.startTextReader { started in
                        guard started else { self.finish(5); return }
                        self.dispatchMode()
                    }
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
                    self.note("desktop bootstrap did not write ready within 180 s"); self.finish(3); return
                }
                self.result["bootstrap_ready_s"] = msec(nowNs() - self.startedNs) / 1000.0
                self.result["bootstrap_ip"] = (try? String(contentsOf: c.appendingPathComponent("ip.txt"))) ?? ""
                self.waitDesktopThenStartReader()
            } else { self.after(0.2) { poll() } }
        }
        poll()
    }

    func waitDesktopThenStartReader() {
        let deadline = Date().addingTimeInterval(120)
        func poll() {
            let up = self.ssh("echo active=$(systemctl is-active sysemble-desktop.service); echo xorg=$(pgrep -c -x Xorg); echo session=$(pgrep -c -x xfce4-session); echo terminal=$(pgrep -c -x xfce4-terminal)")
            if up.contains("active") && !up.contains("xorg=0") && !up.contains("session=0") {
                self.result["desktop_probe"] = up
                self.result["desktop_ready_s"] = msec(nowNs() - self.startedNs) / 1000.0
                self.after(4.0) { self.startDesktopReader { started in
                    guard started else { self.finish(5); return }
                    self.dispatchMode()
                } }
                return
            }
            if Date() > deadline {
                self.result["desktop_probe"] = up; self.note("desktop did not become active"); self.finish(4); return
            }
            self.after(1.0) { poll() }
        }
        poll()
    }

    // ---- serial / ssh -----------------------------------------------------

    func serialText() -> String {
        guard let d = try? Data(contentsOf: serialLogURL) else { return "" }
        return String(decoding: d, as: UTF8.self)
    }
    func serialWrite(_ text: String) {
        let bytes = Array(text.utf8), handle = serialIn!
        serialWriteQueue.async {
            var i = 0
            while i < bytes.count {
                let end = min(i + 8, bytes.count)
                handle.write(Data(bytes[i..<end]))
                usleep(8000); i = end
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
        serialWrite("\(command); echo __S38_DONE_\(n)_$?__\n")
        waitSerial("__S38_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
                   every: timeout > 60 ? 1.0 : 0.05) { out in
            if out == nil { self.note("TIMEOUT command \(n): \(command)") }
            then(out)
        }
    }
    func ssh(_ command: String) -> String {
        guard let key = o.sshKey, let c = o.controlDir,
              let ip = try? String(contentsOf: c.appendingPathComponent("ip.txt"))
                .trimmingCharacters(in: .whitespacesAndNewlines), !ip.isEmpty else { return "" }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/ssh")
        p.arguments = ["-i", key.path, "-o", "StrictHostKeyChecking=no",
                       "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
                       "-o", "ConnectTimeout=5", "-o", "BatchMode=yes",
                       "dev@\(ip)", command]
        let out = Pipe(), err = Pipe()
        p.standardOutput = out; p.standardError = err
        do { try p.run() } catch { note("ssh did not start: \(error)"); return "" }
        p.waitUntilExit()
        return String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            + String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    }

    func setupTextGuest(_ then: @escaping (Bool) -> Void) {
        // The EFI distribution boot is already a normal systemd system: its
        // /run and /proc are in use.  Do not remount them (that hid
        // systemd's /run/systemd socket in the first try); just mount our
        // temporary share.
        let steps: [(String, String, Double)] = o.boot == "efi" ? [
            ("share", "modprobe virtiofs 2>/dev/null || true; mkdir -p /mnt/s38; "
             + "mount -t virtiofs s38 /mnt/s38 2>&1; echo mount_rc=$?; "
             + "ls /mnt/s38/rawio.py >/dev/null 2>&1; echo rawio_rc=$?; "
             + "ls /sys/class/graphics/fb0 >/dev/null 2>&1; echo fb_rc=$?; "
             + "cat /sys/class/graphics/fb0/virtual_size 2>&1", 20),
        ] : [
            ("setup",
             "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
             + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
             + "mkdir -p /run/lock; mount -t tmpfs tmpfs /tmp; "
             + "modprobe -a virtiofs virtio_gpu hid hid_generic usbhid evdev 2>/dev/null; sleep 1; "
             + "date -u +%s", 30),
            ("share", "mkdir -p /mnt/s38; mount -t virtiofs s38 /mnt/s38 2>&1; echo mount_rc=$?; "
             + "ls /mnt/s38/rawio.py >/dev/null 2>&1; echo rawio_rc=$?; "
             + "ls /sys/class/graphics/fb0 >/dev/null 2>&1; echo fb_rc=$?; "
             + "cat /sys/class/graphics/fb0/virtual_size 2>&1", 20),
        ]
        run(steps) {
            let s = (self.result["share"] as? String) ?? ""
            if !s.contains("mount_rc=0") || !s.contains("rawio_rc=0") {
                self.note("guest setup did not get share/rawio"); then(false); return
            }
            then(true)
        }
    }
    func run(_ steps: [(String, String, Double)], at index: Int = 0,
             then: @escaping () -> Void) {
        if index >= steps.count { then(); return }
        let (key, cmd, timeout) = steps[index]
        sh(cmd, timeout: timeout) { out in
            self.result[key] = out ?? "TIMEOUT"
            self.run(steps, at: index + 1, then: then)
        }
    }

    // ---- guest reader / keymap -------------------------------------------

    func exportKeymap() {
        let listURL = o.outDir.appendingPathComponent("keymap-us-ascii.json")
        var rows: [[String: Any]] = []
        for ch in charTableText {
            guard let k = keyFor(ch) else { continue }
            var name: String
            switch k.plain {
            case " ": name = "spc"
            case "\n": name = "ret"
            case "\t": name = "tab"
            case "`": name = "grave_accent"
            case "-": name = "minus"
            case "=": name = "equal"
            case "[": name = "bracket_left"
            case "]": name = "bracket_right"
            case "\\": name = "backslash"
            case ";": name = "semicolon"
            case "'": name = "apostrophe"
            case ",": name = "comma"
            case ".": name = "dot"
            case "/": name = "slash"
            default: name = k.plain
            }
            var press = [String]()
            if k.shift { press.append("shift") }
            press.append(name)
            let scalar = ch.unicodeScalars.first!.value
            rows.append(["codepoint": scalar,
                         "shown": ch == "\t" ? "\\t" : (ch == "\n" ? "\\n" : String(ch)),
                         "press": press, "mac_key_code": k.code,
                         "characters": k.text, "characters_ignoring_modifiers": k.plain])
        }
        let output: [String: Any] = ["source": "crates/sysemble-runtime/src/target/keys.rs",
                                     "description": "95 printable ASCII in codepoint order, then tab and newline",
                                     "count": rows.count, "entries": rows]
        jsonWrite(output, listURL)
        try? charTableText.data(using: .utf8)?.write(to: o.outDir.appendingPathComponent("a-97-expected.bin"))
        try? mixed200.data(using: .utf8)?.write(to: o.outDir.appendingPathComponent("a-mixed-200-expected.bin"))
        try? speed1024.data(using: .utf8)?.write(to: o.outDir.appendingPathComponent("b-1024-expected.bin"))
    }

    func writeRawFile(_ name: String, _ data: Data) {
        try? data.write(to: o.outDir.appendingPathComponent(name))
    }

    func startTextReader(_ then: @escaping (Bool) -> Void) {
        let out = readerDir
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        for n in ["reader.ready", "reader.stop", "reader.done", "reader.meta.json",
                  "received.raw", "arrivals.jsonl", "reader.stderr", "reader.stdout"] {
            try? FileManager.default.removeItem(at: out.appendingPathComponent(n))
            try? FileManager.default.removeItem(at: o.outDir.appendingPathComponent(n))
        }
        let cmd = "echo getty_before=$(pgrep -a agetty | tr '\\n' '|'); "
            + "echo getty_unit_before=$(systemctl is-active getty@tty1.service 2>&1); "
            + "systemctl stop getty@tty1.service >/dev/null 2>&1 || true; "
            + "pkill -x agetty >/dev/null 2>&1 || true; sleep 0.3; "
            + "echo getty_after=$(pgrep -a agetty | tr '\\n' '|'); "
            + "echo getty_unit_after=$(systemctl is-active getty@tty1.service 2>&1); "
            + "python3 /mnt/s38/rawio.py --device /dev/tty1 "
            + "--out /mnt/s38/out/received.raw --arrivals /mnt/s38/out/arrivals.jsonl "
            + "--ready /mnt/s38/out/reader.ready --stop-file /mnt/s38/out/reader.stop "
            + "--done /mnt/s38/out/reader.done --meta /mnt/s38/out/reader.meta.json "
            + ">/mnt/s38/out/reader.stdout 2>/mnt/s38/out/reader.stderr & echo reader_started"
        sh(cmd, timeout: 15) { _ in
            self.waitReaderReady(out) { started in
                if !started {
                    self.note("text-console raw reader did not become ready")
                    self.result["reader_stdout"] = (try? String(contentsOf: out.appendingPathComponent("reader.stdout"))) ?? ""
                    self.result["reader_stderr"] = (try? String(contentsOf: out.appendingPathComponent("reader.stderr"))) ?? ""
                }
                if started {
                    self.sh("echo getty_while_reader=$(pgrep -a agetty | tr '\\n' '|'); "
                            + "echo getty_unit_while_reader=$(systemctl is-active getty@tty1.service 2>&1)",
                           timeout: 10) { text in
                        self.result["reader_processes"] = text ?? ""
                        then(true)
                    }
                } else { then(false) }
            }
        }
    }

    func startDesktopReader(_ then: @escaping (Bool) -> Void) {
        guard let c = o.controlDir else { then(false); return }
        let out = c.appendingPathComponent("out")
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        for n in ["reader.ready", "reader.stop", "reader.done", "reader.meta.json",
                  "received.raw", "arrivals.jsonl", "reader.stderr", "reader.stdout"] {
            try? FileManager.default.removeItem(at: out.appendingPathComponent(n))
        }
        let script = c.appendingPathComponent("start-reader.sh")
        let text = "#!/bin/sh\nexec /usr/bin/python3 /run/sysemble/rawio.py --out /run/sysemble/out/received.raw --arrivals /run/sysemble/out/arrivals.jsonl --ready /run/sysemble/out/reader.ready --stop-file /run/sysemble/out/reader.stop --done /run/sysemble/out/reader.done --meta /run/sysemble/out/reader.meta.json >/run/sysemble/out/reader.stdout 2>/run/sysemble/out/reader.stderr\n"
        try? text.write(to: script, atomically: true, encoding: .utf8)
        try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: c.appendingPathComponent("rawio.py").path)
        let command = "pkill -x xfce4-terminal 2>/dev/null || true; sleep 0.5; "
            + "DISPLAY=:0 nohup xfce4-terminal --disable-server --command=/run/sysemble/start-reader.sh >/tmp/s38-term.log 2>&1 </dev/null & echo terminal_started"
        let textOut = ssh(command)
        result["desktop_terminal_start"] = textOut
        waitReaderReady(out) { started in
            if !started {
                self.result["desktop_terminal_ps"] = self.ssh("pgrep -a xfce4-terminal; cat /tmp/s38-term.log 2>&1; echo ---; ls -l /run/sysemble/out 2>&1")
                self.note("desktop terminal raw reader did not become ready")
            }
            then(started)
        }
    }

    func waitReaderReady(_ out: URL, _ then: @escaping (Bool) -> Void) {
        let ready = out.appendingPathComponent("reader.ready")
        let deadline = Date().addingTimeInterval(o.boot == "desktop" ? 25 : 8)
        func poll() {
            if FileManager.default.fileExists(atPath: ready.path) { then(true); return }
            if Date() > deadline { then(false); return }
            self.after(0.1) { poll() }
        }
        poll()
    }

    func stopReader(_ then: @escaping () -> Void) {
        try? Data().write(to: readerDir.appendingPathComponent("reader.stop"))
        let done = readerDir.appendingPathComponent("reader.done")
        let deadline = Date().addingTimeInterval(3)
        func poll() {
            if FileManager.default.fileExists(atPath: done.path) || Date() > deadline {
                self.archiveReader()
                then(); return
            }
            self.after(0.05) { poll() }
        }
        poll()
    }

    func archiveReader() {
        for n in ["reader.ready", "reader.done", "reader.meta.json",
                  "arrivals.jsonl", "reader.stderr", "reader.stdout"] {
            let source = readerDir.appendingPathComponent(n)
            let dest = o.outDir.appendingPathComponent(n)
            if FileManager.default.fileExists(atPath: source.path) {
                try? FileManager.default.removeItem(at: dest)
                try? FileManager.default.copyItem(at: source, to: dest)
            }
        }
    }

    // ---- the view's own surface ------------------------------------------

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

    struct FramePoint {
        let width: Int; let height: Int; let surfaceID: UInt32; let seed: UInt32
        let hash: String; let tNs: UInt64
    }

    func grabFrame() -> FramePoint? {
        guard let s = surface(), s.width > 0, s.height > 0 else { return nil }
        s.lock(options: .readOnly, seed: nil)
        defer { s.unlock(options: .readOnly, seed: nil) }
        let d = Data(bytes: s.baseAddress, count: s.bytesPerRow * s.height)
        return FramePoint(width: s.width, height: s.height, surfaceID: IOSurfaceGetID(s),
                          seed: s.seed, hash: digest(d), tNs: nowNs())
    }
    func frameRecord(_ p: FramePoint, relativeTo t0: UInt64) -> [String: Any] {
        return ["t_ms": msec(p.tNs > t0 ? p.tNs - t0 : 0), "width": p.width,
                "height": p.height, "surface_id": p.surfaceID, "seed": p.seed,
                "sha256": p.hash]
    }

    // ---- synthetic keys (S33's verified changedraw route) -----------------

    func keyEvent(_ type: NSEvent.EventType, code: UInt16, flags: NSEvent.ModifierFlags,
                  text: String, plain: String) -> NSEvent? {
        return NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags,
                                timestamp: ProcessInfo.processInfo.systemUptime,
                                windowNumber: window?.windowNumber ?? 0, context: nil,
                                characters: text, charactersIgnoringModifiers: plain,
                                isARepeat: false, keyCode: code)
    }
    func deliver(_ event: NSEvent?) {
        guard let event else { note("an event could not be built"); return }
        switch event.type {
        case .keyDown: view.keyDown(with: event)
        case .keyUp: view.keyUp(with: event)
        case .flagsChanged: view.flagsChanged(with: event)
        default: break
        }
    }
    func modifierEvent(_ m: Modifier, down: Bool) {
        deliver(keyEvent(.flagsChanged, code: m.code,
                         flags: NSEvent.ModifierFlags(rawValue: down ? m.rawDown : 0x100),
                         text: "", plain: ""))
    }
    func keyEventFor(_ k: Key, down: Bool, held: Modifier?) {
        var flags: NSEvent.ModifierFlags = held?.flag ?? []
        if let held { flags = NSEvent.ModifierFlags(rawValue: held.rawDown) }
        deliver(keyEvent(down ? .keyDown : .keyUp, code: k.code,
                         flags: flags, text: k.text, plain: k.plain))
    }
    func perform(_ s: KeyStep) {
        switch s.kind {
        case "shiftdown": modifierEvent(shiftKey, down: true)
        case "shiftup": modifierEvent(shiftKey, down: false)
        case "keydown": keyEventFor(s.key!, down: true, held: s.key!.shift ? shiftKey : nil)
        case "keyup": keyEventFor(s.key!, down: false, held: s.key!.shift ? shiftKey : nil)
        default: break
        }
    }
    func releaseAllModifiers() {
        for m in [shiftKey, controlKey, optionKey, commandKey] { modifierEvent(m, down: false) }
    }

    // ---- a timed, non-blocking send ---------------------------------------

    func runTyping(_ text: String, hold: Double, gap: Double,
                   cancelAtShiftDown: Int? = nil, cancelDelay: Double = 0.002,
                   then: @escaping ([String: Any]) -> Void) {
        // Callers state hold and gap in milliseconds; the scheduler's
        // DispatchQueue deadlines are seconds.
        let steps = stepsFor(text, hold: hold / 1000.0, gap: gap / 1000.0)
        var i = 0
        var firstNs: UInt64 = 0
        var lastNs: UInt64 = 0
        var times: [Int] = []
        var finished = false
        var cancelled = false
        var cancelSignalNs: UInt64 = 0
        var cancelHandledNs: UInt64 = 0
        let wallStart = Date().timeIntervalSince1970

        func finish(_ wasCancelled: Bool) {
            if finished { return }
            finished = true
            let span = lastNs >= firstNs ? lastNs - firstNs : 0
            var info: [String: Any] = [
                "chars": text.count, "hold_ms": hold, "gap_ms": gap,
                "event_count": times.count, "event_times_us": times,
                "duration_ms": Double(span) / 1e6,
                "chars_per_s": span > 0 ? Double(text.count) * 1e9 / Double(span) : 0,
                "started_unix": wallStart, "ended_unix": Date().timeIntervalSince1970,
                "cancelled": wasCancelled,
            ]
            if wasCancelled {
                info["cancel_at_shift_down_char"] = cancelAtShiftDown ?? -1
                info["cancel_signal_after_first_ms"] = msec(cancelSignalNs - firstNs)
                info["signal_to_handled_ms"] = msec(cancelHandledNs - cancelSignalNs)
                info["last_event_minus_signal_ms"] = msec(lastNs) - msec(cancelSignalNs)
                info["keys_sent_after_signal"] = 0
            }
            then(info)
        }

        func step() {
            if cancelled {
                cancelHandledNs = nowNs()
                finish(true)
                return
            }
            if i >= steps.count { finish(false); return }
            let s = steps[i]
            perform(s)
            let t = nowNs()
            if firstNs == 0 { firstNs = t }
            lastNs = t
            times.append(Int((t - firstNs) / 1000))
            i += 1
            if let stop = cancelAtShiftDown, s.kind == "shiftdown", s.charIndex == stop {
                after(cancelDelay) {
                    if !cancelled {
                        cancelled = true
                        cancelSignalNs = nowNs()
                    }
                }
            }
            if i >= steps.count {
                if cancelAtShiftDown != nil { after(cancelDelay + 0.002) { finish(false) } }
                else { finish(false) }
                return
            }
            after(steps[i].delay) { step() }
        }
        after(0) { step() }
    }

    func compare(_ expected: String, _ got: Data) -> [String: Any] {
        let e = Array(expected.utf8)
        let g = normalizeNewlines(Array(got))
        let n = min(e.count, g.count)
        var mismatches: [[String: Any]] = []
        for i in 0..<n where e[i] != g[i] {
            mismatches.append(["position_1based": i + 1, "expected_code": Int(e[i]),
                               "got_code": Int(g[i])])
            if mismatches.count >= 60 { break }
        }
        if e.count != g.count {
            let start = n
            let end = max(e.count, g.count)
            for i in start..<min(end, start + 20) {
                mismatches.append(["position_1based": i + 1,
                                   "expected_code": i < e.count ? Int(e[i]) : -1,
                                   "got_code": i < g.count ? Int(g[i]) : -1])
            }
        }
        return ["equal": e == g, "expected_len": e.count, "got_len": g.count,
                "expected_sha256": digest(Data(e)), "got_sha256": digest(Data(g)),
                "mismatch_count": mismatches.count, "mismatches": mismatches]
    }

    func normalizedCount(_ bytes: Data) -> Int {
        return normalizeNewlines(Array(bytes)).count
    }

    func collectSince(_ base: Int, _ expectedCount: Int,
                      timeout: Double = 3.0) -> Data {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            let all = rawData
            if all.count > base && normalizedCount(all.subdata(in: base..<all.count)) >= expectedCount { break }
            Thread.sleep(forTimeInterval: 0.02)
        }
        Thread.sleep(forTimeInterval: 0.25)
        let all = rawData
        return all.count > base ? all.subdata(in: base..<all.count) : Data()
    }

    // ---- test dispatch ----------------------------------------------------

    func endRun() {
        stopReader { self.finish(0) }
    }

    func dispatchMode() {
        switch o.mode {
        case "a": runA { self.endRun() }
        case "b": runB { self.endRun() }
        case "c": runC(hold: o.holdMs ?? 10.0) { self.endRun() }
        case "d": runD { self.endRun() }
        case "g": runG { self.endRun() }
        case "all":
            runA {
                self.runB {
                    let hold = self.fastestTier ?? (self.o.holdMs ?? 10.0)
                    self.runC(hold: hold) {
                        self.runD {
                            if self.o.boot == "efi" { self.runG { self.endRun() } }
                            else { self.endRun() }
                        }
                    }
                }
            }
        default: note("unknown mode \(o.mode)"); finish(2)
        }
    }

    // ---- a: 97 characters and the 200-character mixed text ---------------

    func runA(_ then: @escaping () -> Void) {
        let base = rawData.count
        runTyping(charTableText, hold: 50, gap: 50) { info in
            let got = self.collectSince(base, 97)
            self.writeRawFile("a-97-received.bin", got)
            var a: [String: Any] = ["chars97": ["typing": info,
                "received_bytes": got.count, "comparison": self.compare(charTableText, got)]]
            let base2 = self.rawData.count
            self.runTyping(mixed200, hold: 50, gap: 50) { info2 in
                let got2 = self.collectSince(base2, 200)
                self.writeRawFile("a-mixed-200-received.bin", got2)
                a["mixed200"] = ["typing": info2, "received_bytes": got2.count,
                                 "comparison": self.compare(mixed200, got2)]
                self.result["a"] = a
                jsonWrite(a, self.o.outDir.appendingPathComponent("a-result.json"))
                then()
            }
        }
    }

    // ---- b: six tiers, 1024 characters, three passes ---------------------

    var bTiers: [Double] = [50, 30, 20, 10, 5, 2]
    var bTierIndex = 0
    var bPass = 0

    func runB(_ then: @escaping () -> Void) {
        bTierIndex = 0; bPass = 0; bEntries = []
        runBOne(then: then)
    }

    func runBOne(then: @escaping () -> Void) {
        if bTierIndex >= bTiers.count {
            bSummary()
            then()
            return
        }
        let h = bTiers[bTierIndex]
        let base = rawData.count
        runTyping(speed1024, hold: h, gap: h) { info in
            let got = self.collectSince(base, 1024)
            self.writeRawFile("b-\(Int(h))-r\(self.bPass + 1).bin", got)
            var entry = info
            entry["tier_ms"] = h
            entry["pass"] = self.bPass + 1
            let cmp = self.compare(speed1024, got)
            entry["comparison"] = cmp
            entry["received_bytes"] = got.count
            self.bEntries.append(entry)
            jsonWrite(["runs": self.bEntries], self.o.outDir.appendingPathComponent("b-runs.partial.json"))
            self.bPass += 1
            if self.bPass >= 3 { self.bPass = 0; self.bTierIndex += 1 }
            self.after(0.05) { self.runBOne(then: then) }
        }
    }

    func bSummary() {
        var tiers: [[String: Any]] = []
        var passing: [Double] = []
        for h in bTiers {
            let rows = bEntries.filter { ($0["tier_ms"] as? Double) == h }
            let allEqual = rows.count == 3 && rows.allSatisfy { (($0["comparison"] as? [String: Any])?["equal"] as? Bool) == true }
            if allEqual { passing.append(h) }
            let rates = rows.map { $0["chars_per_s"] as? Double ?? 0 }
            tiers.append(["tier_ms": h, "runs": rows.count, "all_equal": allEqual,
                          "chars_per_s_each": rates,
                          "chars_per_s_min": rates.min() ?? 0,
                          "chars_per_s_max": rates.max() ?? 0,
                          "all_error_shapes": "see b-runs.partial.json"])
        }
        fastestTier = passing.min()
        let fastestAny: Any = fastestTier != nil ? fastestTier! : NSNull()
        result["b"] = ["tiers": tiers,
                       "fastest_all_three_equal_ms": fastestAny,
                       "note": "fastest means the smallest hold+gap whose three passes were byte-exact"]
        jsonWrite(result["b"]!, o.outDir.appendingPathComponent("b-summary.json"))
    }

    // ---- c: surface reads every 200 ms during a 1024-character send -------

    func startCTimer() {
        cSamples = []; cStartNs = nowNs(); cRunning = true
        let timer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .userInitiated))
        timer.schedule(deadline: .now() + .milliseconds(200), repeating: .milliseconds(200),
                       leeway: .milliseconds(2))
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            let requested = nowNs()
            DispatchQueue.main.async {
                guard self.cRunning else { return }
                let entered = nowNs()
                let f = self.grabFrame()
                let finished = nowNs()
                self.cSamples.append([
                    "requested_ms": msec(requested - self.cStartNs),
                    "queue_wait_ms": msec(entered - requested),
                    "read_ms": msec(finished - entered),
                    "total_ms": msec(finished - requested),
                    "width": f?.width ?? 0, "height": f?.height ?? 0,
                    "seed": f?.seed ?? 0, "surface_id": f?.surfaceID ?? 0,
                ])
            }
        }
        cTimer = timer
        timer.resume()
    }

    func stopCTimer() {
        cRunning = false
        cTimer?.cancel()
        cTimer = nil
    }

    func runC(hold: Double, _ then: @escaping () -> Void) {
        let base = rawData.count
        startCTimer()
        cStopWall = Date().timeIntervalSince1970
        runTyping(speed1024, hold: hold, gap: hold) { info in
            let got = self.collectSince(base, 1024)
            self.writeRawFile("c-received.bin", got)
            self.after(0.30) {
                self.stopCTimer()
                let cmp = self.compare(speed1024, got)
                let lat = self.cSamples.map { $0["total_ms"] as? Double ?? 0 }
                let med = self.latencyMedian(lat)
                let p95 = self.latencyPercentile(lat, 0.95)
                self.result["c"] = ["hold_ms": hold, "gap_ms": hold,
                                    "comparison": cmp, "typing": info,
                                    "surface_reads": self.cSamples,
                                    "reads": self.cSamples.count,
                                    "max_ms": lat.max() ?? 0, "median_ms": med,
                                    "p95_ms": p95,
                                    "all_under_1000_ms": (lat.max() ?? 0) < 1000]
                jsonWrite(self.result["c"]!, self.o.outDir.appendingPathComponent("c-result.json"))
                then()
            }
        }
    }

    func latencyMedian(_ v: [Double]) -> Double {
        guard !v.isEmpty else { return 0 }
        let s = v.sorted(); let n = s.count
        return n % 2 == 1 ? s[n / 2] : (s[n / 2 - 1] + s[n / 2]) / 2
    }
    func latencyPercentile(_ v: [Double], _ p: Double) -> Double {
        guard !v.isEmpty else { return 0 }
        let s = v.sorted()
        return s[min(s.count - 1, Int((Double(s.count - 1) * p).rounded()))]
    }

    // ---- d: cancel while Shift is held -----------------------------------

    var dCases: [String: Any] = [:]

    func runD(_ then: @escaping () -> Void) {
        dCases = [:]
        runDCase("no-release-shift-held", releaseAll: false) {
            self.runDCase("release-all-1", releaseAll: true) {
                self.runDCase("release-all-2", releaseAll: true) {
                    self.result["d"] = self.dCases
                    jsonWrite(self.dCases, self.o.outDir.appendingPathComponent("d-result.json"))
                    then()
                }
            }
        }
    }

    func runDCase(_ name: String, releaseAll: Bool, then: @escaping () -> Void) {
        let base = rawData.count
        let text = String(repeating: "A", count: 1024)
        runTyping(text, hold: 5, gap: 5, cancelAtShiftDown: 512, cancelDelay: 0.002) { info in
            var rec: [String: Any] = ["typing": info]
            let bytesAtCancel = self.rawData.count
            if releaseAll {
                self.releaseAllModifiers()
                rec["released_all_modifiers_immediately"] = true
            } else {
                rec["released_all_modifiers_immediately"] = false
            }
            self.after(0.30) {
                let bytesAfterWait = self.rawData.count
                rec["received_at_cancel_callback"] = bytesAtCancel - base
                rec["received_after_300ms"] = bytesAfterWait - base
                rec["bytes_arrived_while_waiting"] = bytesAfterWait - bytesAtCancel
                let probeBase = bytesAfterWait
                self.runTyping("a", hold: 20, gap: 20) { pinfo in
                    let got = self.collectSince(probeBase, 1, timeout: 3.0)
                    let norm = normalizeNewlines(Array(got))
                    let code = norm.count == 1 ? Int(norm[0]) : -1
                    rec["probe_after_cancel"] = [
                        "typing": pinfo, "got_len": norm.count, "got_byte": code,
                        "got_character": code >= 0 ? String(UnicodeScalar(code)!) : "",
                        "is_lowercase_a": code == 97, "is_uppercase_A": code == 65,
                    ]
                    rec["probe_raw_hex"] = hex(got)
                    if !releaseAll {
                        self.releaseAllModifiers()
                        rec["cleanup_release_all_after_probe"] = true
                    }
                    self.dCases[name] = rec
                    jsonWrite(self.dCases, self.o.outDir.appendingPathComponent("d-result.partial.json"))
                    self.after(0.1) { then() }
                }
            }
        }
    }

    // ---- g: layout on the text console -----------------------------------

    func runG(_ then: @escaping () -> Void) {
        let h = fastestTier ?? (o.holdMs ?? 10.0)
        sh("for c in loadkeys dumpkeys kbd_mode localectl setxkbmap setupcon; do "
            + "printf '%s=' \"$c\"; command -v \"$c\" || true; done; "
            + "echo keymaps_dir=$(ls -ld /usr/share/keymaps 2>&1); "
            + "echo kbd_pkg=$(dpkg-query -W -f='${Status}' kbd 2>&1); "
            + "echo console_setup_pkg=$(dpkg-query -W -f='${Status}' console-setup 2>&1); "
            + "loadkeys -C /dev/tty1 de 2>&1; echo loadkeys_rc=$?",
           timeout: 15) { out in
            let s = out ?? ""
            if !s.contains("loadkeys_rc=0") {
                if s.contains("localectl=/usr/bin/localectl") {
                    self.sh("localectl set-keymap de 2>&1; echo localectl_set_rc=$?; "
                            + "localectl status 2>&1 | head -20",
                           timeout: 15) { alt in
                        let a = alt ?? ""
                        if a.contains("localectl_set_rc=0") {
                            self.runGChars(mechanism: "localectl set-keymap de", pre: s,
                                           alt: a, h: h, then: then)
                        } else {
                            self.result["g"] = ["available": false, "loadkeys_output": s,
                                                "localectl_output": a,
                                                "reason": "loadkeys and localectl could not set a console layout"]
                            jsonWrite(self.result["g"]!, self.o.outDir.appendingPathComponent("g-result.json"))
                            then()
                        }
                    }
                } else {
                    self.result["g"] = ["available": false, "loadkeys_output": s,
                                        "reason": "loadkeys de did not return 0; no layout test was run"]
                    jsonWrite(self.result["g"]!, self.o.outDir.appendingPathComponent("g-result.json"))
                    then()
                }
                return
            }
            self.runGChars(mechanism: "loadkeys -C /dev/tty1 de", pre: s, alt: "",
                           h: h, then: then)
        }
    }

    func runGChars(mechanism: String, pre: String, alt: String, h: Double,
                   then: @escaping () -> Void) {
            let base = self.rawData.count
            self.runTyping(charTableText, hold: h, gap: h) { info in
                let got = self.collectSince(base, 97)
                self.writeRawFile("g-de-97-received.bin", got)
                let cmp = self.compare(charTableText, got)
                let exp = Array(charTableText.utf8)
                let gb = normalizeNewlines(Array(got))
                var changed: [[String: Any]] = []
                for i in 0..<min(exp.count, gb.count) where exp[i] != gb[i] {
                    changed.append(["position_1based": i + 1,
                                    "expected": String(UnicodeScalar(exp[i])),
                                    "got": String(UnicodeScalar(gb[i]))])
                }
                var g: [String: Any] = ["available": true, "layout": "de", "hold_ms": h,
                                        "gap_ms": h, "typing": info, "mechanism": mechanism,
                                        "probe_output": pre, "localectl_output": alt,
                                        "comparison": cmp, "changed": changed]
                let restore = mechanism.hasPrefix("loadkeys")
                    ? "loadkeys -C /dev/tty1 us 2>&1; echo loadkeys_us_rc=$?"
                    : "localectl set-keymap us 2>&1; echo localectl_us_rc=$?"
                self.sh(restore, timeout: 10) { back in
                    g["restore_output"] = back ?? ""
                    self.result["g"] = g
                    jsonWrite(g, self.o.outDir.appendingPathComponent("g-result.json"))
                    then()
                }
            }
    }

    // ---- inject autologin into a distribution clone ----------------------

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
        run(steps) {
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
        result["app_activation_policy"] = "accessory"
        result["exit"] = Int(code)
        result["total_s"] = msec(nowNs() - startedNs) / 1000.0
        result["finished_at"] = iso()
        let write = {
            jsonWrite(self.result, self.o.outDir.appendingPathComponent("result.json"))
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
