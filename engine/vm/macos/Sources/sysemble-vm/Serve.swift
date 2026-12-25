// `serve`: long-running dev environment VM for `sysemble env up` (P2-a2, M1-K5).
//
// Contract: docs/plan/M1-contract.md K5 (control channel, teardown, extra disks,
// mode, --no-repo) plus the frozen device set from P2-a2.
//
//   sysemble-vm serve --image-dir <dir> --state-dir <dir> --name <env>
//                     [--repo <dir> | --no-repo]
//                     [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                     [--mac <addr>] [--mode env|runner]
//                     [--extra-disk <path>[:ro]]...
//                     [--control-stdin] [--shutdown-timeout 10] [--json]
//
// * The kernel cmdline is the frozen `run` cmdline plus `sysemble.mode=env`.
//   `--mode runner` appends `sysemble.runner=1` after it.
// * virtiofs: repo (read-write) at /work unless --no-repo, control (read-write)
//   at /run/sysemble.
// * The control directory is `<state-dir>/control`; the disk is
//   `<state-dir>/vm-disk.img` (APFS-cloned once, then reused); the serial log is
//   `<state-dir>/logs/serial.log`.
// * Readiness: the guest writes `ready`, `ip.txt`, and `host_ed25519.pub`; a
//   failure writes `failed` with a one-line reason. `state.json` is written
//   atomically before this process reports ready.
// * `--control-stdin`: stdout becomes one complete JSON object per line. Lines
//   carrying "cmd" are replies to control commands; lines carrying "event" are
//   lifecycle events ("ready", "teardown"). Nothing else is written to stdout.
//   stderr keeps the human-readable log.
// * Teardown (stdin EOF, `stop`, or SIGTERM/SIGINT): resume if paused, request a
//   graceful guest shutdown, wait --shutdown-timeout seconds, force stop, write
//   state.json with stop_reason/shutdown_graceful/shutdown_ms, exit 0.
// * No SSH client, no port proxy, no vsock (the host connects over VZ NAT).

import Darwin
import Foundation
import Virtualization

/// One `--extra-disk`: a raw disk image and whether it is attached read-only.
struct ExtraDisk {
    let url: URL
    let readOnly: Bool
}

struct ServeOptions {
    let imageDir: URL
    /// nil with --no-repo: no repository share is attached.
    let repo: URL?
    /// --repo-ro: the repository share is read-only (host-enforced).
    let repoReadOnly: Bool
    let stateDir: URL
    let name: String
    let cpus: Int
    let memoryMB: Int
    let readyTimeout: TimeInterval
    let mac: String?
    let json: Bool
    let controlStdin: Bool
    let shutdownTimeout: TimeInterval
    let mode: ServeMode
    /// --egress on|off; runner mode ignores the generic marker and rule.
    let egress: EgressMode
    let extraDisks: [ExtraDisk]
    /// --display <W>x<H>: the workspace has a display (design 0024); never in
    /// runner mode.
    let display: DisplaySize?
    /// --sound: sound output (ExtraDevices.swift); only with a display.
    let sound: Bool
    /// --net-fd: what the network card is attached to instead of the host's
    /// network (SealedCard.swift); nil in every other machine.
    let netDescriptor: Int32?
    /// --restore: the memory to go on from instead of booting
    /// (SavedMemory.swift); only with a display.
    let restore: URL?
}

final class VMServeRunner: NSObject, VZVirtualMachineDelegate {
    private enum Lifecycle: String {
        case starting
        case running
        case stopped
        case failed
        case crashed
    }

    private enum WaitOutcome {
        case started
        case ready(String)
        case failed(String)
        case timeout
        case interrupted(Int32)
        case stopped(String)
        case controlEOF
        case stopCommand
    }

    private struct VMOpOutcome {
        let ok: Bool
        let millis: Int
        let error: String?
    }

    private struct StopOutcome {
        let graceful: Bool
        let millis: Int
        let state: String
        let message: String?
    }

    private let options: ServeOptions
    private let fileManager = FileManager.default
    private let startedAt = ISO8601DateFormatter().string(from: Date())
    private let bootID = UUID().uuidString

    private var vm: VZVirtualMachine?
    /// The workspace's display, when it was started with `--display`.
    private var display: WorkspaceDisplay?
    /// The machine stopped and the display went with it.
    private var displayClosed = false
    /// The last window state seen, for a failure reply after the display
    /// object has been torn down.
    private var lastWindowSnapshot: WindowSnapshot?
    private var serialRead: FileHandle?
    private var serialWrite: FileHandle?
    private var signalSources: [DispatchSourceSignal] = []
    private var interruptedSignal: Int32?

    private var startFinished = false
    private var startFailure: Error?
    private var guestStopped = false
    private var runtimeFailure: Error?

    private var lifecycle: Lifecycle = .starting
    private var guestIP: String?
    private var ready = false
    private var paused = false
    /// The memory has been written and the machine has not run since: what a
    /// `stop` does then is cut the power, or the guest would write to a disk
    /// its memory no longer belongs to.
    private var saved = false
    /// What `ready` and `status` say of saving (SavedMemory.swift).
    private var saveSupport = SavedMemory.notAsked

    private let control = ControlChannel()
    private var controlStarted = false
    private var stopRequested = false
    private var servicingControl = false

    init(options: ServeOptions) {
        self.options = options
    }

    // MARK: - Paths

    private var controlDir: URL {
        options.stateDir.appendingPathComponent("control", isDirectory: true)
    }

    private var readyURL: URL { controlDir.appendingPathComponent("ready") }
    private var failedURL: URL { controlDir.appendingPathComponent("failed") }
    private var ipURL: URL { controlDir.appendingPathComponent("ip.txt") }
    private var hostKeyURL: URL { controlDir.appendingPathComponent("host_ed25519.pub") }
    private var bootstrapLogURL: URL { controlDir.appendingPathComponent("bootstrap.log") }
    private var serialLogURL: URL {
        options.stateDir.appendingPathComponent("logs", isDirectory: true)
            .appendingPathComponent("serial.log")
    }
    private var stateURL: URL { options.stateDir.appendingPathComponent("state.json") }
    private var diskURL: URL { options.stateDir.appendingPathComponent("vm-disk.img") }
    private var machineIDURL: URL { options.stateDir.appendingPathComponent("machine-id") }

