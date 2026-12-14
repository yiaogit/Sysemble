// S33-N: can a peer target get SSH from the host and nothing else, with a
// "file handle" network card whose other end is a small program of ours
// (netfwd.c) instead of the framework's address translation?
//
// The machine is a clone of our own image booted to a root shell on the
// serial port (init=/bin/bash). It gets one network card attached to a
// datagram socket pair; netfwd holds the other end, answers address
// resolution for the gateway address it pretends to be, and opens a TCP
// connection to the guest's port 22 for every connection on a socket file
// in the work directory. Nothing else gets through.
//
// This program brings the machine up, starts sshd in it, writes
// <work>/ready and waits for <work>/done (s33n.sh runs ssh through the
// socket file in between), then has the guest try to get out in several
// ways, stops netfwd and writes <out>/result.json.
//
//   s33n --image-dir D --work-dir W --out O --netfwd PATH [--mtu 1500]
//        [--memory-mb 2048] [--cpus 2]
//
// For S33-M the same machine can just be held: with --hold S it gets no
// network card (and needs no --netfwd), optionally a display (--display),
// fills --touch-mb MiB of its memory, writes <work>/touched, waits S seconds
// and stops.

import Foundation
import Virtualization

struct Options {
    var imageDir = URL(fileURLWithPath: "/")
    var workDir = URL(fileURLWithPath: "/")
    var outDir = URL(fileURLWithPath: "/")
    var netfwd = ""
    var mtu = 1500
    var memoryMiB = 2048
    var cpus = 2
    var hold = 0
    var touchMiB = 0
    var display = false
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
    o.netfwd = v("--netfwd") ?? ""
    o.mtu = Int(v("--mtu") ?? "1500")!
    o.memoryMiB = Int(v("--memory-mb") ?? "2048")!
    o.cpus = Int(v("--cpus") ?? "2")!
    o.hold = Int(v("--hold") ?? "0")!
    o.touchMiB = Int(v("--touch-mb") ?? "0")!
    o.display = a.contains("--display")
    return o
}

let guestMAC = "02:33:00:00:00:02"
let gatewayIP = "192.168.127.1"
let guestIP = "192.168.127.2"

final class Spike: NSObject {
    let o: Options
    var vm: VZVirtualMachine!
    var serialIn: FileHandle!
    var serialLogURL: URL!
    let writeQueue = DispatchQueue(label: "serial-write")
    var result: [String: Any] = [:]
    var notes: [String] = []
    var commandIndex = 0
    var started = Date()
    var finished = false
    var fwdPid: pid_t = 0

    var shareURL: URL { o.workDir.appendingPathComponent("share") }
    var socketPath: String { o.workDir.appendingPathComponent("n.sock").path }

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

    // ---- the network card and netfwd ------------------------------------

