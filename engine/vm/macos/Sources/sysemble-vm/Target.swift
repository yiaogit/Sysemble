// `serve --mode target`: a peer target (design 0025; MP contract item 4).
//
//   sysemble-vm serve --mode target --state-dir <dir> --name <target>
//                     --disk <raw image> [--cpus 2] [--memory-mb 2048]
//                     [--display 1280x800] --control-stdin
//                     [--data-disk <file>]... [--disc <file>]
//                     [--usb-disk <file> | --usb-disk-ro <file>]...
//
// A target under test that runs beside the workspace, not in it. Unlike a
// workspace it shares no directory, has no control directory, waits for no
// handshake and (in this package) has no network card: the runtime has made
// a clone of the image in the state directory, and the machine boots it
// through EFI, its variables kept in the state directory beside it. A machine
// that a system is being installed on is one of these too (design 0031): its
// disk is empty and it has a disc; more disks and USB sticks can be there as
// well (TargetStorage.swift). It has a display, a USB keyboard and a USB
// pointer; until a `window` command opens it the picture is read from a
// placeholder window that is never ordered in (Display.swift). The serial
// console goes to <state-dir>/serial.log, written afresh at every start.
//
// The control channel is the one of `serve` (Control.swift) with commands of
// its own:
//
//   {"cmd":"status"}  {"cmd":"pause"}  {"cmd":"resume"}  {"cmd":"stop"}
//   {"cmd":"shutdown"}
//   {"cmd":"frame","path":"<file in the state dir>","known":"<seed>"}
//   {"cmd":"window","id":1,"action":"open","title":"work","lang":"zh","cause":"app"}
//   {"cmd":"keys","presses":[{"mods":["shift"],"keys":[{"code":0,"chars":"A","plain":"a","fn":false}]}],
//    "hold_ms":50,"gap_ms":50}
//   {"cmd":"pointer","actions":[{"action":"click","x":10,"y":20,"button":"left"}],"gap_ms":10}
//   {"cmd":"serial","data":"<base64>"}
//
// Every answer is one line; a refusal may say what kind it is ("kind":
// "invalid", "paused", "no_picture"). Keys and the pointer are refused while
// the machine is paused: what is sent then arrives only after it resumes
// (S33-P). `shutdown` is refused then too: a paused guest cannot act on it.
// Modifiers are sent the way a real keyboard sends them: a "flags changed"
// event carrying the device bits as well (S33-K).
//
// Lifecycle events on stdout: "ready" once the machine has started (not when
// the guest is up: there is nothing to wait for), "teardown" when it ends.
// Stopping a target is cutting its power: no shutdown is asked of the guest.
// `shutdown` asks for one: it presses the power button and says so, and what
// the guest makes of that is its own affair.
// A guest that powers off ends the helper with exit 0; an error of the
// machine with exit 1; a machine that cannot start with exit 4.

import AppKit
import Darwin
import Foundation
import Virtualization

struct TargetOptions {
    let stateDir: URL
    let name: String
    let disk: URL
    let cpus: Int
    let memoryMB: Int
    let display: DisplaySize
    /// `nil`: no network card (`network: none`).
    let network: TargetNetwork?
    /// The address of a second card, one that reaches out (design 0029);
    /// `nil`: there is none.
    let outboundMAC: String?
    /// Sound output (design 0029).
    let sound: Bool
    /// The memory to go on from instead of booting (SavedMemory.swift).
    let restore: URL?
    /// The disks beside `disk` (design 0031); usually none.
    let storage: TargetStorage
}

/// A target's network card: a datagram socket handed over by the runtime,
/// whose other end lets SSH in and nothing out (MP contract item 10).
struct TargetNetwork {
    let descriptor: Int32
    /// Six two-digit hexadecimal groups (checked when it was read).
    let mac: String
}

/// A modifier key: its key code, and the flags a real keyboard sets while it
/// is held (the device-dependent "left key" bit and 0x100 besides the flag).
private struct TargetModifier {
    let code: UInt16
    let rawDown: UInt

    static let byName: [String: TargetModifier] = [
        "shift": TargetModifier(code: 56, rawDown: 0x20102),
        "control": TargetModifier(code: 59, rawDown: 0x40101),
        "option": TargetModifier(code: 58, rawDown: 0x80120),
    ]

    /// The flags with nothing held: what a real keyboard reports after the
    /// last modifier goes up.
    static let none: UInt = 0x100
}

private struct TargetKey {
    let code: UInt16
    let chars: String
    let plain: String
    let function: Bool
}

