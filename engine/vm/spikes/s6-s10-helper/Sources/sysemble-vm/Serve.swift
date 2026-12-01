// `serve`: long-running dev environment VM for `sysemble env up` (P2-a2).
//
// Contract (docs/plan/P2-env-workplan.md section 3.6, frozen by P2-a2):
//
//   sysemble-vm serve --image-dir <dir> --repo <dir> --state-dir <dir> --name <env>
//                     [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                     [--mac <addr>] [--json]
//
// * The kernel cmdline is the frozen `run` cmdline plus `sysemble.mode=env`.
// * virtiofs: repo (read-write) at /work, control (read-write) at /run/sysemble.
// * The control directory is `<state-dir>/control`; the disk is
//   `<state-dir>/vm-disk.img` (APFS-cloned once, then reused); the serial log is
//   `<state-dir>/logs/serial.log`.
// * Readiness: the guest writes `ready`, `ip.txt`, and `host_ed25519.pub`; a
//   failure writes `failed` with a one-line reason. `state.json` is written
//   atomically before this process reports ready.
// * SIGTERM/SIGINT: requestStop, 20s grace, force stop; write `stopped`; exit 0.
// * No SSH client, no port proxy, no vsock (the host connects over VZ NAT).

import Darwin
import Foundation
import Virtualization

struct ServeOptions {
    let imageDir: URL
    let repo: URL
    let stateDir: URL
    let name: String
    let cpus: Int
    let memoryMB: Int
    let readyTimeout: TimeInterval
    let mac: String?
    let json: Bool
    /// Spike S6/S10: seconds to wait for a graceful guest shutdown after the
    /// parent's control pipe closes (or a `stop` command arrives).
    let shutdownTimeout: TimeInterval
}

final class VMServeRunner: NSObject, VZVirtualMachineDelegate {
    private enum WaitOutcome {
        case started
        case ready(String)
        case failed(String)
        case timeout
        /// The parent's control pipe closed before the guest became ready.
        case eof
        case interrupted(Int32)
        case stopped(String)
    }

    private let options: ServeOptions
    private let fileManager = FileManager.default
    private let startedAt = ISO8601DateFormatter().string(from: Date())
    private let bootID = UUID().uuidString

    private var vm: VZVirtualMachine?
    private var serialRead: FileHandle?
    private var serialWrite: FileHandle?
    private var signalSources: [DispatchSourceSignal] = []
    private var interruptedSignal: Int32?

    private var startFinished = false
    private var startFailure: Error?
    private var guestStopped = false
    private var runtimeFailure: Error?

    private var guestIP: String?
    private var ready = false

    // Spike S6/S10: parent-death detection and the stdin command channel.
    private let control = ControlChannel()
    private var controlStopRequested = false
    private var pauseStartedMillis: Int?
    private var lastPauseMillis: Int?
    private var lastResumeMillis: Int?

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

    // MARK: - Entry point