    // MARK: - Entry point

    func execute() -> Int32 {
        if options.controlStdin {
            // The parent owns the read end of our stdout pipe. Once it exits,
            // writing a late "teardown" event gets EPIPE; without this the
            // default SIGPIPE action would kill us before state.json is written.
            signal(SIGPIPE, SIG_IGN)
            control.start()
            controlStarted = true
        }
        installSignalHandlers()

        do {
            try VZVMBuilder.validateResources(cpus: options.cpus, memoryMB: options.memoryMB)
            try validateInputs()
            try prepareStateDirectory()
            // Write a `starting` record before doing any slow work. `env up`
            // reads state.json to prove that a recorded pid is this helper
            // (M0-C6/L2); without this, an interrupted boot has no boot_id.
            guard writeState(.starting) else {
                throw HelperError.paths("cannot write \(stateURL.path)")
            }
            try prepareControl()

            if let reason = pendingTeardownReason() {
                return teardown(reason: reason)
            }
            if let signal = interruptedSignal {
                return teardown(reason: signalReason(signal))
            }

            let diskImage = try prepareDisk()
            if let reason = pendingTeardownReason() {
                return teardown(reason: reason)
            }
            if let signal = interruptedSignal {
                return teardown(reason: signalReason(signal))
            }

            if options.display != nil {
                // Before the machine exists: the application object. From
                // here on `pump` takes and sends events (see Display.swift).
                WorkspaceDisplay.prepareApplication()
            }
            let configuration = try buildConfiguration(diskImage: diskImage)
            if let reason = pendingTeardownReason() {
                return teardown(reason: reason)
            }
            if let signal = interruptedSignal {
                return teardown(reason: signalReason(signal))
            }

            let virtualMachine = VZVirtualMachine(configuration: configuration, queue: .main)
            virtualMachine.delegate = self
            vm = virtualMachine
            if let size = options.display {
                display = WorkspaceDisplay(size: size, machine: virtualMachine)
                display?.onWindowEvent = { [weak self] payload in
                    self?.emitEvent(payload)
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
            }

            return runVM(virtualMachine)
        } catch let error as HelperError {
            return failEarly(with: error)
        } catch {
            return failEarly(with: HelperError(code: 1, message: "unexpected failure: \(error)"))
        }
    }

    // MARK: - Validation (exit 3)

    private func validateInputs() throws {
        guard isDirectory(options.imageDir.path) else {
            throw HelperError.paths("image directory not found: \(options.imageDir.path)")
        }
        for name in ["disk.img", "vmlinuz", "initrd.img"] {
            let path = options.imageDir.appendingPathComponent(name).path
            guard isRegularFile(path) else {
                throw HelperError.paths(
                    "image is incomplete: missing regular file \(path) "
                        + "(expected disk.img, vmlinuz, initrd.img)"
                )
            }
        }
        let diskPath = options.imageDir.appendingPathComponent("disk.img").path
        if let size = fileSize(diskPath), size % 512 != 0 {
            throw HelperError.paths(
                "disk.img size \(size) is not a multiple of 512 bytes: \(diskPath)"
            )
        }
        if let repo = options.repo {
            guard isDirectory(repo.path) else {
                throw HelperError.paths("repository directory not found: \(repo.path)")
            }
        }
        guard !options.name.isEmpty, !options.name.contains("/") else {
            throw HelperError.usage("--name must be a non-empty environment name without '/'")
        }
        if let restore = options.restore {
            guard isRegularFileStrict(restore.path) else {
                throw HelperError.paths("the saved memory is not a regular file: \(restore.path)")
            }
        }
        for (index, extra) in options.extraDisks.enumerated() {
            guard isRegularFileStrict(extra.url.path) else {
                throw HelperError.paths(
                    "extra disk \(index + 2) is missing or not a regular file: "
                        + extra.url.path
                )
            }
        }
    }

    /// Unlike `isRegularFile`, this rejects FIFOs, sockets and devices, not just
    /// directories: `--extra-disk` must be a raw disk image file.
    private func isRegularFileStrict(_ path: String) -> Bool {
        guard let attributes = try? fileManager.attributesOfItem(atPath: path) else {
            return false
        }
        return (attributes[.type] as? FileAttributeType) == .typeRegular
    }

    private func prepareStateDirectory() throws {
        for directory in [options.stateDir, controlDir,
                          options.stateDir.appendingPathComponent("logs", isDirectory: true)] {
            do {
                try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
            } catch {
                throw HelperError.paths("cannot create \(directory.path): \(error)")
            }
        }
    }

    /// The host writes `authorized_keys` and `uid_gid` before boot; readiness and
    /// failure markers from a previous boot must never leak into this one.
    private func prepareControl() throws {
        // A guest that goes on has written them long ago and does not again.
        guard options.restore == nil else { return }
        for stale in ["ready", "failed", "ip.txt", "host_ed25519.pub", "bootstrap.log"] {
            let url = controlDir.appendingPathComponent(stale)
            guard fileManager.fileExists(atPath: url.path) else { continue }
            do {
                try fileManager.removeItem(at: url)
            } catch {
                throw HelperError.paths("cannot remove stale \(url.path): \(error)")
            }
        }
    }

    private func prepareDisk() throws -> URL {
        let source = options.imageDir.appendingPathComponent("disk.img")
        if fileManager.fileExists(atPath: diskURL.path) {
            writeStderr("disk: reusing \(diskURL.path)")
            return diskURL
        }

        let sourceSize = fileSize(source.path) ?? 0
        var cloneIssue = "cp -c could not be launched"
        if let result = runProcess("/bin/cp", ["-c", source.path, diskURL.path]) {
            if result.status == 0,
               let clonedSize = fileSize(diskURL.path),
               clonedSize == sourceSize {
                writeStderr("disk: APFS clone \(source.path) -> \(diskURL.path)")
                return diskURL
            }
            if result.status != 0 {
                let detail = result.stderr.trimmingCharacters(in: .whitespacesAndNewlines)
                cloneIssue = "cp -c exited \(result.status)"
                if !detail.isEmpty {
                    cloneIssue += ": \(detail.prefix(200))"
                }
            } else {
                cloneIssue = "cp -c produced a file with an unexpected size"
            }
        }

        if fileManager.fileExists(atPath: diskURL.path) {
            try? fileManager.removeItem(at: diskURL)
        }
        do {
            try fileManager.copyItem(at: source, to: diskURL)
        } catch {
            throw HelperError.paths(
                "cannot copy disk image \(source.path) -> \(diskURL.path): \(error)"
            )
        }
        writeStderr(
            "disk: full copy \(source.path) -> \(diskURL.path) "
                + "(APFS clone unavailable: \(cloneIssue))"
        )
        return diskURL
    }

    private func buildConfiguration(diskImage: URL) throws -> VZVirtualMachineConfiguration {
        do {
            if options.restore == nil {
                try truncateFile(at: serialLogURL.path)
            }
        } catch {
            throw HelperError.paths(
                "cannot truncate serial log \(serialLogURL.path): \(error)"
            )
        }
        guard let writeHandle = FileHandle(forWritingAtPath: serialLogURL.path) else {
            throw HelperError.paths(
                "cannot open serial log for writing: \(serialLogURL.path)"
            )
        }
        if options.restore != nil {
            _ = try? writeHandle.seekToEnd()
        }
        guard let readHandle = try openSerialInput(writeHandle: writeHandle) else {
            try? writeHandle.close()
            throw HelperError.paths("cannot open the serial input side")
        }
        do {
            let configuration = try VZVMBuilder.makeServeConfiguration(
                imageDirectory: options.imageDir,
                diskImage: diskImage,
                repo: options.repo,
                repoReadOnly: options.repoReadOnly,
                control: controlDir,
                extraDisks: options.extraDisks,
                mode: options.mode,
                egress: options.egress,
                cpus: options.cpus,
                memoryMB: options.memoryMB,
                mac: options.mac,
                display: options.display,
                sound: options.sound,
                netDescriptor: options.netDescriptor,
                serialRead: readHandle,
                serialWrite: writeHandle
            )
            serialRead = readHandle
            serialWrite = writeHandle
            if options.display != nil {
                // Kept, so that a memory can go on in this machine.
                let platform = VZGenericPlatformConfiguration()
                platform.machineIdentifier = try SavedMemory.machineIdentifier(in: machineIDURL)
                configuration.platform = platform
                saveSupport = SavedMemory.support(of: configuration)
            }
            return configuration
        } catch {
            try? readHandle.close()
            try? writeHandle.close()
            throw error
        }
    }

    /// The serial input is `/dev/null` in normal runs. The test-only
    /// `SYSEMBLE_VM_TEST_SERIAL_INPUT` hook points it at a regular file with
    /// diagnostic console commands (for example an `init=/bin/sh` boot that
    /// prints /proc/cmdline on an image without working SSH).
    private func openSerialInput(writeHandle: FileHandle) throws -> FileHandle? {
        let path = ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_SERIAL_INPUT"]
            ?? "/dev/null"
        if path == "/dev/null" {
            return FileHandle(forReadingAtPath: path)
        }
        // O_RDWR works for both a regular file and a FIFO: a FIFO opened
        // read-write neither blocks waiting for a writer nor turns into EOF,
        // so the test can send console commands after the guest shell is up.
        let fd = open(path, O_RDWR)
        guard fd >= 0 else {
            let errorNumber = errno
            try? writeHandle.close()
            throw HelperError.paths(
                "cannot open SYSEMBLE_VM_TEST_SERIAL_INPUT \(path): "
                    + String(cString: strerror(errorNumber))
            )
        }
        writeStderr("serial: test input from \(path)")
        return FileHandle(fileDescriptor: fd, closeOnDealloc: true)
    }

    // MARK: - Lifecycle

    private func runVM(_ virtualMachine: VZVirtualMachine) -> Int32 {
        let repoDescription = options.repo?.path ?? "none (--no-repo)"
        let extras = options.extraDisks.enumerated()
            .map { "\($0.offset + 2):\($0.element.url.path)\($0.element.readOnly ? ":ro" : "")" }
            .joined(separator: ", ")
        writeStderr(
            "vm: serve \(options.name): \(options.cpus) vCPU, \(options.memoryMB) MiB, "
                + "mode \(options.mode.rawValue), repo \(repoDescription), "
                + "control \(controlDir.path), mac \(options.mac ?? "random"), "
                + "extra disks [\(extras.isEmpty ? "none" : extras)], "
                + "serial \(serialLogURL.path)"
        )

        if let memory = options.restore {
            if let failure = SavedMemory.read(virtualMachine, from: memory, pump: pump) {
                return fail(
                    HelperError.vm("cannot restore the saved memory: \(failure.message)"),
                    state: .failed
                )
            }
            startFinished = true
        } else {
            virtualMachine.start { [weak self] result in
                guard let self else { return }
                self.startFinished = true
                if case .failure(let error) = result {
                    self.startFailure = error
                }
            }
        }

        switch waitForStart(timeout: min(60, options.readyTimeout)) {
        case .started, .ready:
            break
        case .failed(let message):
            return fail(
                HelperError.vm("VM failed to start: \(message)"),
                state: .failed,
                includeSerialLog: true
            )
        case .timeout:
            return fail(
                HelperError.vm(
                    "VM did not finish starting within \(Int(min(60, options.readyTimeout)))s"
                ),
                state: .failed,
                includeSerialLog: true
            )
        case .interrupted(let signal):
            return teardown(reason: signalReason(signal))
        case .stopped(let reason):
            return fail(HelperError.vm(reason), state: .failed)
        case .controlEOF:
            return teardown(reason: "stdin-eof")
        case .stopCommand:
            return teardown(reason: "stop-command")
        }

        writeStderr(
            "vm: started; waiting up to \(Int(options.readyTimeout))s for "
                + "\(readyURL.path) / \(failedURL.path)"
        )
        switch waitForGuestReady(timeout: options.readyTimeout) {
        case .started:
            return fail(
                HelperError.vm("internal error: unexpected start outcome while waiting for ready"),
                state: .failed
            )
        case .ready(let ip):
            guestIP = ip
            ready = true
            guard writeState(.running) else {
                return fail(HelperError.vm("cannot write \(stateURL.path)"), state: .failed)
            }
            display?.markReady()
            emitReady(ip)
        case .failed(let reason):
            // A guest bootstrap failure is not a VM-lifecycle failure: the
            // helper must exit 1 with state=failed (P2-a2 section 3.6).
            return fail(
                HelperError(code: 1, message: "guest bootstrap failed: \(reason)"),
                state: .failed,
                includeBootstrapLog: true,
                includeSerialLog: true
            )
        case .timeout:
            return fail(
                HelperError.vm(
                    "guest did not write ready within \(Int(options.readyTimeout))s "
                        + "(\(readyURL.path)); see \(serialLogURL.path) and \(bootstrapLogURL.path)"
                ),
                state: .failed,
                includeBootstrapLog: true,
                includeSerialLog: true
            )
        case .interrupted(let signal):
            return teardown(reason: signalReason(signal))
        case .stopped(let reason):
            return fail(
                HelperError(code: 1, message: reason),
                state: .failed,
                includeSerialLog: true
            )
        case .controlEOF:
            return teardown(reason: "stdin-eof")
        case .stopCommand:
            return teardown(reason: "stop-command")
        }

        // Stay in the foreground until the control channel ends, a `stop`
        // arrives, a signal arrives, or the VM stops. With the control channel
        // the pump is short so pause/resume/status round trips stay well under
        // the contract's 100 ms.
        let pumpInterval = options.controlStdin ? 0.01 : 0.2
        while true {
            if let reason = pendingTeardownReason() {
                return teardown(reason: reason)
            }
            if let signal = interruptedSignal {
                return teardown(reason: signalReason(signal))
            }
            if guestStopped {
                return fail(
                    HelperError(code: 1, message: "guest stopped while serving `\(options.name)`"),
                    state: .stopped
                )
            }
            if let failure = runtimeFailure {
                return fail(
                    HelperError(
                        code: 1,
                        message: "VM stopped with an error: \(detailedErrorDescription(failure))"
                    ),
                    state: .crashed
                )
            }
            pump(pumpInterval)
        }
    }

    private func waitForStart(timeout: TimeInterval) -> WaitOutcome {
        let deadline = Date().addingTimeInterval(timeout)
        while !startFinished {
            if let reason = pendingTeardownReason() {
                return reason == "stdin-eof" ? .controlEOF : .stopCommand
            }
            if let signal = interruptedSignal {
                return .interrupted(signal)
            }
            if Date() >= deadline {
                return .timeout
            }
            pump(options.controlStdin ? 0.02 : 0.05)
        }
        if let error = startFailure {
            return .failed(detailedErrorDescription(error))
        }
        guard let state = vm?.state else {
            return .failed("internal error: VM disappeared during start")
        }
        if state == .running {
            return .started
        }
        if state == .error {
            return .failed("Virtualization.framework put the VM in the error state")
        }
        return .failed("VM start finished but its state is \(state)")
    }

    private func waitForGuestReady(timeout: TimeInterval) -> WaitOutcome {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if let reason = pendingTeardownReason() {
                return reason == "stdin-eof" ? .controlEOF : .stopCommand
            }
            if let signal = interruptedSignal {
                return .interrupted(signal)
            }
            // `failed` wins over `ready`: the guest writes exactly one of them.
            if fileManager.fileExists(atPath: failedURL.path) {
                let reason = (try? String(contentsOf: failedURL, encoding: .utf8))?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                return .failed(reason.isEmpty ? "the guest wrote `failed` without a reason" : reason)
            }
            if fileManager.fileExists(atPath: readyURL.path) {
                if let outcome = readGuestAddress() {
                    return outcome
                }
            }
            if let failure = runtimeFailure {
                return .stopped("VM stopped with an error: \(detailedErrorDescription(failure))")
            }
            if guestStopped {
                return .stopped("guest stopped before writing ready")
            }
            if let state = vm?.state, state == .error {
                return .stopped("VM entered the error state")
            }
            pump(options.controlStdin ? 0.05 : 0.2)
        }
        if fileManager.fileExists(atPath: readyURL.path), let outcome = readGuestAddress() {
            return outcome
        }
        return .timeout
    }

