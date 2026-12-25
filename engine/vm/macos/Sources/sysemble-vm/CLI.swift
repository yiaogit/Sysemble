// Command-line surface for the Sysemble macOS VM helper.
//
// The grammar is intentionally small and frozen by docs/plan/P1-e3-workplan.md
// section 2.3 and docs/plan/P2-env-workplan.md section 3.6:
//
//   sysemble-vm probe [--json]
//   sysemble-vm recognize <png file>
//   sysemble-vm run --image-dir <dir> --repo <dir> --out <dir> --plan <plan.json>
//                   [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                   [--timeout 1800] [--no-clone] [--json]
//   sysemble-vm serve --image-dir <dir> --state-dir <dir> --name <env>
//                     [--repo <dir> | --no-repo]
//                     [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
//                     [--mac <addr>] [--mode env|runner]
//                     [--extra-disk <path>[:ro]]... [--control-stdin]
//                     [--shutdown-timeout 10] [--json]
//   sysemble-vm serve --mode target --state-dir <dir> --name <target>
//                     --disk <raw image> [--cpus 2] [--memory-mb 2048]
//                     [--display 1280x800] --control-stdin
//                     [--data-disk <file>]... [--disc <file>]
//                     [--usb-disk <file> | --usb-disk-ro <file>]...
//
// No third-party argument parser is used; unknown options, missing values, and
// invalid numbers all exit 2 before any filesystem or VM work happens.

import Foundation

