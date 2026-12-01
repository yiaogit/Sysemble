// Command-line surface for the Sysemble macOS VM helper.
//
// The grammar is intentionally small and frozen by docs/plan/P1-e3-workplan.md
// section 2.3 and docs/plan/P2-env-workplan.md section 3.6:
//
//   sysemble-vm probe [--json]
//   sysemble-vm run --image-dir <dir> --repo <dir> --out <dir> --plan <plan.json>
//                   [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                   [--timeout 1800] [--no-clone] [--json]
//   sysemble-vm serve --image-dir <dir> --repo <dir> --state-dir <dir> --name <env>
//                     [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                     [--mac <addr>] [--json]
//
// No third-party argument parser is used; unknown options, missing values, and
// invalid numbers all exit 2 before any filesystem or VM work happens.

import Foundation

enum CLI {
    static let usageText = """
    sysemble-vm - macOS Virtualization.framework helper for Sysemble (P1-e3, P2-a2)

    Usage:
      sysemble-vm probe [--json] [--image-dir <dir>]
      sysemble-vm run --image-dir <dir> --repo <dir> --out <dir> --plan <plan.json>
                    [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
                    [--timeout 1800] [--no-clone] [--rosetta] [--job <name>]
                    [--engine-image <tar>] [--dry-run] [--json]
      sysemble-vm serve --image-dir <dir> --repo <dir> --state-dir <dir> --name <env>
                    [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
                    [--mac <addr>] [--json] [--shutdown-timeout 20]
      sysemble-vm --help

    probe:
      Report whether this host can run a Virtualization.framework VM and
      whether this executable's signature carries com.apple.security.virtualization.
      Always exits 0 unless the arguments are invalid.
      --image-dir <dir> also reads <dir>/sysemble-vm.json and reports its
      guest.build_mode (P1-e5 engine-in-VM). Without the flag, probe honours
      SYSEMBLE_VM_IMAGE_DIR and then the development-tree path
      engine/vm/image/build; when no manifest is found build_mode is omitted.

    run:
      Boot the Linux image in --image-dir, share --repo read-only at /work and
      --out read-write at /export, then execute the frozen guest job protocol
      (ready -> job.sh -> done/log) and exit with the guest's exit code.
      --no-clone uses <image-dir>/disk.img in place instead of cloning it to
      <out>/vm-disk.img.
      --rosetta attaches the Rosetta for Linux virtiofs share (tag "rosetta")
      after checking VZLinuxRosettaDirectoryShare.availability; when Rosetta is
      not installed the helper exits 3 with the softwareupdate hint.
      --job <name> runs bash /export/<name> instead of the frozen minimal build.
      <name> must be a basename of a file already present in --out.
      --engine-image <tar> shares the tar's directory read-only with the virtiofs
      tag "sysemble-engine" at guest /engine (the guest sees /engine/<basename>).
      Use it with --rosetta and --job for the P1-e5 engine-in-VM build.
      --dry-run validates the inputs, prepares --out, publishes job.sh, prints
      its exact contents, and exits before cloning a disk or starting a VM.

    serve:
      Boot (or reuse the cloned disk of) a long-running development environment
      and keep this process in the foreground until SIGTERM/SIGINT.
      Device set: kernel cmdline = the frozen run cmdline + " sysemble.mode=env",
      --repo shared read-write at /work (virtiofs tag "sysemble-repo"),
      <state-dir>/control shared read-write at /run/sysemble (tag
      "sysemble-control"), VZ NAT networking, serial log at
      <state-dir>/logs/serial.log. No vsock, no SSH client, no port proxy.
      --mac <addr> sets the virtio-net MAC address (xx:xx:xx:xx:xx:xx); without
      it Virtualization.framework picks a random address. `env up` persists one
      per environment so the guest DHCP lease and IP stay stable.
      Host inputs: <state-dir>/control/authorized_keys.
      Guest outputs (atomically renamed): ready, failed, ip.txt,
      host_ed25519.pub, bootstrap.log.
      <state-dir>/state.json is written atomically with state running (ready),
      stopped (signal or clean shutdown), failed (bootstrap/timeout), or crashed.
      The disk is <state-dir>/vm-disk.img: APFS-cloned from the image on first
      serve and reused afterwards.

    Exit codes:
      0   success (probe: always unless arguments are invalid; serve: SIGTERM/SIGINT)
      1   serve: guest bootstrap failed (`failed`), VM crash, or unexpected stop
      2   usage error
      3   image/path error
      4   VM start failure or protocol/ready timeout (run and serve)
      130 interrupted by SIGINT before ready, 143 by SIGTERM before ready
      n   the guest's exit code, read from <out>/.sysemble-vm/done (run)
    """