    /// Read `ip.txt` (and `host_ed25519.pub`), validating the IPv4 address. A
    /// ready marker without a valid address is a failure, not a ready state.
    private func readGuestAddress() -> WaitOutcome? {
        // The guest writes `ip.txt` and `host_ed25519.pub` before `ready`, but
        // re-read a few times in case a reader observes a partially synced file.
        for _ in 0..<10 {
            if let text = try? String(contentsOf: ipURL, encoding: .utf8) {
                let candidate = text.trimmingCharacters(in: .whitespacesAndNewlines)
                if isValidIPv4(candidate) {
                    return .ready(candidate)
                }
                if !candidate.isEmpty {
                    return .failed("guest wrote `\(candidate)` to ip.txt, which is not IPv4")
                }
            }
            pump(0.05)
        }
        return .failed("guest wrote ready but no valid ip.txt")
    }

    private func isValidIPv4(_ value: String) -> Bool {
        var address = in_addr()
        guard !value.isEmpty else { return false }
        return inet_pton(AF_INET, value, &address) == 1
    }

    // MARK: - Control channel

    /// Drain complete stdin command lines. Runs on the main thread only.
    private func serviceControl() {
        guard !servicingControl else { return }
        servicingControl = true
        defer { servicingControl = false }
        guard controlStarted else { return }
        while let line = control.takeLine() {
            handleControlLine(line)
        }
    }