private struct TargetPress {
    let modifiers: [TargetModifier]
    let keys: [TargetKey]
}

final class TargetServer: NSObject, VZVirtualMachineDelegate {
    private let options: TargetOptions
    private let startedAt = ISO8601DateFormatter().string(from: Date())
    private let bootID = UUID().uuidString

    private var vm: VZVirtualMachine?
    private var display: WorkspaceDisplay?
    private var displayClosed = false
    private var serialLog: FileHandle?
    private var serialInput: FileHandle?
    private let serialQueue = DispatchQueue(label: "sysemble-target-serial")
    /// Set when the machine goes: a write under way stops at the next few
    /// bytes. Read on the serial queue, so behind a lock.
    private let serialLock = NSLock()
    private var serialStopped = false

    private var signalSources: [DispatchSourceSignal] = []
    private var interruptedSignal: Int32?
    private var startFinished = false
    private var startFailure: Error?
    private var guestStopped = false
    private var runtimeFailure: Error?
    private var paused = false
    /// What `ready` and `status` say of saving (SavedMemory.swift).
    private var saveSupport = SavedMemory.notAsked
    /// Whether the window that holds the picture was ever actually on the
    /// host's screen (not whether the application was active): said in the
    /// log at the end for a test to read.
    private var everShown = false

    private let control = ControlChannel()
    private var stopRequested = false
    /// A `keys`, `pointer` or `serial` still being sent: the next one waits.
    private var busy = false
    private var waiting: [String] = []
    private var servicingControl = false

    /// Where the pointer is, in the guest's pixels; and which buttons are
    /// held.
    private var pointerAt = (x: 0, y: 0)
    private var held: Set<String> = []
    private var eventNumber = 0

    init(options: TargetOptions) {
        self.options = options
    }

    private var serialLogURL: URL { options.stateDir.appendingPathComponent("serial.log") }
    private var variablesURL: URL { options.stateDir.appendingPathComponent("efi-vars.fd") }
    private var machineIDURL: URL { options.stateDir.appendingPathComponent("machine-id") }

    func execute() -> Int32 {
        signal(SIGPIPE, SIG_IGN)
        control.start()
        installSignalHandlers()
        do {
            try VZVMBuilder.validateResources(cpus: options.cpus, memoryMB: options.memoryMB)
            guard isDirectory(options.stateDir.path) else {
                throw HelperError.paths("--state-dir is not a directory: \(options.stateDir.path)")
            }
            guard isRegularFile(options.disk.path) else {
                throw HelperError.paths("--disk is not a regular file: \(options.disk.path)")
            }
            try options.storage.check(mainDisk: options.disk.path)
            if let restore = options.restore, !isRegularFile(restore.path) {
                throw HelperError.paths("the saved memory is not a regular file: \(restore.path)")
            }
            WorkspaceDisplay.prepareApplication()
            let configuration = try buildConfiguration()
            saveSupport = SavedMemory.support(of: configuration)
            let machine = VZVirtualMachine(configuration: configuration, queue: .main)
            machine.delegate = self
            vm = machine
            display = WorkspaceDisplay(size: options.display, machine: machine)
            display?.onWindowEvent = { [weak self] payload in
                guard let self else { return }
                if payload["event"] as? String == "window",
                   payload["kind"] as? String == "close" {
                    self.held.removeAll()
                }
                self.emit(payload)
            }
            // The releases cover all three buttons, so nothing is held.
            display?.onInputsReleased = { [weak self] in
                self?.held.removeAll()
            }
            display?.onServiceTick = { [weak self] in
                guard let self else { return }
                self.serviceControl()
                if self.stopRequested || self.control.sawEOF || self.interruptedSignal != nil {
                    self.display?.cancelMenuTrackingIfStopping()
                }
            }
            display?.onSystemTerminationRequest = { [weak self] in
                guard let self else { return }
                if self.interruptedSignal == nil {
                    self.interruptedSignal = SIGTERM
                }
            }
            return run(machine)
        } catch let error as HelperError {
            writeStderr("sysemble-vm: error: \(error.message)")
            return error.code
        } catch {
            writeStderr("sysemble-vm: error: \(detailedErrorDescription(error))")
            return 4
        }
    }

    // MARK: - The machine