    /// A connected datagram socket pair; one end goes to the machine, the
    /// other to netfwd as its descriptor 3.
    func makePair() throws -> (Int32, Int32) {
        var fds: [Int32] = [0, 0]
        guard socketpair(AF_UNIX, SOCK_DGRAM, 0, &fds) == 0 else {
            throw NSError(domain: "s33n", code: 1, userInfo: [NSLocalizedDescriptionKey: "socketpair: \(errno)"])
        }
        // The framework asks for a receive buffer at least twice the send
        // buffer; both must hold the largest frame.
        for fd in fds {
            var snd: Int32 = 1 << 20
            var rcv: Int32 = 4 << 20
            setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &snd, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcv, socklen_t(MemoryLayout<Int32>.size))
        }
        var got: Int32 = 0
        var len = socklen_t(MemoryLayout<Int32>.size)
        getsockopt(fds[0], SOL_SOCKET, SO_RCVBUF, &got, &len)
        result["socket_rcvbuf"] = Int(got)
        getsockopt(fds[0], SOL_SOCKET, SO_SNDBUF, &got, &len)
        result["socket_sndbuf"] = Int(got)
        return (fds[0], fds[1])
    }

    func startForwarder(_ fd: Int32, closeInChild other: Int32) -> Bool {
        let args = [o.netfwd, "--frame-fd", "3", "--listen", socketPath,
                    "--stats", o.outDir.appendingPathComponent("netfwd-stats.json").path,
                    "--guest-mac", guestMAC, "--gw-ip", gatewayIP, "--guest-ip", guestIP,
                    "--mtu", String(o.mtu)]
        let logPath = o.outDir.appendingPathComponent("netfwd.log").path
        var actions: posix_spawn_file_actions_t?
        posix_spawn_file_actions_init(&actions)
        posix_spawn_file_actions_adddup2(&actions, fd, 3)
        posix_spawn_file_actions_addclose(&actions, other)
        posix_spawn_file_actions_addopen(&actions, 1, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_addopen(&actions, 2, logPath, O_WRONLY | O_CREAT | O_TRUNC, 0o644)
        let cargs: [UnsafeMutablePointer<CChar>?] = args.map { strdup($0) } + [nil]
        defer { cargs.forEach { free($0) } }
        var pid: pid_t = 0
        let rc = posix_spawn(&pid, o.netfwd, &actions, nil, cargs, environ)
        posix_spawn_file_actions_destroy(&actions)
        if rc != 0 {
            note("netfwd did not start: \(rc)")
            return false
        }
        fwdPid = pid
        return true
    }

    func stopForwarder() {
        guard fwdPid > 0 else { return }
        kill(fwdPid, SIGTERM)
        var status: Int32 = 0
        for _ in 0..<50 {
            if waitpid(fwdPid, &status, WNOHANG) == fwdPid { break }
            usleep(100_000)
        }
        fwdPid = 0
        if let data = try? Data(contentsOf: o.outDir.appendingPathComponent("netfwd-stats.json")),
           let stats = try? JSONSerialization.jsonObject(with: data) {
            result["netfwd"] = stats
        }
    }

    // ---- the machine ------------------------------------------------------

    func start() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 900) {
            self.note("watchdog: not finished after 900 s")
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

        let net = o.hold == 0
        var vmEnd: Int32 = -1
        if net {
            let (a, b) = try makePair()
            guard startForwarder(b, closeInChild: a) else {
                finish(2)
                return
            }
            close(b)
            vmEnd = a
        }

        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = o.cpus
        config.memorySize = UInt64(o.memoryMiB) * 1024 * 1024
        let boot = VZLinuxBootLoader(kernelURL: o.imageDir.appendingPathComponent("vmlinuz"))
        boot.initialRamdiskURL = o.imageDir.appendingPathComponent("initrd.img")
        boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 init=/bin/bash"
        config.bootLoader = boot
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: o.workDir.appendingPathComponent("disk.img"), readOnly: false)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading, fileHandleForWriting: serialLog)
        config.serialPorts = [serial]
        let share = VZVirtioFileSystemDeviceConfiguration(tag: "s33")
        share.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: shareURL, readOnly: false))
        config.directorySharingDevices = [share]

        if net {
            let attachment = VZFileHandleNetworkDeviceAttachment(
                fileHandle: FileHandle(fileDescriptor: vmEnd, closeOnDealloc: true))
            if o.mtu != 1500 {
                attachment.maximumTransmissionUnit = o.mtu
            }
            result["attachment_mtu"] = attachment.maximumTransmissionUnit
            let card = VZVirtioNetworkDeviceConfiguration()
            card.macAddress = VZMACAddress(string: guestMAC)!
            card.attachment = attachment
            config.networkDevices = [card]
        }
        if o.display {
            let graphics = VZVirtioGraphicsDeviceConfiguration()
            graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: 1024, heightInPixels: 768)]
            config.graphicsDevices = [graphics]
            config.keyboards = [VZUSBKeyboardConfiguration()]
            config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        }
        result["hold_s"] = o.hold
        result["touch_mib"] = o.touchMiB
        result["display"] = o.display
        try config.validate()
        vm = VZVirtualMachine(configuration: config)
        vm.delegate = self

        result["mtu"] = o.mtu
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
                if self.o.hold > 0 { self.holdUp() } else { self.setUp() }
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
        serialWrite("\(command); echo __S33_DONE_\(n)_$?__\n")
        waitSerial("__S33_DONE_\(n)_[0-9]+__", from: from, timeout: timeout,
                   every: timeout > 60 ? 1.0 : 0.05) { out in
            if out == nil { self.note("TIMEOUT command \(n): \(command)") }
            then(out)
        }
    }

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

    /// The exit status the guest printed for a command, from its output.
    func status(_ key: String) -> Int? {
        guard let out = result[key] as? String,
              let r = out.range(of: "__S33_DONE_[0-9]+_([0-9]+)__", options: .regularExpression)
        else { return nil }
        let marker = String(out[r])
        let digits = marker.split(separator: "_").filter { !$0.isEmpty }
        return digits.count >= 4 ? Int(digits[3]) : nil
    }

    // ---- the steps --------------------------------------------------------

    /// S33-M: fill some memory, say so, wait, stop.
    func holdUp() {
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 90) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 90 s")
                self.finish(3)
                return
            }
            self.result["shell_prompt_s"] = self.seconds()
            let steps: [(String, String, Double)] = [
                ("setup",
                 "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
                 + "mount -t tmpfs -o size=90% tmpfs /tmp; date -u", 30),
                ("touch",
                 "dd if=/dev/zero of=/tmp/fill bs=1M count=\(self.o.touchMiB) 2>&1 | tail -1; free -m", 120),
            ]
            self.run(steps) {
                self.result["touched_s"] = self.seconds()
                FileManager.default.createFile(
                    atPath: self.o.workDir.appendingPathComponent("touched").path, contents: Data())
                self.after(Double(self.o.hold)) {
                    self.sh("free -m", timeout: 20) { out in
                        self.result["free_at_end"] = out ?? "TIMEOUT"
                        self.finish(0)
                    }
                }
            }
        }
    }

    func setUp() {
        waitSerial("root@[^ ]*:/# ", from: 0, timeout: 90) { out in
            guard out != nil else {
                self.note("no shell prompt on the serial port within 90 s")
                self.finish(3)
                return
            }
            self.result["shell_prompt_s"] = self.seconds()
            let ifc = "$(ls /sys/class/net | grep -v '^lo$' | head -1)"
            let steps: [(String, String, Double)] = [
                ("setup",
                 "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; "
                 + "mkdir -p /dev/pts; mount -t devpts devpts /dev/pts; mount -t tmpfs tmpfs /run; "
                 + "mkdir -p /run/lock /run/sshd; mount -t tmpfs tmpfs /tmp; "
                 + "modprobe -a virtio_net virtiofs; sleep 1; date -u", 30),
                ("net",
                 "IF=\(ifc); echo if=$IF; ip link set lo up; ip link set dev $IF mtu \(self.o.mtu); "
                 + "echo mtu_rc=$?; ip link set $IF up; ip addr add \(guestIP)/24 dev $IF; "
                 + "ip route add default via \(gatewayIP); rm -f /etc/resolv.conf; "
                 + "echo nameserver \(gatewayIP) > /etc/resolv.conf; sleep 1; ip -br link; ip -br addr", 30),
                ("share", "mkdir -p /mnt/s; mount -t virtiofs s33 /mnt/s; echo mount_rc=$?; ls /mnt/s", 20),
                ("sshd",
                 "ssh-keygen -q -t ed25519 -N '' -f /tmp/hk; /usr/sbin/sshd -f /dev/null -o HostKey=/tmp/hk "
                 + "-o PidFile=/tmp/sshd.pid -o UsePAM=no -o AuthorizedKeysFile=/mnt/s/authorized_keys "
                 + "-o StrictModes=no -o ListenAddress=\(guestIP) -o PermitRootLogin=prohibit-password "
                 + "-E /tmp/sshd.log; echo sshd_rc=$?; sleep 1; ss -ltn", 30),
            ]
            self.run(steps) {
                let listening = ((self.result["sshd"] as? String) ?? "").contains("\(guestIP):22")
                self.result["sshd_listening"] = listening
                guard listening else {
                    self.note("sshd is not listening (see the sshd step)")
                    self.finish(4)
                    return
                }
                self.result["ready_s"] = self.seconds()
                FileManager.default.createFile(
                    atPath: self.o.workDir.appendingPathComponent("ready").path, contents: Data())
                self.waitDone(deadline: Date().addingTimeInterval(600))
            }
        }
    }

    /// s33n.sh writes <work>/done when its ssh tests are over.
    func waitDone(deadline: Date) {
        let doneURL = o.workDir.appendingPathComponent("done")
        if FileManager.default.fileExists(atPath: doneURL.path) {
            result["host_tests_done_s"] = seconds()
            let text = (try? String(contentsOf: doneURL, encoding: .utf8)) ?? ""
            result["host_tests_exit"] = Int(text.trimmingCharacters(in: .whitespacesAndNewlines)) ?? -1
            tryEscape()
            return
        }
        if Date() > deadline {
            note("no done file within 600 s")
            tryEscape()
            return
        }
        after(1) { self.waitDone(deadline: deadline) }
    }

    /// The guest tries to reach the gateway on other ports, an outside
    /// address, a name; every attempt should fail.
    func tryEscape() {
        let steps: [(String, String, Double)] = [
            ("escape_gateway_80", "curl -s -m 4 -o /dev/null http://\(gatewayIP)/", 15),
            ("escape_outside_80", "curl -s -m 4 -o /dev/null http://1.1.1.1/", 15),
            ("escape_name", "curl -s -m 4 -o /dev/null https://deb.debian.org/", 15),
            ("escape_gateway_22", "timeout 4 bash -c 'echo > /dev/tcp/\(gatewayIP)/22'", 15),
            ("escape_outside_53", "timeout 4 bash -c 'echo > /dev/udp/1.1.1.1/53; echo > /dev/udp/1.1.1.1/53'; sleep 1", 15),
            ("guest_counters", "IF=$(ls /sys/class/net | grep -v '^lo$' | head -1); ip -s link show $IF", 15),
        ]
        run(steps) {
            var escape: [String: Any] = [:]
            var allFailed = true
            for key in ["escape_gateway_80", "escape_outside_80", "escape_name", "escape_gateway_22"] {
                // nil: the command's end marker never came, so it did not run; that is
                // not "failed as expected".
                let rc = self.status(key)
                let failed = rc != nil && rc != 0
                if !failed { allFailed = false }
                escape[key] = ["exit": rc as Any, "failed_as_expected": failed]
            }
            self.result["escape"] = escape
            self.result["escape_all_failed"] = allFailed
            // 0 only when the host side's checks all came out right and every way
            // out failed; 6 when a way out worked, 7 when a host check did not.
            let hostOK = (self.result["host_tests_exit"] as? Int) == 0
            self.finish(!allFailed ? 6 : (hostOK ? 0 : 7))
        }
    }

    // ---- the end ----------------------------------------------------------

    func finish(_ code: Int32) {
        if finished { return }
        finished = true
        let write = {
            self.stopForwarder()
            self.result["notes"] = self.notes
            self.result["exit"] = Int(code)
            self.result["total_s"] = Date().timeIntervalSince(self.started)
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

extension Spike: VZVirtualMachineDelegate {
    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        note("the guest stopped")
        finish(5)
    }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        note("the machine stopped with an error: \(error)")
        finish(5)
    }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, networkDevice: VZNetworkDevice,
                        attachmentWasDisconnectedWithError error: Error) {
        note("the network card was disconnected: \(error)")
    }
}

let spike = Spike(parseOptions())
DispatchQueue.main.async { spike.start() }
dispatchMain()