    /// Service the control channel and report why the VM should be torn down,
    /// if the parent closed stdin or sent `stop`.
    private func pendingTeardownReason() -> String? {
        guard options.controlStdin else { return nil }
        serviceControl()
        if control.sawEOF { return "stdin-eof" }
        if stopRequested { return "stop-command" }
        return nil
    }

    private func handleControlLine(_ line: String) {
        let command = ControlCommand.parse(line)
        guard let action = command.action else {
            if command.name == "window" {
                if let id = command.windowID {
                    emitWindowFailure(
                        id: id, error: command.error ?? "malformed command line",
                        snapshot: windowSnapshotOrInitial(), includeWindow: options.display != nil
                    )
                } else {
                    emitControlError(
                        cmd: command.name,
                        error: command.error ?? "malformed command line"
                    )
                }
            } else {
                emitControlError(
                    cmd: command.name,
                    error: command.error ?? "malformed command line"
                )
            }
            return
        }

        switch action {
        case .pause:
            // Before the pause: a paused machine takes no key releases.
            display?.cancelTyping(.pause)
            let outcome = pauseVM()
            if outcome.ok {
                if !writeState(.running) {
                    writeStderr("sysemble-vm: warning: paused, but cannot update \(stateURL.path)")
                }
                emitControlReply(cmd: command.name, ms: outcome.millis)
            } else {
                emitControlError(
                    cmd: command.name,
                    error: outcome.error ?? "pause failed"
                )
            }
        case .resume:
            let outcome = resumeVM()
            if outcome.ok {
                if !writeState(.running) {
                    writeStderr("sysemble-vm: warning: resumed, but cannot update \(stateURL.path)")
                }
                emitControlReply(cmd: command.name, ms: outcome.millis)
            } else {
                emitControlError(
                    cmd: command.name,
                    error: outcome.error ?? "resume failed"
                )
            }
        case .stop:
            display?.cancelTyping(.stop)
            let started = monotonicMillis()
            stopRequested = true
            emitControlReply(
                cmd: command.name,
                ms: monotonicMillis() - started
            )
        case .status:
            var extra: [String: Any] = ["ready": ready, "save_restore": saveSupport]
            if let display {
                // `shown` is whether the window is actually on the host's
                // screen now (never the application's active state).
                extra["display"] = [
                    "width": display.size.width,
                    "height": display.size.height,
                    "shown": display.shown,
                ]
                extra["window"] = display.windowJSON()
            }
            emitControlReply(cmd: command.name, ms: 0, extra: extra)
        case .frame(let path, let known):
            guard let display else {
                // Never asked for: there is none. Asked for and not made
                // yet (the machine is still being put together): no picture
                // yet, the same answer as a display the guest has not lit.
                // Asked for and gone: the machine stopped and took it along.
                let reason: String
                if options.display == nil {
                    reason = "this workspace has no display"
                } else if displayClosed {
                    reason = "the machine has stopped"
                } else {
                    reason = "no picture yet"
                }
                emitControlError(cmd: command.name, error: reason)
                return
            }
            guard isFile(path, directlyIn: options.stateDir) else {
                emitControlError(
                    cmd: command.name,
                    error: "the path is not a file in the state directory"
                )
                return
            }
            let started = monotonicMillis()
            switch display.frame(to: path, known: known) {
            case .unchanged(let seed, let width, let height):
                emitControlReply(
                    cmd: command.name,
                    ms: monotonicMillis() - started,
                    extra: ["unchanged": true, "seed": seed, "width": width, "height": height]
                )
            case .written(let seed, let width, let height, let bytes):
                emitControlReply(
                    cmd: command.name,
                    ms: monotonicMillis() - started,
                    extra: ["seed": seed, "width": width, "height": height, "bytes": bytes]
                )
            case .noPicture:
                emitControlError(cmd: command.name, error: "no picture yet")
            case .failed(let reason):
                emitControlError(cmd: command.name, error: reason)
            }
        case .save(let path):
            save(to: path)
        case .window(let windowCommand):
            handleWindowCommand(windowCommand)
        case .testWindow(let object):
            guard let display else {
                writeJSONLine([
                    "ok": false, "cmd": "test-window", "do": object["do"] ?? "",
                    "error": "no display for the test-window action",
                ])
                return
            }
            var reply = display.testWindowAction(object)
            reply["cmd"] = "test-window"
            writeJSONLine(reply)
        }
    }