    private func buildConfiguration() throws -> VZVirtualMachineConfiguration {
        let configuration = VZVirtualMachineConfiguration()
        let platform = VZGenericPlatformConfiguration()
        // The same at every start, kept in the state directory.
        platform.machineIdentifier = try SavedMemory.machineIdentifier(in: machineIDURL)
        configuration.platform = platform
        configuration.cpuCount = options.cpus
        configuration.memorySize = UInt64(options.memoryMB) * 1024 * 1024

        let loader = VZEFIBootLoader()
        if FileManager.default.fileExists(atPath: variablesURL.path) {
            loader.variableStore = VZEFIVariableStore(url: variablesURL)
        } else {
            loader.variableStore = try VZEFIVariableStore(creatingVariableStoreAt: variablesURL)
        }
        configuration.bootLoader = loader

        // Cached, as for an environment's disks: with the framework's
        // default caching mode a Linux guest under the host's memory
        // pressure read pages back as zeros (S34: library and kernel pages
        // zeroed in the guest's memory; none in 24 boots once cached).
        let disk = try VZDiskImageStorageDeviceAttachment(
            url: options.disk,
            readOnly: false,
            cachingMode: .cached,
            synchronizationMode: .fsync
        )
        // The main disk comes first: it is `/dev/vda` whatever else there is.
        var disks: [VZStorageDeviceConfiguration] = [
            VZVirtioBlockDeviceConfiguration(attachment: disk),
        ]
        disks.append(contentsOf: try TargetStorageDevices.make(options.storage))
        configuration.storageDevices = disks
        configuration.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]