    func execute() -> Int32 {
        installSignalHandlers()
        // Read the parent pipe from the first moment: if the parent dies during
        // boot, every wait loop below notices and tears the VM down.
        control.start()

        do {
            try VZVMBuilder.validateResources(cpus: options.cpus, memoryMB: options.memoryMB)
            try validateInputs()
            try prepareStateDirectory()
            // Write a `starting` record before doing any slow work. `env up`
            // reads state.json to prove that a recorded pid is this helper
            // (M0-C6/L2); without this, an interrupted boot has no boot_id.
            guard writeState("starting") else {
                throw HelperError.paths("cannot write \(stateURL.path)")
            }
            try prepareControl()
            let diskImage = try prepareDisk()
            if let signal = interruptedSignal {
                return finishInterrupted(signal)
            }

            let configuration = try buildConfiguration(diskImage: diskImage)
            if let signal = interruptedSignal {
                return finishInterrupted(signal)
            }
            let virtualMachine = VZVirtualMachine(configuration: configuration, queue: .main)
            virtualMachine.delegate = self
            vm = virtualMachine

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
        guard isDirectory(options.repo.path) else {
            throw HelperError.paths("repository directory not found: \(options.repo.path)")
        }
        guard !options.name.isEmpty, !options.name.contains("/") else {
            throw HelperError.usage("--name must be a non-empty environment name without '/'")
        }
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
            try truncateFile(at: serialLogURL.path)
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
        guard let readHandle = FileHandle(forReadingAtPath: "/dev/null") else {
            try? writeHandle.close()
            throw HelperError.paths("cannot open /dev/null for the serial input side")
        }
        do {
            let configuration = try VZVMBuilder.makeServeConfiguration(
                imageDirectory: options.imageDir,
                diskImage: diskImage,
                repo: options.repo,
                control: controlDir,
                cpus: options.cpus,
                memoryMB: options.memoryMB,
                mac: options.mac,
                serialRead: readHandle,
                serialWrite: writeHandle
            )
            serialRead = readHandle
            serialWrite = writeHandle
            return configuration
        } catch {
            try? readHandle.close()
            try? writeHandle.close()
            throw error
        }
    }

    // MARK: - Lifecycle

    private func runVM(_ virtualMachine: VZVirtualMachine) -> Int32 {
        writeStderr(
            "vm: serve \(options.name): \(options.cpus) vCPU, \(options.memoryMB) MiB, "
                + "repo \(options.repo.path) read-write, control \(controlDir.path), "
                + "mac \(options.mac ?? "random"), serial \(serialLogURL.path)"
        )

        virtualMachine.start { [weak self] result in
            guard let self else { return }
            self.startFinished = true
            if case .failure(let error) = result {
                self.startFailure = error
            }
        }

        switch waitForStart(timeout: min(60, options.readyTimeout)) {
        case .started, .ready:
            break
        case .failed(let message):
            return fail(
                HelperError.vm("VM failed to start: \(message)"),
                state: "failed",
                includeSerialLog: true
            )
        case .timeout:
            return fail(
                HelperError.vm(
                    "VM did not finish starting within \(Int(min(60, options.readyTimeout)))s"
                ),
                state: "failed",
                includeSerialLog: true
            )
        case .interrupted(let signal):
            return finishInterrupted(signal)
        case .stopped(let reason):
            return fail(HelperError.vm(reason), state: "failed")
        case .eof:
            return finishTeardown(reason: "stdin-eof-before-start")
        }

        writeStderr(
            "vm: started; waiting up to \(Int(options.readyTimeout))s for "
                + "\(readyURL.path) / \(failedURL.path)"
        )
        switch waitForGuestReady(timeout: options.readyTimeout) {
        case .started:
            return fail(
                HelperError.vm("internal error: unexpected start outcome while waiting for ready"),
                state: "failed"
            )
        case .ready(let ip):
            guestIP = ip
            ready = true
            guard writeState("running") else {
                return fail(HelperError.vm("cannot write \(stateURL.path)"), state: "failed")
            }
            emitReady(ip)
        case .failed(let reason):
            // A guest bootstrap failure is not a VM-lifecycle failure: the
            // helper must exit 1 with state=failed (P2-a2 section 3.6).
            return fail(
                HelperError(code: 1, message: "guest bootstrap failed: \(reason)"),
                state: "failed",
                includeBootstrapLog: true,
                includeSerialLog: true
            )
        case .timeout:
            return fail(
                HelperError.vm(
                    "guest did not write ready within \(Int(options.readyTimeout))s "
                        + "(\(readyURL.path)); see \(serialLogURL.path) and \(bootstrapLogURL.path)"
                ),
                state: "failed",
                includeBootstrapLog: true,
                includeSerialLog: true
            )
        case .interrupted(let signal):
            return finishInterrupted(signal)
        case .stopped(let reason):
            return fail(
                HelperError(code: 1, message: reason),
                state: "failed",
                includeSerialLog: true
            )
        case .eof:
            return finishTeardown(reason: "stdin-eof-before-ready")
        }

        // Stay in the foreground until the control pipe closes, a `stop`
        // command arrives, a signal arrives, or the VM stops. A 10 ms pump keeps
        // the control round trip short without busy-waiting the CPU hard.
        while true {
            drainControl()
            if control.sawEOF {
                return finishTeardown(reason: "stdin-eof")
            }
            if controlStopRequested {
                return finishTeardown(reason: "stop-command")
            }
            if let signal = interruptedSignal {
                return finishInterrupted(signal)
            }
            if guestStopped {
                return fail(
                    HelperError(code: 1, message: "guest stopped while serving `\(options.name)`"),
                    state: "stopped"
                )
            }
            if let failure = runtimeFailure {
                return fail(
                    HelperError(
                        code: 1,
                        message: "VM stopped with an error: \(detailedErrorDescription(failure))"
                    ),
                    state: "crashed"
                )
            }
            pump(0.01)
        }
    }

    private func waitForStart(timeout: TimeInterval) -> WaitOutcome {
        let deadline = Date().addingTimeInterval(timeout)
        while !startFinished {
            if control.sawEOF {
                return .eof
            }
            if let signal = interruptedSignal {
                return .interrupted(signal)
            }
            if Date() >= deadline {
                return .timeout
            }
            pump(0.05)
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
            if control.sawEOF {
                return .eof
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
            pump(0.2)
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

    // MARK: - Stop and state

    /// Outcome of stopping the VM, including whether the guest shut down on its
    /// own within the grace period (spike S6/S10 reports this).
    private struct StopOutcome {
        let graceful: Bool
        let message: String?
        let millis: Int
        let state: String
    }

    private func stopVM() -> String? {
        stopVM(grace: 20).message
    }

    private func stopVM(grace: TimeInterval) -> StopOutcome {
        let started = monotonicMillis()
        func elapsed() -> Int { monotonicMillis() - started }

        guard let virtualMachine = vm else {
            closeSerialHandles()
            return StopOutcome(graceful: false, message: nil, millis: elapsed(), state: "none")
        }
        if virtualMachine.state == .stopped || virtualMachine.state == .error {
            let name = stateName(virtualMachine.state)
            closeSerialHandles()
            return StopOutcome(graceful: false, message: nil, millis: elapsed(), state: name)
        }

        // A paused VM cannot accept requestStop. Resuming first is what makes
        // "parent dies while a checkpoint is paused" safe (S6 + S10).
        if virtualMachine.state == .paused {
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
                message: "VM did not reach the stopped state within "
                    + "\(Int(grace) + 10)s (state: \(name))",
                millis: elapsed(),
                state: name
            )
        }
        return StopOutcome(graceful: graceful, message: nil, millis: elapsed(), state: name)
    }

    private func stateName(_ state: VZVirtualMachine.State) -> String {
        switch state {
        case .starting: return "starting"
        case .running: return "running"
        case .paused: return "paused"
        case .stopping: return "stopping"
        case .stopped: return "stopped"
        case .error: return "error"
        @unknown default: return "unknown"
        }
    }

    // MARK: - Spike S6/S10: pause, resume, control channel

    private struct VMOpOutcome {
        let ok: Bool
        let millis: Int
        let state: String
        let error: String?
    }

    /// Pause the VM and block until Virtualization.framework reports it paused.
    private func pauseVM() -> VMOpOutcome {
        let started = monotonicMillis()
        guard let virtualMachine = vm else {
            return VMOpOutcome(ok: false, millis: 0, state: "none", error: "no VM")
        }
        let state = stateName(virtualMachine.state)
        if virtualMachine.state == .paused {
            return VMOpOutcome(ok: true, millis: 0, state: state, error: nil)
        }
        guard virtualMachine.state == .running else {
            return VMOpOutcome(
                ok: false,
                millis: monotonicMillis() - started,
                state: state,
                error: "cannot pause from state \(state)"
            )
        }
        var finished = false
        var failure: String?
        virtualMachine.__pause { error in
            if let error {
                failure = detailedErrorDescription(error)
            }
            finished = true
        }
        let deadline = Date().addingTimeInterval(10)
        while !finished && Date() < deadline {
            pump(0.002)
        }
        let millis = monotonicMillis() - started
        if !finished {
            return VMOpOutcome(ok: false, millis: millis, state: stateName(virtualMachine.state),
                               error: "pause did not finish within 10s")
        }
        if let failure {
            return VMOpOutcome(ok: false, millis: millis, state: stateName(virtualMachine.state),
                               error: failure)
        }
        pauseStartedMillis = monotonicMillis()
        lastPauseMillis = millis
        return VMOpOutcome(ok: true, millis: millis, state: stateName(virtualMachine.state), error: nil)
    }

    /// Resume the VM and block until Virtualization.framework reports it running.
    private func resumeVM() -> VMOpOutcome {
        let started = monotonicMillis()
        guard let virtualMachine = vm else {
            return VMOpOutcome(ok: false, millis: 0, state: "none", error: "no VM")
        }
        let state = stateName(virtualMachine.state)
        if virtualMachine.state == .running {
            return VMOpOutcome(ok: true, millis: 0, state: state, error: nil)
        }
        guard virtualMachine.state == .paused else {
            return VMOpOutcome(
                ok: false,
                millis: monotonicMillis() - started,
                state: state,
                error: "cannot resume from state \(state)"
            )
        }
        var finished = false
        var failure: String?
        virtualMachine.__resume { error in
            if let error {
                failure = detailedErrorDescription(error)
            }
            finished = true
        }
        let deadline = Date().addingTimeInterval(10)
        while !finished && Date() < deadline {
            pump(0.002)
        }
        let millis = monotonicMillis() - started
        pauseStartedMillis = nil
        lastResumeMillis = millis
        if !finished {
            return VMOpOutcome(ok: false, millis: millis, state: stateName(virtualMachine.state),
                               error: "resume did not finish within 10s")
        }
        if let failure {
            return VMOpOutcome(ok: false, millis: millis, state: stateName(virtualMachine.state),
                               error: failure)
        }
        return VMOpOutcome(ok: true, millis: millis, state: stateName(virtualMachine.state), error: nil)
    }

    /// Drain and execute every complete stdin command line that is pending.
    private func drainControl() {
        while let line = control.takeLine() {
            handleControlLine(line)
        }
    }

    private func handleControlLine(_ line: String) {
        guard let data = line.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let command = object["cmd"] as? String else {
            emitControl(["cmd": "", "ok": false, "error": "malformed command line"])
            return
        }
        switch command {
        case "pause":
            let outcome = pauseVM()
            var payload: [String: Any] = [
                "cmd": "pause",
                "ok": outcome.ok,
                "ms": outcome.millis,
                "state": outcome.state,
                "at": monotonicMillis(),
            ]
            if let error = outcome.error { payload["error"] = error }
            emitControl(payload)
        case "resume":
            let pausedFor = pauseStartedMillis.map { monotonicMillis() - $0 }
            let outcome = resumeVM()
            var payload: [String: Any] = [
                "cmd": "resume",
                "ok": outcome.ok,
                "ms": outcome.millis,
                "state": outcome.state,
                "at": monotonicMillis(),
            ]
            if let error = outcome.error { payload["error"] = error }
            if let pausedFor { payload["paused_ms"] = pausedFor }
            if let lastPause = lastPauseMillis { payload["pause_ms"] = lastPause }
            emitControl(payload)
        case "stop":
            emitControl(["cmd": "stop", "ok": true, "ms": 0, "at": monotonicMillis()])
            controlStopRequested = true
        case "status":
            emitControl([
                "cmd": "status",
                "ok": vm != nil,
                "state": vm.map { stateName($0.state) } ?? "none",
                "ready": ready,
                "ms": 0,
            ])
        default:
            emitControl([
                "cmd": command, "ok": false, "ms": 0,
                "error": "unknown command: \(command)",
            ])
        }
    }

    /// One JSON object per line on stdout: the parent reads these.
    private func emitControl(_ payload: [String: Any]) {
        do {
            var data = try JSONSerialization.data(
                withJSONObject: payload,
                options: [.sortedKeys, .withoutEscapingSlashes]
            )
            data.append(0x0A)
            FileHandle.standardOutput.write(data)
        } catch {
            writeStderr("sysemble-vm: error: cannot encode control response: \(error)")
        }
    }

    /// The parent's pipe closed (or it asked for `stop`): shut the guest down
    /// normally, bound the wait, force stop if needed, record the outcome, exit 0.
    private func finishTeardown(reason: String) -> Int32 {
        let started = monotonicMillis()
        let grace = options.shutdownTimeout
        writeStderr(
            "sysemble-vm: control: \(reason); requesting a graceful guest shutdown "
                + "(grace \(Int(grace))s)"
        )
        let outcome = stopVM(grace: grace)
        let millis = monotonicMillis() - started
        if let message = outcome.message {
            writeStderr("sysemble-vm: warning: \(message)")
        }
        writeStderr(
            "sysemble-vm: teardown done: graceful=\(outcome.graceful) "
                + "ms=\(millis) state=\(outcome.state)"
        )
        _ = writeState("stopped", extra: [
            "stop_reason": reason,
            "shutdown_graceful": outcome.graceful,
            "shutdown_ms": millis,
            "teardown_state": outcome.state,
        ])
        emitControl([
            "event": "teardown",
            "reason": reason,
            "graceful": outcome.graceful,
            "ms": millis,
            "grace_ms": Int(grace * 1000),
            "state": outcome.state,
        ])
        return 0
    }

    @discardableResult
    private func writeState(
        _ state: String,
        error: String? = nil,
        extra: [String: Any] = [:]
    ) -> Bool {
        var object: [String: Any] = [
            "state": state,
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "boot_id": bootID,
            "guest_ip": guestIP ?? "",
            "ssh_port": 22,
            "serial_log": serialLogURL.path,
            "started_at": startedAt,
            "ready": ready,
        ]
        if let error {
            object["error"] = error
        }
        for (key, value) in extra {
            object[key] = value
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

    private func pump(_ interval: TimeInterval) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: interval))
    }

    // MARK: - Signals

    private func installSignalHandlers() {
        let handlers: [(Int32, Int32)] = [(SIGINT, 130), (SIGTERM, 143)]
        for (signalNumber, exitCode) in handlers {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
            source.setEventHandler { [weak self] in
                guard let self else { return }
                if self.interruptedSignal == nil {
                    self.interruptedSignal = exitCode
                    writeStderr("sysemble-vm: received signal \(signalNumber); stopping VM")
                }
            }
            source.resume()
            signalSources.append(source)
        }
    }

    // MARK: - Results

    private func emitReady(_ ip: String) {
        if options.json {
            do {
                try emitJSON([
                    "state": "running",
                    "name": options.name,
                    "pid": Int(ProcessInfo.processInfo.processIdentifier),
                    "boot_id": bootID,
                    "guest_ip": ip,
                    "ssh_port": 22,
                    "serial_log": serialLogURL.path,
                    "started_at": startedAt,
                ])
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
            _ = writeState("failed", error: error.message)
        }
        return error.code
    }

    private func finishInterrupted(_ signalNumber: Int32) -> Int32 {
        writeStderr("sysemble-vm: interrupted; stopping VM")
        let stopMessage = stopVM()
        if let stopMessage {
            writeStderr("sysemble-vm: warning: \(stopMessage)")
        }
        _ = writeState("stopped")
        return 0
    }

    private func fail(
        _ error: HelperError,
        state: String,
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
        let stopMessage = stopVM()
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