    /// `save`: the machine is paused, its memory written, and it stays
    /// paused. When that fails and it was paused for this, it goes on before
    /// the answer is given.
    private func save(to path: String) {
        let started = monotonicMillis()
        func refuse(_ error: String, _ kind: String) {
            writeJSONLine([
                "ok": false, "cmd": "save", "error": error, "kind": kind, "paused": paused,
            ])
        }
        guard ready, let machine = vm else {
            refuse("the machine is not ready", "failed")
            return
        }
        guard saveSupport["supported"] as? Bool == true else {
            refuse(
                saveSupport["error"] as? String ?? "this machine's memory cannot be saved",
                "unsupported"
            )
            return
        }
        if let why = SavedMemory.refusal(of: path, stateDir: options.stateDir) {
            refuse(why, "invalid")
            return
        }
        let wasPaused = paused
        if !wasPaused {
            // Before the pause: a paused machine takes no key releases.
            display?.cancelTyping(.pause)
            let outcome = pauseVM()
            guard outcome.ok else {
                refuse(outcome.error ?? "pause failed", "failed")
                return
            }
        }
        let pauseMillis = monotonicMillis() - started
        switch SavedMemory.write(machine, to: path, pump: pump) {
        case .success(let bytes):
            saved = true
            if !writeState(.running) {
                writeStderr("sysemble-vm: warning: saved, but cannot update \(stateURL.path)")
            }
            emitControlReply(
                cmd: "save", ms: monotonicMillis() - started,
                extra: ["pause_ms": pauseMillis, "bytes": bytes]
            )
        case .failure(let failure):
            if !wasPaused {
                let outcome = resumeVM()
                if !outcome.ok {
                    writeStderr(
                        "sysemble-vm: warning: after a save that failed the machine does not go on: "
                            + (outcome.error ?? "unknown error")
                    )
                }
            }
            refuse(failure.message, failure.kind)
        }
    }