enum CLI {
    static let usageText = """
    sysemble-vm - macOS Virtualization.framework helper for Sysemble (P1-e3, P2-a2, M1-K5)

    Usage:
      sysemble-vm probe [--json] [--image-dir <dir>]
      sysemble-vm recognize <png file>
      sysemble-vm run --image-dir <dir> --repo <dir> --out <dir> --plan <plan.json>
                    [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
                    [--timeout 1800] [--no-clone] [--rosetta] [--job <name>]
                    [--engine-image <tar>] [--dry-run] [--json]
      sysemble-vm serve --image-dir <dir> --state-dir <dir> --name <env>
                    [--repo <dir> [--repo-ro] | --no-repo]
                    [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
                    [--mac <addr>] [--mode env|runner] [--egress on|off]
                    [--display <width>x<height> [--sound]]
                    [--extra-disk <path>[:ro]]... [--control-stdin]
                    [--shutdown-timeout 10] [--json]
      sysemble-vm serve --mode target --state-dir <dir> --name <target>
                    --disk <raw image> [--cpus 2] [--memory-mb 2048]
                    [--display 1280x800] --control-stdin
                    [--data-disk <file>]... [--disc <file>]
                    [--usb-disk <file> | --usb-disk-ro <file>]...
      sysemble-vm --help

    recognize:
      Read the text off one PNG with the system text recognizer and print
      exactly one JSON object on stdout: {"width":W,"height":H,"lines":[...]}.
      Each line has text, confidence, and a pixel box (x,y,width,height) whose
      origin is the image's top-left corner. The recognizer uses its accurate
      mode with language correction off and English (en-US) only. The image is
      not resized or color-adjusted. Exit 2 is a usage error; 3 means the file
      could not be read or decoded or recognition failed. No VM is involved.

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
      and keep this process in the foreground until it is asked to stop.
      Device set: kernel cmdline = the frozen run cmdline + " sysemble.mode=env",
      then the optional markers sysemble.repo=ro (--repo-ro),
      sysemble.norepo=1 (--no-repo), sysemble.egress=off (--egress off) and
      sysemble.runner=1 (--mode runner) in that fixed order. --repo is shared
      at /work (virtiofs tag "sysemble-repo"), read-write by default and
      read-only with --repo-ro (host-enforced);
      <state-dir>/control shared read-write at /run/sysemble (tag
      "sysemble-control"), VZ NAT networking, serial log at
      <state-dir>/logs/serial.log. No vsock, no SSH client, no port proxy.
      --mac <addr> sets the virtio-net MAC address (xx:xx:xx:xx:xx:xx); without
      it Virtualization.framework picks a random address. `env up` persists one
      per environment so the guest DHCP lease and IP stay stable.
      --no-repo attaches no repository share, makes --repo optional, and
      appends sysemble.norepo=1 to the kernel cmdline; --repo and --no-repo are
      mutually exclusive, and --repo-ro cannot be combined with --no-repo.
      --repo-ro requires --repo and shares the repository read-only at /work;
      the guest cannot write there, while /run/sysemble stays writable. The
      host-only marker sysemble.repo=ro tells the guest.
      --mode env|runner selects the kernel marker. "runner" (K9) keeps
      sysemble.mode=env and appends sysemble.runner=1 last.
      --egress on|off (default on): "off" appends sysemble.egress=off so the
      guest drops outbound traffic outside the host/subnet (K16). In runner
      mode the stricter runner rules already apply: --egress is accepted but
      the generic sysemble.egress=off marker is not added.
      --sound (with --display, never in runner mode) adds sound output; there
      is no microphone.
      --restore <file> (with --display and --control-stdin, never in runner
      mode; also with --mode target) goes on from the memory a `save` command
      wrote, instead of booting. Every other option has to be what it was.
      --net-fd <n> (runner only, with --mac) attaches the network card to a
      datagram socket the caller holds the other end of, not to the host.
      Serve cmdline order: the frozen run cmdline, sysemble.mode=env, then
      [sysemble.repo=ro], [sysemble.norepo=1], [sysemble.egress=off],
      [sysemble.runner=1].
      --extra-disk <path>[:ro] may be repeated; the disks become /dev/vdb,
      /dev/vdc, ... in the order given, and ":ro" attaches one read-only. The
      path must name an existing regular file.
      Host inputs: <state-dir>/control/authorized_keys.
      Guest outputs (atomically renamed): ready, failed, ip.txt,
      host_ed25519.pub, bootstrap.log.
      --control-stdin turns stdin into a JSON command channel (pause, resume,
      stop, status) and stdout into one complete JSON object per line: replies
      carry "cmd", lifecycle events carry "event" (ready, teardown). Reading a
      closing stdin starts teardown. Without this flag stdin is not read.
      Teardown (stdin EOF, `stop`, SIGTERM/SIGINT): resume if paused, request a
      graceful guest shutdown, wait --shutdown-timeout seconds (default 10),
      force stop, write state.json, exit 0.
      --mode target runs a peer target instead (design 0025): it boots the raw
      disk image --disk through EFI (variables in <state-dir>/efi-vars.fd),
      with a display (default 1280x800), a USB keyboard and a USB pointer, the
      serial console in <state-dir>/serial.log, no network card, no shared
      directory, no control directory and no readiness handshake. It needs
      --control-stdin and refuses --image-dir, --repo, --repo-ro, --no-repo,
      --egress, --extra-disk, --ready-timeout, --shutdown-timeout and --json.
      --net-fd <n> --mac <addr> gives it a network card whose other end is the
      caller's datagram socket; --outbound-mac <addr> a second card on the
      host's shared network, which reaches out; --sound sound output. Without
      them it has none of these.
      --data-disk, --disc, --usb-disk and --usb-disk-ro attach more raw images
      beside --disk, which stays /dev/vda: the data disks (virtio, read-write),
      then the one installation disc (USB mass storage, read-only), then the
      sticks (USB mass storage, "-ro" read-only), each kind in the order given.
      Every path must name an existing regular file whose length is a positive
      multiple of 512 bytes, and no file may be given twice.
      Its control channel adds keys, pointer, serial and shutdown to status,
      pause, resume, stop and frame; keys, the pointer and shutdown are refused
      while the machine is paused. "ready" is sent once the machine has
      started; stop cuts its power, shutdown presses the power button. Exit 0
      when told to stop or when the guest powers off, 1 on a machine error, 4
      when it cannot start.
      <state-dir>/state.json is written atomically with the fixed fields state,
      pid, boot_id, ready, paused, stop_reason, shutdown_graceful, shutdown_ms
      (plus the M0 guest_ip/ssh_port/serial_log/started_at/error fields).
      States: starting, running (ready), stopped (teardown), failed
      (bootstrap/timeout), crashed (VM error).
      The disk is <state-dir>/vm-disk.img: APFS-cloned from the image on first
      serve and reused afterwards.

    Exit codes:
      0   success (probe: always unless arguments are invalid; serve: teardown,
          control EOF/stop, SIGTERM/SIGINT)
      1   serve: guest bootstrap failed (`failed`), VM crash, or unexpected stop
      2   usage error
      3   image/path error (including recognize: unreadable/non-image)
      4   VM start failure or protocol/ready timeout (run and serve)
      130 interrupted by SIGINT before ready, 143 by SIGTERM before ready (run)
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
        case "recognize":
            return try runRecognize(rest)
        case "run":
            return try runRun(rest)
        case "serve":
            return try runServe(rest)
        case "keymap":
            // For vm_test.sh only, so it is not in the usage text: the table
            // used for typing, in the shape of spec/keymap/us-ascii.json.
            guard rest.isEmpty else {
                throw HelperError.usage("keymap takes no arguments")
            }
            try emitJSON(TypingTable.jsonObject())
            return 0
        default:
            throw HelperError.usage("unknown command: \(command)")
        }
    }

    /// `recognize`: exactly one positional PNG file and no options except help.
    private static func runRecognize(_ arguments: [String]) throws -> Int32 {
        var path: String?
        var index = 0
        while index < arguments.count {
            let raw = arguments[index]
            if raw == "--help" || raw == "-h" {
                print(usageText)
                return 0
            }
            if raw.hasPrefix("-") {
                throw HelperError.usage("unknown option for recognize: \(raw)")
            }
            guard path == nil else {
                throw HelperError.usage("unexpected argument for recognize: \(raw)")
            }
            guard !raw.isEmpty else {
                throw HelperError.usage("recognize requires a non-empty PNG path")
            }
            path = raw
            index += 1
        }
        guard let path else {
            throw HelperError.usage("recognize requires one PNG file")
        }
        return try Recognize.run(path: path)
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
    /// `run`: unknown options, missing values, invalid numbers, and invalid
    /// enum values exit 2 before any path is touched.
    private static func runServe(_ arguments: [String]) throws -> Int32 {
        var values: [String: String] = [:]
        var extraDiskValues: [String] = []
        var json = false
        var controlStdin = false
        var noRepo = false
        var repoReadOnly = false
        var sound = false
        var storage = TargetStorage()

        var index = 0
        while index < arguments.count {
            let raw = arguments[index]
            let (name, inlineValue) = splitOption(raw)

            if let option = TargetDiskOption(rawValue: name) {
                if let inlineValue {
                    try storage.add(option, inlineValue)
                    index += 1
                } else {
                    guard index + 1 < arguments.count else {
                        throw HelperError.usage("\(name) requires a value")
                    }
                    try storage.add(option, arguments[index + 1])
                    index += 2
                }
                continue
            }
            switch name {
            case "--help", "-h":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                print(usageText)
                return 0
            case "--json", "--control-stdin", "--no-repo", "--repo-ro", "--sound":
                if inlineValue != nil {
                    throw HelperError.usage("\(name) does not take a value")
                }
                switch name {
                case "--json": json = true
                case "--control-stdin": controlStdin = true
                case "--repo-ro": repoReadOnly = true
                case "--sound": sound = true
                default: noRepo = true
                }
                index += 1
            case "--extra-disk":
                if let inlineValue {
                    guard !inlineValue.isEmpty else {
                        throw HelperError.usage("--extra-disk requires a non-empty value")
                    }
                    extraDiskValues.append(inlineValue)
                    index += 1
                } else {
                    guard index + 1 < arguments.count else {
                        throw HelperError.usage("--extra-disk requires a value")
                    }
                    let value = arguments[index + 1]
                    guard !value.isEmpty else {
                        throw HelperError.usage("--extra-disk requires a non-empty value")
                    }
                    extraDiskValues.append(value)
                    index += 2
                }
            case "--image-dir", "--repo", "--state-dir", "--name",
                 "--cpus", "--memory-mb", "--ready-timeout", "--mac",
                 "--shutdown-timeout", "--mode", "--egress", "--display", "--disk",
                 "--net-fd", "--outbound-mac", "--restore":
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

        let modeValue = values["--mode"] ?? ServeMode.env.rawValue
        guard let mode = ServeMode(rawValue: modeValue) else {
            throw HelperError.usage(
                "--mode must be 'env', 'runner' or 'target', got '\(modeValue)'"
            )
        }
        if mode == .target {
            var given = Set(values.keys)
            if json { given.insert("--json") }
            if noRepo { given.insert("--no-repo") }
            if repoReadOnly { given.insert("--repo-ro") }
            if !extraDiskValues.isEmpty { given.insert("--extra-disk") }
            return try runTarget(
                values, given: given, controlStdin: controlStdin, sound: sound, storage: storage
            )
        }
        if let disk = storage.given.first {
            throw HelperError.usage("\(disk.option.rawValue) is only for --mode target")
        }
        if values["--disk"] != nil {
            throw HelperError.usage("--disk is only for --mode target")
        }
        if values["--outbound-mac"] != nil {
            throw HelperError.usage("--outbound-mac is only for --mode target")
        }
        if sound {
            guard mode != .runner else {
                throw HelperError.usage("--sound is not available with --mode runner")
            }
            guard values["--display"] != nil else {
                throw HelperError.usage("--sound needs --display")
            }
        }
        let restore = values["--restore"].map { URL(fileURLWithPath: absolutePath($0)) }
        if restore != nil {
            guard mode != .runner else {
                throw HelperError.usage("--restore is not available with --mode runner")
            }
            guard values["--display"] != nil, controlStdin else {
                throw HelperError.usage("--restore needs --display and --control-stdin")
            }
        }
        let netDescriptor = try SealedCard.descriptor(
            values["--net-fd"], mode: mode, mac: values["--mac"]
        )

        for required in ["--image-dir", "--state-dir", "--name"]
        where values[required] == nil {
            throw HelperError.usage("missing required option \(required)")
        }
        if noRepo && values["--repo"] != nil {
            throw HelperError.usage("--repo and --no-repo are mutually exclusive")
        }
        if repoReadOnly && noRepo {
            throw HelperError.usage("--repo-ro and --no-repo are mutually exclusive")
        }
        if repoReadOnly && values["--repo"] == nil {
            throw HelperError.usage("--repo-ro requires --repo")
        }
        if !noRepo && values["--repo"] == nil {
            throw HelperError.usage("missing required option --repo (or pass --no-repo)")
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

        let egressValue = values["--egress"] ?? EgressMode.on.rawValue
        guard let egress = EgressMode(rawValue: egressValue) else {
            throw HelperError.usage(
                "--egress must be 'on' or 'off', got '\(egressValue)'"
            )
        }

        var display: DisplaySize?
        if let displayValue = values["--display"] {
            guard let parsed = DisplaySize.parse(displayValue) else {
                throw HelperError.usage(
                    "--display must be <width>x<height> with an even width from "
                        + "\(DisplaySize.widthRange.lowerBound) to \(DisplaySize.widthRange.upperBound) "
                        + "and an even height from \(DisplaySize.heightRange.lowerBound) to "
                        + "\(DisplaySize.heightRange.upperBound), got '\(displayValue)'"
                )
            }
            guard mode != .runner else {
                throw HelperError.usage("--display is not available with --mode runner")
            }
            display = parsed
        }

        let extraDisks = try extraDiskValues.map { try parseExtraDisk($0) }
        let repo = noRepo
            ? nil
            : URL(fileURLWithPath: absolutePath(values["--repo"]!))

        let options = ServeOptions(
            imageDir: URL(fileURLWithPath: absolutePath(values["--image-dir"]!)),
            repo: repo,
            repoReadOnly: repoReadOnly,
            stateDir: URL(fileURLWithPath: stateDir),
            name: envName,
            cpus: try positiveInt(values, "--cpus", default: 4),
            memoryMB: try positiveInt(values, "--memory-mb", default: 4096),
            readyTimeout: TimeInterval(
                try positiveInt(values, "--ready-timeout", default: 180)
            ),
            mac: values["--mac"],
            json: json,
            controlStdin: controlStdin,
            shutdownTimeout: TimeInterval(
                try positiveInt(values, "--shutdown-timeout", default: 10)
            ),
            mode: mode,
            egress: egress,
            extraDisks: extraDisks,
            display: display,
            sound: sound,
            netDescriptor: netDescriptor,
            restore: restore
        )
        // Keep a strong reference for the whole run: VZ completion handlers
        // capture the runner weakly and must outlive this call.
        let runner = VMServeRunner(options: options)
        return runner.execute()
    }

    /// `serve --mode target` (Target.swift): a peer target. What a workspace
    /// has and a target does not — an image directory, a repository, a
    /// network, `--extra-disk`, a handshake to wait for — is refused by name.
    private static func runTarget(
        _ values: [String: String],
        given: Set<String>,
        controlStdin: Bool,
        sound: Bool,
        storage: TargetStorage
    ) throws -> Int32 {
        let refused: [(String, String)] = [
            ("--image-dir", "a target boots its own disk, not an image directory"),
            ("--repo", "a target shares no directory"),
            ("--repo-ro", "a target shares no directory"),
            ("--no-repo", "a target shares no directory anyway"),
            ("--egress", "a target's network card lets SSH in and nothing out"),
            ("--extra-disk", "a target's disks beside --disk are --data-disk"),
            ("--ready-timeout", "a target is not waited for"),
            ("--shutdown-timeout", "stopping a target cuts its power"),
            ("--json", "a target answers on the control channel only"),
        ]
        for (option, why) in refused where given.contains(option) {
            throw HelperError.usage("\(option) is not available with --mode target: \(why)")
        }
        for required in ["--state-dir", "--name", "--disk"] where values[required] == nil {
            throw HelperError.usage("missing required option \(required) for --mode target")
        }
        guard controlStdin else {
            throw HelperError.usage("--mode target needs --control-stdin")
        }
        let name = values["--name"]!
        guard !name.contains("/"), !name.isEmpty else {
            throw HelperError.usage("--name must be a non-empty name without '/': '\(name)'")
        }
        let stateDir = absolutePath(values["--state-dir"]!)
        if stateDir == "/" {
            throw HelperError.usage("--state-dir must not resolve to the filesystem root")
        }
        let displayValue = values["--display"] ?? "1280x800"
        guard let display = DisplaySize.parse(displayValue) else {
            throw HelperError.usage(
                "--display must be <width>x<height> with an even width from "
                    + "\(DisplaySize.widthRange.lowerBound) to \(DisplaySize.widthRange.upperBound) "
                    + "and an even height from \(DisplaySize.heightRange.lowerBound) to "
                    + "\(DisplaySize.heightRange.upperBound), got '\(displayValue)'"
            )
        }
        // A network card (MP contract item 10): its other end is a datagram
        // socket the runtime hands over as this descriptor, with the card's
        // address. Both or neither.
        let network: TargetNetwork?
        switch (values["--net-fd"], values["--mac"]) {
        case (nil, nil):
            network = nil
        case let (fdText?, mac?):
            guard let fd = Int32(fdText), fd > 2 else {
                throw HelperError.usage("--net-fd must be a descriptor number above 2, got '\(fdText)'")
            }
            guard isMACAddress(mac) else {
                throw HelperError.usage("--mac must be six two-digit hexadecimal groups, got '\(mac)'")
            }
            var type: Int32 = 0
            var length = socklen_t(MemoryLayout<Int32>.size)
            guard getsockopt(fd, SOL_SOCKET, SO_TYPE, &type, &length) == 0, type == SOCK_DGRAM else {
                throw HelperError.usage("--net-fd \(fd) is not a datagram socket")
            }
            network = TargetNetwork(descriptor: fd, mac: mac)
        default:
            throw HelperError.usage("--net-fd and --mac go together")
        }
        let outboundMAC = values["--outbound-mac"]
        if let outboundMAC, !isMACAddress(outboundMAC) {
            throw HelperError.usage(
                "--outbound-mac must be six two-digit hexadecimal groups, got '\(outboundMAC)'"
            )
        }
        let options = TargetOptions(
            stateDir: URL(fileURLWithPath: stateDir),
            name: name,
            disk: URL(fileURLWithPath: absolutePath(values["--disk"]!)),
            cpus: try positiveInt(values, "--cpus", default: 2),
            memoryMB: try positiveInt(values, "--memory-mb", default: 2048),
            display: display,
            network: network,
            outboundMAC: outboundMAC,
            sound: sound,
            restore: values["--restore"].map { URL(fileURLWithPath: absolutePath($0)) },
            storage: storage
        )
        // Kept for the whole run: the machine's completion handlers hold it
        // weakly.
        let server = TargetServer(options: options)
        return server.execute()
    }

    /// Parse one `--extra-disk <path>[:ro]`. Only an exact trailing `:ro` is a
    /// mode marker; every other colon is part of the host path.
    private static func parseExtraDisk(_ raw: String) throws -> ExtraDisk {
        var path = raw
        var readOnly = false
        if path.hasSuffix(":ro") {
            readOnly = true
            path = String(path.dropLast(3))
            guard !path.isEmpty else {
                throw HelperError.usage("--extra-disk requires a path before ':ro'")
            }
        }
        return ExtraDisk(
            url: URL(fileURLWithPath: absolutePath(path)),
            readOnly: readOnly
        )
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