        // The serial log is written afresh at every boot, and goes on with a
        // machine that does; what the runtime sends goes in through a pipe.
        if options.restore == nil || !isRegularFile(serialLogURL.path) {
            try truncateFile(at: serialLogURL.path)
        }
        guard let log = FileHandle(forWritingAtPath: serialLogURL.path) else {
            throw HelperError.paths("cannot open the serial log: \(serialLogURL.path)")
        }
        _ = try? log.seekToEnd()
        let pipe = Pipe()
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: pipe.fileHandleForReading,
            fileHandleForWriting: log
        )
        configuration.serialPorts = [serial]
        serialLog = log
        serialInput = pipe.fileHandleForWriting

        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [
            VZVirtioGraphicsScanoutConfiguration(
                widthInPixels: options.display.width,
                heightInPixels: options.display.height
            ),
        ]
        configuration.graphicsDevices = [graphics]
        configuration.keyboards = [VZUSBKeyboardConfiguration()]
        configuration.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        if options.sound {
            configuration.audioDevices = [ExtraDevices.sound()]
        }
        var cards: [VZNetworkDeviceConfiguration] = []
        // A network card only when the runtime handed over its other end
        // (MP contract item 10).
        if let network = options.network {
            let attachment = VZFileHandleNetworkDeviceAttachment(
                fileHandle: FileHandle(fileDescriptor: network.descriptor, closeOnDealloc: true)
            )
            guard let mac = VZMACAddress(string: network.mac) else {
                throw HelperError.usage("--mac is not a network card address: '\(network.mac)'")
            }
            let card = VZVirtioNetworkDeviceConfiguration()
            card.macAddress = mac
            card.attachment = attachment
            cards.append(card)
        }
        // And one that reaches out only when a person said yes to it: the
        // runtime gives the address then and only then (design 0029 §3).
        if let outboundMAC = options.outboundMAC {
            cards.append(try ExtraDevices.outboundCard(mac: outboundMAC))
        }
        configuration.networkDevices = cards
        try configuration.validate()
        return configuration
    }

    private func run(_ machine: VZVirtualMachine) -> Int32 {
        writeStderr(
            "vm: target \(options.name): \(options.cpus) vCPU, \(options.memoryMB) MiB, "
                + "disk \(options.disk.path), display \(options.display.width)x\(options.display.height), "
                + "serial \(serialLogURL.path)"
        )
        for disk in options.storage.devices {
            writeStderr("vm: target \(options.name): \(disk.option.rawValue) \(disk.path)")
        }
        if let memory = options.restore {
            if let failure = SavedMemory.read(machine, from: memory, pump: WorkspaceDisplay.pump) {
                writeStderr(
                    "sysemble-vm: error: cannot restore the saved memory: \(failure.message)"
                )
                closeSerial()
                display?.destroy()
                return 4
            }
            startFinished = true
        } else {
            machine.start { [weak self] result in
                guard let self else { return }
                self.startFinished = true
                if case .failure(let error) = result {
                    self.startFailure = error
                }
            }
        }
        let deadline = Date().addingTimeInterval(60)
        while !startFinished {
            if let reason = pendingTeardownReason() {
                return teardown(reason: reason, code: 0)
            }
            if Date() >= deadline {
                writeStderr("sysemble-vm: error: the machine did not start within 60s")
                return teardown(reason: "start-timeout", code: 4)
            }
            WorkspaceDisplay.pump(0.02)
        }
        if let failure = startFailure {
            writeStderr("sysemble-vm: error: the machine failed to start: \(detailedErrorDescription(failure))")
            closeSerial()
            display?.destroy()
            return 4
        }
        var readyEvent: [String: Any] = [
            "event": "ready",
            "state": "running",
            "name": options.name,
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "boot_id": bootID,
            "started_at": startedAt,
            "save_restore": saveSupport,
        ]
        readyEvent["window"] = display?.windowSnapshot.object
            ?? WindowSnapshot(width: options.display.width, height: options.display.height).object
        display?.markReady()
        emit(readyEvent)
        while true {
            if let reason = pendingTeardownReason() {
                return teardown(reason: reason, code: 0)
            }
            if guestStopped {
                return teardown(reason: "guest-stopped", code: 0)
            }
            if let failure = runtimeFailure {
                writeStderr("sysemble-vm: error: the machine stopped with an error: \(detailedErrorDescription(failure))")
                return teardown(reason: "error", code: 1)
            }
            WorkspaceDisplay.pump(0.01)
            if display?.shown == true && !everShown {
                everShown = true
                writeStderr("sysemble-vm: warning: the window of the picture is on the screen")
            }
        }
    }

    private func pendingTeardownReason() -> String? {
        serviceControl()
        if let signal = interruptedSignal {
            return signal == SIGINT ? "sigint" : "sigterm"
        }
        if control.sawEOF { return "stdin-eof" }
        if stopRequested { return "stop-command" }
        return nil
    }

    /// Cut the power, let the view go, say so, end.
    private func teardown(reason: String, code: Int32) -> Int32 {
        display?.cancelTyping(.stop)
        let endingDisplay = display
        if let machine = vm, machine.state != .stopped, machine.state != .error {
            var finished = false
            machine.stop { _ in finished = true }
            let deadline = Date().addingTimeInterval(10)
            while !finished && machine.state != .stopped && Date() < deadline {
                WorkspaceDisplay.pump(0.02)
            }
        }
        display?.failPendingWindowCommands()
        display?.destroy()
        display = nil
        displayClosed = true
        closeSerial()
        emit(["event": "teardown", "reason": reason, "state": "stopped", "paused": false])
        writeStderr("sysemble-vm: display: \(everShown ? "was shown" : "never shown")")
        writeStderr("sysemble-vm: teardown: \(reason)")
        endingDisplay?.finishSystemTerminationIfWaiting()
        return code
    }

    private func closeSerial() {
        serialLock.lock()
        serialStopped = true
        serialLock.unlock()
        // A write under way gives up within a few bytes; then the input
        // goes.
        serialQueue.sync {
            try? serialInput?.close()
            serialInput = nil
        }
        try? serialLog?.synchronize()
        try? serialLog?.close()
        serialLog = nil
    }

    private func installSignalHandlers() {
        for signalNumber in [SIGINT, SIGTERM] {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
            source.setEventHandler { [weak self] in
                if self?.interruptedSignal == nil {
                    self?.interruptedSignal = signalNumber
                }
            }
            source.resume()
            signalSources.append(source)
        }
    }

    // MARK: - The control channel

    private func serviceControl() {
        guard !servicingControl else { return }
        servicingControl = true
        defer { servicingControl = false }
        while let line = control.takeLine() {
            waiting.append(line)
        }
        while !busy, !waiting.isEmpty {
            handle(waiting.removeFirst())
        }
    }

    private func handle(_ line: String) {
        guard let data = line.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let name = object["cmd"] as? String
        else {
            refuse("", "malformed command line: expected one JSON object with \"cmd\"")
            return
        }
        switch name {
        case "status":
            let currentSize = display?.currentDisplaySize ?? options.display
            let window = display?.windowSnapshot
                ?? WindowSnapshot(width: options.display.width, height: options.display.height)
            reply(name, [
                "display": [
                    "width": currentSize.width,
                    "height": currentSize.height,
                    "shown": display?.shown ?? false,
                ],
                "window": window.object,
                "save_restore": saveSupport,
            ])
        case "save":
            save(name, object)
        case "pause":
            setPaused(true, name)
        case "resume":
            setPaused(false, name)
        case "stop":
            display?.cancelTyping(.stop)
            stopRequested = true
            reply(name)
        case "shutdown":
            pressPower(name)
        case "frame":
            frame(name, object)
        case "window":
            windowCommand(name, object)
        case "test-window":
            guard ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_ACTIONS"] == "1" else {
                refuse(name, "unknown command: \(name)")
                return
            }
            guard let display else {
                emit(["ok": false, "cmd": "test-window", "do": object["do"] ?? "",
                      "error": "no display for the test-window action"])
                return
            }
            var reply = display.testWindowAction(object)
            reply["cmd"] = "test-window"
            reply["targetHeld"] = held.sorted()
            reply["targetPointer"] = [pointerAt.x, pointerAt.y]
            emit(reply)
        case "keys":
            keys(name, object)
        case "pointer":
            pointer(name, object)
        case "serial":
            serial(name, object)
        default:
            refuse(name, "unknown command: \(name)")
        }
    }

    private func reply(_ name: String, _ extra: [String: Any] = [:]) {
        var payload: [String: Any] = ["ok": true, "cmd": name, "state": "running", "paused": paused]
        for (key, value) in extra {
            payload[key] = value
        }
        emit(payload)
    }

    private func refuse(_ name: String, _ error: String, kind: String? = nil) {
        var payload: [String: Any] = ["ok": false, "cmd": name, "error": error]
        if let kind {
            payload["kind"] = kind
        }
        emit(payload)
    }

    private func emit(_ object: [String: Any]) {
        guard var data = try? JSONSerialization.data(
            withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]
        ) else {
            writeStderr("sysemble-vm: error: cannot encode a line for stdout")
            return
        }
        data.append(0x0A)
        writeIgnoringErrors(data, to: STDOUT_FILENO)
    }

    private func setPaused(_ wanted: Bool, _ name: String) {
        guard let machine = vm else {
            refuse(name, "no machine")
            return
        }
        if let why = change(machine, toPaused: wanted) {
            refuse(name, why)
        } else {
            reply(name)
        }
    }

    /// Pause the machine or let it go on, and wait for that; why it did not
    /// happen, or nothing.
    private func change(_ machine: VZVirtualMachine, toPaused wanted: Bool) -> String? {
        if wanted == paused { return nil }
        // Before the pause: a paused machine takes no key releases.
        if wanted { display?.cancelTyping(.pause) }
        var finished = false
        var failure: Error?
        if wanted {
            machine.__pause { error in failure = error; finished = true }
        } else {
            machine.__resume { error in failure = error; finished = true }
        }
        let deadline = Date().addingTimeInterval(10)
        while !finished && Date() < deadline {
            WorkspaceDisplay.pump(0.002)
        }
        if !finished {
            return "\(wanted ? "pause" : "resume") did not finish within 10s"
        }
        if let failure {
            return detailedErrorDescription(failure)
        }
        paused = wanted
        return nil
    }

    /// `shutdown`: press the power button. The answer says that it was
    /// pressed; whether the guest does anything about it is seen when the
    /// machine ends, or does not.
    private func pressPower(_ name: String) {
        guard !paused else {
            refuse(name, "the machine is paused", kind: "paused")
            return
        }
        guard let machine = vm, machine.canRequestStop else {
            refuse(name, "the machine cannot be asked to shut down")
            return
        }
        do {
            try machine.requestStop()
        } catch {
            refuse(name, "the machine was not asked to shut down: \(detailedErrorDescription(error))")
            return
        }
        reply(name)
    }

    /// `save`: pause, write the memory, stay paused. Stopping a target cuts
    /// its power in any case.
    private func save(_ name: String, _ object: [String: Any]) {
        let started = monotonicMillis()
        func refuseSave(_ error: String, _ kind: String) {
            emit(["ok": false, "cmd": name, "error": error, "kind": kind, "paused": paused])
        }
        guard let path = object["path"] as? String, !path.isEmpty else {
            refuseSave("save needs a string field \"path\"", "invalid")
            return
        }
        guard let machine = vm, startFinished else {
            refuseSave("no machine", "failed")
            return
        }
        guard saveSupport["supported"] as? Bool == true else {
            refuseSave(
                saveSupport["error"] as? String ?? "this machine's memory cannot be saved",
                "unsupported"
            )
            return
        }
        if let why = SavedMemory.refusal(of: path, stateDir: options.stateDir) {
            refuseSave(why, "invalid")
            return
        }
        let wasPaused = paused
        if let why = change(machine, toPaused: true) {
            refuseSave(why, "failed")
            return
        }
        let pauseMillis = monotonicMillis() - started
        switch SavedMemory.write(machine, to: path, pump: WorkspaceDisplay.pump) {
        case .success(let bytes):
            reply(name, [
                "ms": monotonicMillis() - started, "pause_ms": pauseMillis, "bytes": bytes,
            ])
        case .failure(let failure):
            if !wasPaused, let why = change(machine, toPaused: false) {
                writeStderr(
                    "sysemble-vm: warning: after a save that failed the machine does not go on: \(why)"
                )
            }
            refuseSave(failure.message, failure.kind)
        }
    }

    private func frame(_ name: String, _ object: [String: Any]) {
        guard let path = object["path"] as? String, !path.isEmpty else {
            refuse(name, "frame needs a string field \"path\"", kind: "invalid")
            return
        }
        guard let display else {
            refuse(name, displayClosed ? "the machine has stopped" : "no picture yet", kind: "no_picture")
            return
        }
        guard isFile(path, directlyIn: options.stateDir) else {
            refuse(name, "the path is not a file in the state directory", kind: "invalid")
            return
        }
        switch display.frame(to: path, known: object["known"] as? String) {
        case .unchanged(let seed, let width, let height):
            reply(name, ["unchanged": true, "seed": seed, "width": width, "height": height])
        case .written(let seed, let width, let height, let bytes):
            reply(name, ["seed": seed, "width": width, "height": height, "bytes": bytes])
        case .noPicture:
            refuse(name, "no picture yet", kind: "no_picture")
        case .failed(let reason):
            refuse(name, reason)
        }
    }

    private func windowCommand(_ name: String, _ object: [String: Any]) {
        let windowID = object["id"] as? Int
        let parsed: WindowCommand
        switch WindowCommand.parse(object) {
        case .success(let command): parsed = command
        case .failure(let message):
            emitWindowFailure(id: windowID, error: message,
                              snapshot: display?.windowSnapshot)
            return
        }
        guard let display else {
            emitWindowFailure(
                id: parsed.id,
                error: displayClosed ? "the machine has stopped" : "the machine is not ready",
                snapshot: display?.windowSnapshot
                    ?? WindowSnapshot(width: options.display.width, height: options.display.height)
            )
            return
        }
        let started = monotonicMillis()
        display.submitWindowCommand(parsed) { [weak self] outcome in
            guard let self else { return }
            if outcome.ok {
                self.emit([
                    "ok": true, "cmd": "window", "id": parsed.id,
                    "ms": monotonicMillis() - started, "window": outcome.window.object,
                ])
            } else {
                self.emitWindowFailure(
                    id: parsed.id, error: outcome.error ?? "window command failed",
                    snapshot: outcome.window
                )
            }
        }
    }

    private func emitWindowFailure(id: Int?, error: String, snapshot: WindowSnapshot?) {
        var payload: [String: Any] = ["ok": false, "cmd": "window", "error": error]
        if let id { payload["id"] = id }
        if let snapshot { payload["window"] = snapshot.object }
        emit(payload)
    }

    // MARK: - Keys

    private func keys(_ name: String, _ object: [String: Any]) {
        guard let list = object["presses"] as? [[String: Any]] else {
            refuse(name, "keys needs an array \"presses\"", kind: "invalid")
            return
        }
        var presses: [TargetPress] = []
        for item in list {
            let names = item["mods"] as? [String] ?? []
            var modifiers: [TargetModifier] = []
            for modifier in names {
                guard let known = TargetModifier.byName[modifier] else {
                    refuse(name, "no modifier \(modifier)", kind: "invalid")
                    return
                }
                modifiers.append(known)
            }
            var keys: [TargetKey] = []
            for key in item["keys"] as? [[String: Any]] ?? [] {
                guard let code = key["code"] as? Int, (0...127).contains(code) else {
                    refuse(name, "a key without a code from 0 to 127", kind: "invalid")
                    return
                }
                keys.append(TargetKey(
                    code: UInt16(code),
                    chars: key["chars"] as? String ?? "",
                    plain: key["plain"] as? String ?? "",
                    function: key["fn"] as? Bool ?? false
                ))
            }
            presses.append(TargetPress(modifiers: modifiers, keys: keys))
        }
        guard !paused else {
            refuse(name, "the machine is paused", kind: "paused")
            return
        }
        let hold = Double(object["hold_ms"] as? Int ?? 50) / 1000
        let gap = Double(object["gap_ms"] as? Int ?? 50) / 1000
        let step = 0.03
        var steps: [(TimeInterval, () -> Void)] = []
        for press in presses {
            var flags: UInt = 0
            for modifier in press.modifiers {
                flags |= modifier.rawDown
                let now = flags
                steps.append((step, { self.sendFlags(modifier.code, now) }))
            }
            let keyFlags = flags
            for (index, key) in press.keys.enumerated() {
                steps.append((index == 0 && press.modifiers.isEmpty ? 0 : step, {
                    self.sendKey(key, down: true, flags: keyFlags)
                }))
            }
            for (index, key) in press.keys.reversed().enumerated() {
                steps.append((index == 0 ? hold : step, {
                    self.sendKey(key, down: false, flags: keyFlags)
                }))
            }
            for modifier in press.modifiers.reversed() {
                flags &= ~modifier.rawDown
                let now = flags == 0 ? TargetModifier.none : flags | TargetModifier.none
                steps.append((step, { self.sendFlags(modifier.code, now) }))
            }
            steps.append((gap, {}))
        }
        sequence(steps) { self.reply(name, ["sent": presses.count]) }
    }

    private func sendFlags(_ code: UInt16, _ raw: UInt) {
        deliver(NSEvent.keyEvent(
            with: .flagsChanged, location: .zero,
            modifierFlags: NSEvent.ModifierFlags(rawValue: raw),
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: display?.windowNumber ?? 0, context: nil,
            characters: "", charactersIgnoringModifiers: "",
            isARepeat: false, keyCode: code
        ))
    }

    private func sendKey(_ key: TargetKey, down: Bool, flags: UInt) {
        var modifierFlags = NSEvent.ModifierFlags(rawValue: flags)
        if key.function {
            modifierFlags.insert(.function)
        }
        deliver(NSEvent.keyEvent(
            with: down ? .keyDown : .keyUp, location: .zero,
            modifierFlags: modifierFlags,
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: display?.windowNumber ?? 0, context: nil,
            characters: key.chars, charactersIgnoringModifiers: key.plain,
            isARepeat: false, keyCode: key.code
        ))
    }

    // MARK: - The pointer

    private func pointer(_ name: String, _ object: [String: Any]) {
        guard let actions = object["actions"] as? [[String: Any]] else {
            refuse(name, "pointer needs an array \"actions\"", kind: "invalid")
            return
        }
        let current = display?.currentDisplaySize ?? options.display
        let width = current.width
        let height = current.height
        // Every position is checked before anything is sent.
        for action in actions {
            if let x = action["x"] as? Int, let y = action["y"] as? Int,
               !(0..<width).contains(x) || !(0..<height).contains(y) {
                refuse(
                    name,
                    "(\(x),\(y)) is outside the \(width)x\(height) screen; nothing was sent",
                    kind: "invalid"
                )
                return
            }
            let kind = action["action"] as? String ?? ""
            if ["press", "release", "click"].contains(kind),
               !["left", "right", "middle"].contains(action["button"] as? String ?? "") {
                refuse(name, "a \(kind) without a button", kind: "invalid")
                return
            }
            if !["move", "press", "release", "click", "scroll"].contains(kind) {
                refuse(name, "no pointer action \(kind)", kind: "invalid")
                return
            }
        }
        guard !paused else {
            refuse(name, "the machine is paused", kind: "paused")
            return
        }
        let clamped = clampedWindowPointer(
            x: pointerAt.x, y: pointerAt.y, width: width, height: height
        )
        pointerAt = clamped
        let gap = Double(object["gap_ms"] as? Int ?? 10) / 1000
        var steps: [(TimeInterval, () -> Void)] = []
        for action in actions {
            let x = action["x"] as? Int ?? 0
            let y = action["y"] as? Int ?? 0
            let button = action["button"] as? String ?? "left"
            switch action["action"] as? String ?? "" {
            case "move":
                steps.append((gap, { self.moveTo(x, y, width: width, height: height) }))
            case "press":
                steps.append((gap, { self.button(button, down: true, width: width, height: height) }))
            case "release":
                steps.append((gap, { self.button(button, down: false, width: width, height: height) }))
            case "click":
                steps.append((gap, { self.moveTo(x, y, width: width, height: height) }))
                steps.append((gap, { self.button(button, down: true, width: width, height: height) }))
                steps.append((gap, { self.button(button, down: false, width: width, height: height) }))
            default:
                let lines = action["lines"] as? Int ?? 0
                for _ in 0..<min(abs(lines), 200) {
                    steps.append((gap, { self.scroll(lines > 0 ? -1 : 1) }))
                }
            }
        }
        sequence(steps) {
            self.reply(name, ["sent": actions.count, "width": width, "height": height])
        }
    }

    /// The window's coordinates of a guest pixel: from the bottom, at the
    /// pixel's middle, mapped into the range of the view (which changes with
    /// the uniform scale of the window).
    private func location(width: Int, height: Int) -> NSPoint {
        if let display {
            return display.pointerWindowLocation(
                x: pointerAt.x, y: pointerAt.y,
                screenWidth: width, screenHeight: height
            )
        }
        return NSPoint(x: Double(pointerAt.x) + 0.5,
                       y: Double(height - pointerAt.y) - 0.5)
    }

    private func mouseEvent(_ type: NSEvent.EventType, pressure: Float,
                            width: Int, height: Int) -> NSEvent? {
        eventNumber += 1
        return NSEvent.mouseEvent(
            with: type, location: location(width: width, height: height), modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: display?.windowNumber ?? 0, context: nil,
            eventNumber: eventNumber, clickCount: 1, pressure: pressure
        )
    }

    private func moveTo(_ x: Int, _ y: Int, width: Int, height: Int) {
        pointerAt = (x, y)
        let type: NSEvent.EventType
        if held.contains("left") {
            type = .leftMouseDragged
        } else if held.contains("right") {
            type = .rightMouseDragged
        } else if held.contains("middle") {
            type = .otherMouseDragged
        } else {
            type = .mouseMoved
        }
        deliver(mouseEvent(type, pressure: held.isEmpty ? 0 : 1, width: width, height: height))
    }

    private func button(_ name: String, down: Bool, width: Int, height: Int) {
        if down {
            held.insert(name)
        } else {
            held.remove(name)
        }
        let type: NSEvent.EventType
        switch (name, down) {
        case ("left", true): type = .leftMouseDown
        case ("left", false): type = .leftMouseUp
        case ("right", true): type = .rightMouseDown
        case ("right", false): type = .rightMouseUp
        case (_, true): type = .otherMouseDown
        default: type = .otherMouseUp
        }
        deliver(mouseEvent(type, pressure: down ? 1 : 0, width: width, height: height))
    }

    /// How many of the host's scroll lines make one step of the guest's
    /// wheel. Measured (MP R504, 2026-12-14): one host line reaches a Linux
    /// guest as a high-resolution wheel movement of 10, and a step of the
    /// ordinary wheel is 120 of those.
    private static let hostLinesPerStep: Int32 = 12

    /// One step of the wheel; `direction` is -1 (down) or 1 (up), as the
    /// host counts it.
    private func scroll(_ direction: Int32) {
        guard let event = CGEvent(
            scrollWheelEvent2Source: nil, units: .line,
            wheelCount: 1, wheel1: direction * Self.hostLinesPerStep, wheel2: 0, wheel3: 0
        ) else {
            return
        }
        deliver(NSEvent(cgEvent: event))
    }

    private func deliver(_ event: NSEvent?) {
        guard let event else {
            writeStderr("sysemble-vm: warning: an input event could not be made")
            return
        }
        display?.deliver(event)
    }

    // MARK: - The serial port

    private func serial(_ name: String, _ object: [String: Any]) {
        guard let text = object["data"] as? String, let data = Data(base64Encoded: text) else {
            refuse(name, "serial needs base64 in \"data\"", kind: "invalid")
            return
        }
        guard !paused else {
            refuse(name, "the machine is paused", kind: "paused")
            return
        }
        guard let input = serialInput else {
            refuse(name, "the machine has stopped")
            return
        }
        busy = true
        let bytes = [UInt8](data)
        serialQueue.async {
            // A few bytes at a time: a console drops or doubles what comes
            // in one burst.
            var index = 0
            while index < bytes.count {
                self.serialLock.lock()
                let stopped = self.serialStopped
                self.serialLock.unlock()
                if stopped { break }
                let end = min(index + 8, bytes.count)
                do {
                    try input.write(contentsOf: Data(bytes[index..<end]))
                } catch {
                    break
                }
                usleep(8000)
                index = end
            }
            let sent = index
            DispatchQueue.main.async {
                self.busy = false
                self.reply(name, ["sent": sent])
            }
        }
    }

    // MARK: - Timed steps

    /// Run `steps` in order on the main queue, each after its delay, then
    /// `done`. Other commands wait meanwhile (`busy`).
    private func sequence(_ steps: [(TimeInterval, () -> Void)], done: @escaping () -> Void) {
        busy = true
        var remaining = steps[...]
        func next() {
            guard let (delay, step) = remaining.first else {
                busy = false
                done()
                return
            }
            remaining = remaining.dropFirst()
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                step()
                next()
            }
        }
        next()
    }

    // MARK: - VZVirtualMachineDelegate

    @objc(guestDidStopVirtualMachine:)
    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        guestStopped = true
    }

    @objc(virtualMachine:didStopWithError:)
    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        runtimeFailure = error
    }
}