    private func windowSnapshotOrInitial() -> WindowSnapshot {
        if let display { return display.windowSnapshot }
        if let lastWindowSnapshot { return lastWindowSnapshot }
        let baseline = options.display ?? DisplaySize(width: 0, height: 0)
        return WindowSnapshot(width: baseline.width, height: baseline.height)
    }

    private func handleWindowCommand(_ command: WindowCommand) {
        if options.display == nil {
            writeJSONLine([
                "ok": false, "cmd": "window", "id": command.id,
                "error": "this machine has no display",
            ])
            return
        }
        guard let display else {
            emitWindowFailure(
                id: command.id,
                error: displayClosed ? "the machine has stopped" : "the machine is not ready",
                snapshot: windowSnapshotOrInitial(), includeWindow: true
            )
            return
        }
        let started = monotonicMillis()
        display.submitWindowCommand(command) { [weak self] outcome in
            guard let self else { return }
            self.lastWindowSnapshot = outcome.window
            if outcome.ok {
                self.writeJSONLine([
                    "ok": true, "cmd": "window", "id": command.id,
                    "ms": monotonicMillis() - started,
                    "window": outcome.window.object,
                ])
            } else {
                self.emitWindowFailure(
                    id: command.id, error: outcome.error ?? "window command failed",
                    snapshot: outcome.window, includeWindow: true
                )
            }
        }
    }

    private func emitWindowFailure(id: Int, error: String, snapshot: WindowSnapshot,
                                   includeWindow: Bool) {
        var payload: [String: Any] = [
            "ok": false, "cmd": "window", "id": id, "error": error,
        ]
        if includeWindow {
            payload["window"] = snapshot.object
        }
        writeJSONLine(payload)
    }

    /// One success reply line; `state` is the helper lifecycle state (the same
    /// value as state.json `state`), `paused` the pause flag.
    private func emitControlReply(cmd: String, ms: Int, extra: [String: Any] = [:]) {
        var payload: [String: Any] = [
            "ok": true,
            "cmd": cmd,
            "ms": ms,
            "state": lifecycle.rawValue,
            "paused": paused,
        ]
        for (key, value) in extra {
            payload[key] = value
        }
        writeJSONLine(payload)
    }

    private func emitControlError(cmd: String, error: String) {
        writeJSONLine(["ok": false, "cmd": cmd, "error": error])
    }

    /// Lifecycle events on stdout (`--control-stdin` only, one per line).
    private func emitEvent(_ payload: [String: Any]) {
        guard options.controlStdin else { return }
        writeJSONLine(payload)
    }