    static func main(_ arguments: [String]) -> Int32 {
        do {
            return try dispatch(arguments)
        } catch let error as HelperError {
            writeStderr("sysemble-vm: error: \(error.message)")
            if error.code == 2 {
                writeStderr("")
                writeStderr(usageText)
            }
            return error.code
        } catch {
            writeStderr("sysemble-vm: error: \(error)")
            return 1
        }
    }

    private static func dispatch(_ arguments: [String]) throws -> Int32 {
        guard let command = arguments.first else {
            throw HelperError.usage("missing command")
        }
        if command == "--help" || command == "-h" {
            print(usageText)
            return 0
        }

        let rest = Array(arguments.dropFirst())
        switch command {
        case "probe":
            return try runProbe(rest)
        case "run":
            return try runRun(rest)
        case "serve":
            return try runServe(rest)
        default:
            throw HelperError.usage("unknown command: \(command)")
        }
    }

    private static func runProbe(_ arguments: [String]) throws -> Int32 {
        var json = false
        var imageDir: String?

        var index = 0
        while index < arguments.count {
            let raw = arguments[index]
            let (name, inlineValue) = splitOption(raw)

            switch name {
            case "--json":
                if inlineValue != nil {
                    throw HelperError.usage("--json does not take a value")
                }
                json = true
                index += 1
            case "--image-dir":
                if let inlineValue {
                    guard !inlineValue.isEmpty else {
                        throw HelperError.usage("--image-dir requires a non-empty value")
                    }
                    imageDir = inlineValue
                    index += 1
                } else {
                    guard index + 1 < arguments.count else {
                        throw HelperError.usage("--image-dir requires a value")
                    }
                    let value = arguments[index + 1]
                    guard !value.isEmpty else {
                        throw HelperError.usage("--image-dir requires a non-empty value")
                    }
                    imageDir = value
                    index += 2
                }
            case "--help", "-h":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                print(usageText)
                return 0
            default:
                throw HelperError.usage("unexpected argument for probe: \(raw)")
            }
        }
        return Probe.run(json: json, imageDir: imageDir)
    }

    private static func runRun(_ arguments: [String]) throws -> Int32 {
        var values: [String: String] = [:]
        var noClone = false
        var rosetta = false
        var dryRun = false
        var json = false

        var index = 0
        while index < arguments.count {
            let raw = arguments[index]
            let (name, inlineValue) = splitOption(raw)

            switch name {
            case "--help", "-h":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                print(usageText)
                return 0
            case "--json", "--no-clone", "--rosetta", "--dry-run":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                switch name {
                case "--json": json = true
                case "--no-clone": noClone = true
                case "--rosetta": rosetta = true
                default: dryRun = true
                }
                index += 1
            case "--image-dir", "--repo", "--out", "--plan",
                 "--cpus", "--memory-mb", "--ready-timeout", "--timeout", "--job",
                 "--engine-image":
                if let inlineValue {
                    guard !inlineValue.isEmpty else {
                        throw HelperError.usage("\(name) requires a non-empty value")
                    }
                    values[name] = inlineValue
                    index += 1
                } else {
                    guard index + 1 < arguments.count else {
                        throw HelperError.usage("\(name) requires a value")
                    }
                    let value = arguments[index + 1]
                    guard !value.isEmpty else {
                        throw HelperError.usage("\(name) requires a non-empty value")
                    }
                    values[name] = value
                    index += 2
                }
            default:
                if raw.hasPrefix("-") {
                    throw HelperError.usage("unknown option for run: \(raw)")
                }
                throw HelperError.usage("unexpected argument for run: \(raw)")
            }
        }

        for required in ["--image-dir", "--repo", "--out", "--plan"] where values[required] == nil {
            throw HelperError.usage("missing required option \(required)")
        }

        if let job = values["--job"] {
            try validateJobName(job)
        }

        let cpus = try positiveInt(values, "--cpus", default: 4)
        let memoryMB = try positiveInt(values, "--memory-mb", default: 4096)
        let readyTimeout = try positiveInt(values, "--ready-timeout", default: 180)
        let timeout = try positiveInt(values, "--timeout", default: 1800)

        let outPath = absolutePath(values["--out"]!)
        if outPath == "/" {
            throw HelperError.usage("--out must not resolve to the filesystem root")
        }

        let options = RunOptions(
            imageDir: URL(fileURLWithPath: absolutePath(values["--image-dir"]!)),
            repo: URL(fileURLWithPath: absolutePath(values["--repo"]!)),
            out: URL(fileURLWithPath: outPath),
            plan: URL(fileURLWithPath: absolutePath(values["--plan"]!)),
            cpus: cpus,
            memoryMB: memoryMB,
            readyTimeout: TimeInterval(readyTimeout),
            timeout: TimeInterval(timeout),
            cloneDisk: !noClone,
            rosetta: rosetta,
            job: values["--job"],
            engineImage: values["--engine-image"].map {
                URL(fileURLWithPath: absolutePath($0))
            },
            dryRun: dryRun,
            json: json
        )
        // Keep a strong reference for the whole run: the VZ completion handlers
        // capture the runner weakly and must outlive this call.
        let runner = VMRunner(options: options)
        return runner.execute()
    }

