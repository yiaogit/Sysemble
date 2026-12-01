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
}

final class VMServeRunner: NSObject, VZVirtualMachineDelegate {
    private enum WaitOutcome {
        case started
        case ready(String)
        case failed(String)
        case timeout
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
        }

        // Stay in the foreground until a signal arrives or the VM stops.
        while true {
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
            pump(0.2)
        }
    }

    private func waitForStart(timeout: TimeInterval) -> WaitOutcome {
        let deadline = Date().addingTimeInterval(timeout)
        while !startFinished {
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

    private func stopVM() -> String? {
        guard let virtualMachine = vm else {
            closeSerialHandles()
            return nil
        }
        if virtualMachine.state == .stopped || virtualMachine.state == .error {
            closeSerialHandles()
            return nil
        }
        if virtualMachine.state == .starting {
            let startDeadline = Date().addingTimeInterval(10)
            while virtualMachine.state == .starting && Date() < startDeadline {
                pump(0.05)
            }
        }

        // Graceful guest shutdown first (ACPI), then force stop after 20s.
        if virtualMachine.state == .running {
            do {
                try virtualMachine.requestStop()
            } catch {
                writeStderr(
                    "sysemble-vm: note: requestStop failed (\(error)); forcing stop"
                )
            }
            let gracefulDeadline = Date().addingTimeInterval(20)
            while virtualMachine.state != .stopped && Date() < gracefulDeadline {
                pump(0.05)
            }
        }

        if virtualMachine.state != .stopped {
            var stopFinished = false
            virtualMachine.stop { _ in stopFinished = true }
            let forceDeadline = Date().addingTimeInterval(10)
            while virtualMachine.state != .stopped && Date() < forceDeadline {
                pump(0.05)
                if stopFinished && virtualMachine.state == .error {
                    break
                }
            }
        }

        closeSerialHandles()
        if virtualMachine.state != .stopped {
            return "VM did not reach the stopped state within 30s "
                + "(state: \(virtualMachine.state))"
        }
        return nil
    }

    @discardableResult
    private func writeState(_ state: String, error: String? = nil) -> Bool {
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