    /// One compact JSON object plus a newline. Errors (for example EPIPE when
    /// the parent is gone) are ignored: stdout must never kill the helper.
    private func writeJSONLine(_ object: [String: Any]) {
        do {
            var data = try JSONSerialization.data(
                withJSONObject: object,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            data.append(0x0A)
            writeIgnoringErrors(data, to: STDOUT_FILENO)
        } catch {
            writeStderr("sysemble-vm: error: cannot encode stdout JSON: \(error)")
        }
    }

    // MARK: - Pause and resume

    /// Pause the VM and block until Virtualization.framework reports it paused.
    private func pauseVM() -> VMOpOutcome {
        let started = monotonicMillis()
        guard let virtualMachine = vm else {
            return VMOpOutcome(ok: false, millis: 0, error: "no VM")
        }
        if virtualMachine.state == .paused {
            paused = true
            return VMOpOutcome(ok: true, millis: monotonicMillis() - started, error: nil)
        }
        guard virtualMachine.state == .running else {
            return VMOpOutcome(
                ok: false,
                millis: monotonicMillis() - started,
                error: "cannot pause from state \(stateName(virtualMachine.state))"
            )
        }

        var finished = false
        var failure: Error?
        // `pauseWithCompletionHandler:` is NS_REFINED_FOR_SWIFT (hence the
        // double underscore) and delivers its callback on the main queue; the
        // pump below lets that callback run.
        virtualMachine.__pause { error in
            failure = error
            finished = true
        }
        let deadline = Date().addingTimeInterval(10)
        while !finished && Date() < deadline {
            pump(0.002)
        }
        let millis = monotonicMillis() - started
        if !finished {
            return VMOpOutcome(
                ok: false,
                millis: millis,
                error: "pause did not finish within 10s"
            )
        }
        if let failure {
            return VMOpOutcome(
                ok: false,
                millis: millis,
                error: detailedErrorDescription(failure)
            )
        }
        paused = true
        return VMOpOutcome(ok: true, millis: millis, error: nil)
    }

    /// Resume the VM and block until Virtualization.framework reports it running.
    private func resumeVM() -> VMOpOutcome {
        let started = monotonicMillis()
        guard let virtualMachine = vm else {
            return VMOpOutcome(ok: false, millis: 0, error: "no VM")
        }
        saved = false
        if virtualMachine.state == .running {
            paused = false
            return VMOpOutcome(ok: true, millis: monotonicMillis() - started, error: nil)
        }
        guard virtualMachine.state == .paused else {
            return VMOpOutcome(
                ok: false,
                millis: monotonicMillis() - started,
                error: "cannot resume from state \(stateName(virtualMachine.state))"
            )
        }

        var finished = false
        var failure: Error?
        virtualMachine.__resume { error in
            failure = error
            finished = true
        }
        let deadline = Date().addingTimeInterval(10)
        while !finished && Date() < deadline {
            pump(0.002)
        }
        let millis = monotonicMillis() - started
        if !finished {
            return VMOpOutcome(
                ok: false,
                millis: millis,
                error: "resume did not finish within 10s"
            )
        }
        if let failure {
            return VMOpOutcome(
                ok: false,
                millis: millis,
                error: detailedErrorDescription(failure)
            )
        }
        paused = false
        return VMOpOutcome(ok: true, millis: millis, error: nil)
    }

    // MARK: - Teardown

    /// The one teardown path for stdin EOF, the `stop` command, and signals:
    /// resume if paused, request a graceful guest shutdown, bound the wait,
    /// force stop, record the outcome, exit 0.
    private func teardown(reason: String) -> Int32 {
        display?.cancelTyping(.stop)
        let endingDisplay = display
        let started = monotonicMillis()
        // Only when the parent, which has the saved memory, says so. Whatever
        // else ends this process leaves a guest that shuts down in order.
        let cut = saved && reason == "stop-command"
        writeStderr(
            cut
                ? "sysemble-vm: teardown: \(reason); the memory is saved, cutting the power"
                : "sysemble-vm: teardown: \(reason); requesting a graceful guest shutdown "
                    + "(timeout \(Int(options.shutdownTimeout))s)"
        )

        if paused && !cut {
            let resumed = resumeVM()
            if !resumed.ok {
                writeStderr(
                    "sysemble-vm: note: cannot resume the paused VM before shutting it down: "
                        + "\(resumed.error ?? "unknown error")"
                )
            }
        }

        let outcome = stopVM(grace: options.shutdownTimeout, cut: cut)
        let millis = monotonicMillis() - started
        paused = false
        // The machine has stopped. First answer every window command that
        // was still active or queued, then let the view go and finally the
        // window.
        display?.failPendingWindowCommands()
        display?.destroy()
        display = nil
        displayClosed = true
        if let message = outcome.message {
            writeStderr("sysemble-vm: warning: \(message)")
        }
        _ = writeState(
            .stopped,
            stopReason: reason,
            shutdownGraceful: outcome.graceful,
            shutdownMillis: millis
        )
        emitEvent([
            "event": "teardown",
            "reason": reason,
            "graceful": outcome.graceful,
            "ms": millis,
            "state": Lifecycle.stopped.rawValue,
            "paused": false,
        ])
        writeStderr(
            "sysemble-vm: teardown done: graceful=\(outcome.graceful) "
                + "ms=\(millis) state=\(outcome.state) reason=\(reason)"
        )
        endingDisplay?.finishSystemTerminationIfWaiting()
        return 0
    }

    private func stopVM(grace: TimeInterval, cut: Bool = false) -> StopOutcome {
        let started = monotonicMillis()
        func elapsed() -> Int { monotonicMillis() - started }

        guard let virtualMachine = vm else {
            closeSerialHandles()
            return StopOutcome(graceful: false, millis: elapsed(), state: "none", message: nil)
        }
        if virtualMachine.state == .stopped || virtualMachine.state == .error {
            let name = stateName(virtualMachine.state)
            closeSerialHandles()
            return StopOutcome(graceful: false, millis: elapsed(), state: name, message: nil)
        }

        // A paused VM cannot accept requestStop. Resuming first is what makes
        // "parent dies while a checkpoint is paused" safe (S6 + S10).
        if virtualMachine.state == .paused && !cut {
            let resumed = resumeVM()
            if !resumed.ok {
                writeStderr(
                    "sysemble-vm: note: cannot resume the paused VM before stopping it: "
                        + "\(resumed.error ?? "unknown error")"
                )
            }
        }
        if virtualMachine.state == .starting {
            let startDeadline = Date().addingTimeInterval(10)
            while virtualMachine.state == .starting && Date() < startDeadline {
                pump(0.02)
            }
        }

        var graceful = false
        // Graceful guest shutdown first (ACPI), then force stop.
        if virtualMachine.state == .running {
            do {
                try virtualMachine.requestStop()
            } catch {
                writeStderr(
                    "sysemble-vm: note: requestStop failed (\(error)); forcing stop"
                )
            }
            let gracefulDeadline = Date().addingTimeInterval(grace)
            while virtualMachine.state != .stopped && Date() < gracefulDeadline {
                if virtualMachine.state == .error { break }
                pump(0.02)
            }
            graceful = virtualMachine.state == .stopped
        }

        if virtualMachine.state != .stopped {
            var stopFinished = false
            virtualMachine.stop { _ in stopFinished = true }
            let forceDeadline = Date().addingTimeInterval(10)
            while virtualMachine.state != .stopped && Date() < forceDeadline {
                pump(0.02)
                if stopFinished && virtualMachine.state == .error {
                    break
                }
            }
        }

        closeSerialHandles()
        let name = stateName(virtualMachine.state)
        if virtualMachine.state != .stopped {
            return StopOutcome(
                graceful: graceful,
                millis: elapsed(),
                state: name,
                message: "VM did not reach the stopped state within "
                    + "\(Int(grace) + 10)s (state: \(name))"
            )
        }
        return StopOutcome(graceful: graceful, millis: elapsed(), state: name, message: nil)
    }

    private func stateName(_ state: VZVirtualMachine.State) -> String {
        switch state {
        case .starting: return "starting"
        case .running: return "running"
        case .paused: return "paused"
        case .pausing: return "pausing"
        case .resuming: return "resuming"
        case .stopping: return "stopping"
        case .stopped: return "stopped"
        case .error: return "error"
        case .saving: return "saving"
        case .restoring: return "restoring"
        @unknown default: return "unknown"
        }
    }

    private func signalReason(_ signalNumber: Int32) -> String {
        switch signalNumber {
        case SIGTERM: return "sigterm"
        case SIGINT: return "sigint"
        default: return "signal-\(signalNumber)"
        }
    }

    // MARK: - state.json

    /// Write the fixed K2 field set plus the M0 fields that `crates/sysemble-env`
    /// still reads (see README). The teardown fields are present as `null` until
    /// a teardown records real values, so the shape never changes.
    @discardableResult
    private func writeState(
        _ state: Lifecycle,
        error: String? = nil,
        stopReason: String? = nil,
        shutdownGraceful: Bool? = nil,
        shutdownMillis: Int? = nil
    ) -> Bool {
        lifecycle = state
        var object: [String: Any] = [
            "state": state.rawValue,
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "boot_id": bootID,
            "ready": ready,
            "paused": paused,
            "stop_reason": stopReason.map { $0 as Any } ?? NSNull(),
            "shutdown_graceful": shutdownGraceful.map { $0 as Any } ?? NSNull(),
            "shutdown_ms": shutdownMillis.map { $0 as Any } ?? NSNull(),
            // M0 compatibility fields (crates/sysemble-env HelperState).
            "guest_ip": guestIP ?? "",
            "ssh_port": 22,
            "serial_log": serialLogURL.path,
            "started_at": startedAt,
        ]
        if let error {
            object["error"] = error
        }
        return writeJSONAtomically(object, to: stateURL)
    }

    private func writeJSONAtomically(_ object: [String: Any], to url: URL) -> Bool {
        do {
            let data = try JSONSerialization.data(
                withJSONObject: object,
                options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
            )
            let temporary = url.deletingLastPathComponent()
                .appendingPathComponent(".\(url.lastPathComponent).tmp-\(UUID().uuidString)")
            try data.write(to: temporary)
            if rename(temporary.path, url.path) != 0 {
                let errorNumber = errno
                try? fileManager.removeItem(at: temporary)
                throw HelperError.paths(
                    "cannot rename \(temporary.path): "
                        + "\(String(cString: strerror(errorNumber))) (errno \(errorNumber))"
                )
            }
            return true
        } catch {
            writeStderr("sysemble-vm: error: cannot write \(url.path): \(error)")
            return false
        }
    }

    private func closeSerialHandles() {
        if let serialWrite {
            try? serialWrite.synchronize()
            try? serialWrite.close()
        }
        if let serialRead {
            try? serialRead.close()
        }
        serialWrite = nil
        serialRead = nil
    }

    /// One turn of the main loop, for at most `interval`. Every wait in this
    /// file goes through here. Without a display the run loop is turned, as
    /// it always was; with one, application events are taken and sent, which
    /// is what keeps the unseen view's picture coming (S32).
    private func pump(_ interval: TimeInterval) {
        if display != nil {
            WorkspaceDisplay.pump(interval)
        } else {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: interval))
        }
    }

    // MARK: - Signals

    private func installSignalHandlers() {
        for signalNumber in [SIGINT, SIGTERM] {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
            source.setEventHandler { [weak self] in
                guard let self else { return }
                if self.interruptedSignal == nil {
                    self.interruptedSignal = signalNumber
                    writeStderr("sysemble-vm: received signal \(signalNumber); stopping VM")
                }
            }
            source.resume()
            signalSources.append(source)
        }
    }

    // MARK: - Results

    private func emitReady(_ ip: String) {
        var fields: [String: Any] = [
            "state": Lifecycle.running.rawValue,
            "name": options.name,
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "boot_id": bootID,
            "guest_ip": ip,
            "ssh_port": 22,
            "serial_log": serialLogURL.path,
            "started_at": startedAt,
        ]
        if let display {
            fields["window"] = display.windowJSON()
        }
        if options.controlStdin {
            fields["save_restore"] = saveSupport
        }
        if options.controlStdin {
            // stdout is a JSON-lines stream on the control channel: tag the
            // readiness object so it cannot be mistaken for a command reply.
            var event = fields
            event["event"] = "ready"
            writeJSONLine(event)
        } else if options.json {
            do {
                try emitJSON(fields)
            } catch {
                writeStderr("sysemble-vm: error: could not encode serve JSON: \(error)")
            }
        } else {
            print("ready: \(ip)")
        }
    }

    private func failEarly(with error: HelperError) -> Int32 {
        writeStderr("sysemble-vm: error: \(error.message)")
        // Best effort: a state file that still says `running` would make
        // `env status` lie about a failed boot.
        if fileManager.fileExists(atPath: options.stateDir.path) {
            _ = writeState(.failed, error: error.message)
        }
        return error.code
    }

    private func fail(
        _ error: HelperError,
        state: Lifecycle,
        includeBootstrapLog: Bool = false,
        includeSerialLog: Bool = false
    ) -> Int32 {
        writeStderr("sysemble-vm: error: \(error.message)")
        if includeBootstrapLog {
            printLogTail(bootstrapLogURL, label: "bootstrap.log")
        }
        if includeSerialLog {
            printLogTail(serialLogURL, label: "serial.log")
        }
        // Failure paths keep the pre-K5 fixed 20 s grace: only the explicit
        // teardown path uses --shutdown-timeout.
        let stopMessage = stopVM(grace: 20).message
        paused = false
        display?.destroy()
        display = nil
        displayClosed = true
        if let stopMessage {
            writeStderr("sysemble-vm: warning: \(stopMessage)")
        }
        _ = writeState(state, error: error.message)
        return error.code
    }

    private func printLogTail(_ url: URL, label: String, maxLines: Int = 40) {
        guard fileManager.fileExists(atPath: url.path) else {
            writeStderr("---- \(label): not found (\(url.path)) ----")
            return
        }
        let text = tailText(path: url.path, maxLines: maxLines)
        writeStderr("---- \(label) (tail, \(url.path)) ----")
        writeStderr(text.isEmpty ? "(empty)" : text)
        writeStderr("---- end \(label) ----")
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