    /// `serve`: boot a long-running env VM. Parsing is identical in spirit to
    /// `run`: unknown options, missing values, and invalid numbers exit 2 before
    /// any path is touched.
    private static func runServe(_ arguments: [String]) throws -> Int32 {
        var values: [String: String] = [:]
        var json = false

        var index = 0
        while index < arguments.count {
            let raw = arguments[index]
            let (name, inlineValue) = splitOption(raw)

            switch name {
            case "--help", "-h":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                print(usageText)
                return 0
            case "--json":
                if inlineValue != nil {
                    throw HelperError.usage("--json does not take a value")
                }
                json = true
                index += 1
            case "--image-dir", "--repo", "--state-dir", "--name",
                 "--cpus", "--memory-mb", "--ready-timeout", "--mac",
                 "--shutdown-timeout":
                if let inlineValue {
                    guard !inlineValue.isEmpty else {
                        throw HelperError.usage("\(name) requires a non-empty value")
                    }
                    values[name] = inlineValue
                    index += 1
                } else {
                    guard index + 1 < arguments.count else {
                        throw HelperError.usage("\(name) requires a value")
                    }
                    let value = arguments[index + 1]
                    guard !value.isEmpty else {
                        throw HelperError.usage("\(name) requires a non-empty value")
                    }
                    values[name] = value
                    index += 2
                }
            default:
                if raw.hasPrefix("-") {
                    throw HelperError.usage("unknown option for serve: \(raw)")
                }
                throw HelperError.usage("unexpected argument for serve: \(raw)")
            }
        }

        for required in ["--image-dir", "--repo", "--state-dir", "--name"]
        where values[required] == nil {
            throw HelperError.usage("missing required option \(required)")
        }

        let envName = values["--name"]!
        guard !envName.contains("/"), !envName.isEmpty else {
            throw HelperError.usage(
                "--name must be a non-empty environment name without '/': '\(envName)'"
            )
        }

        let stateDir = absolutePath(values["--state-dir"]!)
        if stateDir == "/" {
            throw HelperError.usage("--state-dir must not resolve to the filesystem root")
        }

        if let mac = values["--mac"], !isMACAddress(mac) {
            throw HelperError.usage(
                "--mac '\(mac)' is not a valid MAC address (expected xx:xx:xx:xx:xx:xx)"
            )
        }

        let options = ServeOptions(
            imageDir: URL(fileURLWithPath: absolutePath(values["--image-dir"]!)),
            repo: URL(fileURLWithPath: absolutePath(values["--repo"]!)),
            stateDir: URL(fileURLWithPath: stateDir),
            name: envName,
            cpus: try positiveInt(values, "--cpus", default: 4),
            memoryMB: try positiveInt(values, "--memory-mb", default: 4096),
            readyTimeout: TimeInterval(
                try positiveInt(values, "--ready-timeout", default: 180)
            ),
            mac: values["--mac"],
            json: json,
            shutdownTimeout: TimeInterval(
                try positiveInt(values, "--shutdown-timeout", default: 20)
            )
        )
        // Keep a strong reference for the whole run: VZ completion handlers
        // capture the runner weakly and must outlive this call.
        let runner = VMServeRunner(options: options)
        return runner.execute()
    }

    /// Six colon-separated two-digit hexadecimal groups.
    private static func isMACAddress(_ value: String) -> Bool {
        let parts = value.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 6 else { return false }
        return parts.allSatisfy { part in
            part.count == 2 && part.allSatisfy { $0.isHexDigit }
        }
    }

    /// Accept both "--opt value" and "--opt=value". Flags must not carry a
    /// value; the caller checks that.
    private static func splitOption(_ argument: String) -> (String, String?) {        guard argument.hasPrefix("--"), let separator = argument.firstIndex(of: "=") else {
            return (argument, nil)
        }
        let name = String(argument[..<separator])
        let value = String(argument[argument.index(after: separator)...])
        return (name, value)
    }

    /// `--job` is a debugging override, not a general host->guest path channel:
    /// only a basename inside --out is accepted (P1-e6a).
    private static func validateJobName(_ name: String) throws {
        guard !name.contains("/") else {
            throw HelperError.usage(
                "--job must be a basename inside --out, not a path: '\(name)'"
            )
        }
        guard name != ".", name != "..", !name.contains("..") else {
            throw HelperError.usage("--job must not be '.' or contain '..': '\(name)'")
        }
    }

    private static func positiveInt(
        _ values: [String: String],
        _ name: String,
        default defaultValue: Int
    ) throws -> Int {
        guard let raw = values[name] else { return defaultValue }
        guard let value = Int(raw), value > 0 else {
            throw HelperError.usage("\(name) requires a positive integer, got '\(raw)'")
        }
        return value
    }
}
