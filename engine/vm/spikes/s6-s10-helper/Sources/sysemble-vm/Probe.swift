// `probe`: report whether this host can run Virtualization.framework and
// whether this executable is signed with the virtualization entitlement.
//
// The entitlement check deliberately builds a minimal VZ configuration and
// calls validate(); it never starts a VM. Apple documents this as the runtime
// check that fails when com.apple.security.virtualization is missing.
//
// Exit code is always 0 (except for invalid arguments), because probe is a
// diagnostic, not a gate: CI on a macOS runner reports supported=false instead
// of failing.

import Foundation
import Virtualization

enum SupportedStatus {
    case known(Bool)
    case unknown
}

struct ProbeResult {
    let supported: SupportedStatus
    let entitled: Bool
    let architecture: String
    let macOS: String
    let cpus: Int
    let rosetta: RosettaStatus
    /// guest.build_mode from a sysemble-vm.json, when one was found (P1-e5a).
    let buildMode: String?
    /// Why build_mode is unavailable, only when the caller named a directory.
    let buildModeReason: String?
    let reason: String

    var jsonObject: [String: Any] {
        var object: [String: Any] = [
            "entitled": entitled,
            "arch": architecture,
            "macos": macOS,
            "cpus": cpus,
            "rosetta": rosetta.availability.rawValue,
            "reason": reason
        ]
        if let buildMode {
            object["build_mode"] = buildMode
        }
        if let buildModeReason {
            object["build_mode_reason"] = buildModeReason
        }
        if let rosettaReason = rosetta.reason {
            object["rosetta_reason"] = rosettaReason
        }
        switch supported {
        case .known(let value):
            object["supported"] = value
        case .unknown:
            object["supported"] = "unknown"
        }
        return object
    }

    var supportedText: String {
        switch supported {
        case .known(let value):
            return value ? "true" : "false"
        case .unknown:
            return "unknown"
        }
    }
}

enum Probe {
    static func run(json: Bool, imageDir: String?) -> Int32 {
        let result = detect(imageDir: imageDir)
        if json {
            do {
                try emitJSON(result.jsonObject)
            } catch {
                // JSONSerialization cannot fail for the primitives above, but
                // keep probe's exit contract even if it somehow does.
                writeStderr("sysemble-vm: error: could not encode probe JSON: \(error)")
                return 0
            }
        } else {
            printHuman(result)
        }
        return 0
    }

    private static func printHuman(_ result: ProbeResult) {
        print("sysemble-vm probe")
        print("  supported: \(result.supportedText)")
        print("  entitled:  \(result.entitled ? "true" : "false")")
        print("  arch:      \(result.architecture)")
        print("  macos:     \(result.macOS)")
        print("  cpus:      \(result.cpus)")
        print("  rosetta:   \(result.rosetta.availability.rawValue)")
        if let buildMode = result.buildMode {
            print("  build_mode: \(buildMode)")
        }
        print("  reason:    \(result.reason)")
    }

    private static func detect(imageDir: String?) -> ProbeResult {
        let architecture = hostArchitecture()
        let macOS = macOSVersion()
        let cpus = ProcessInfo.processInfo.processorCount
        let rosetta = RosettaStatus.detect()
        let buildMode = readBuildMode(explicitDirectory: imageDir)
        var notes: [String] = []

        var supported: SupportedStatus = .unknown
        if #available(macOS 14.0, *) {
            let isSupported = VZVirtualMachine.isSupported
            supported = .known(isSupported)
            if !isSupported {
                notes.append(
                    "VZVirtualMachine.isSupported is false: this host cannot start a "
                        + "Virtualization.framework VM (hardware, OS policy, or a "
                        + "nested-virtualization restriction such as a CI runner)."
                )
            }
        } else {
            notes.append(
                "VZVirtualMachine.isSupported is only consulted on macOS 14+; "
                    + "reporting 'unknown' on macOS \(macOS)."
            )
        }

        let entitlement = checkEntitlement()
        if !entitlement.entitled {
            notes.append(entitlement.explanation)
        } else if let note = entitlement.note {
            notes.append(note)
        }

        if architecture != "arm64" {
            notes.append(
                "host architecture is \(architecture); the E3a guest image is arm64-only, "
                    + "so this prototype cannot boot it on this host."
            )
        }

        if let rosettaNote = rosetta.note {
            notes.append(rosettaNote)
        }

        if notes.isEmpty {
            notes.append(
                "ok: Virtualization.framework is supported and "
                    + "VZVirtualMachineConfiguration.validate() accepted the signature."
            )
        }

        return ProbeResult(
            supported: supported,
            entitled: entitlement.entitled,
            architecture: architecture,
            macOS: macOS,
            cpus: cpus,
            rosetta: rosetta,
            buildMode: buildMode.mode,
            buildModeReason: buildMode.reason,
            reason: notes.joined(separator: " ")
        )
    }

    private struct BuildModeInfo {
        let mode: String?
        let reason: String?
    }

    /// Read guest.build_mode from a sysemble-vm.json (P1-e5a).
    ///
    /// Source order: an explicit `probe --image-dir`, then the
    /// SYSEMBLE_VM_IMAGE_DIR override the desktop already uses, then the
    /// development-tree path so `sysemble-vm probe --json` from the repository
    /// root reports the built image without extra flags. A missing manifest is
    /// not a probe failure: probe stays a diagnostic and simply omits the
    /// field (an explicitly named directory adds build_mode_reason).
    private static func readBuildMode(explicitDirectory: String?) -> BuildModeInfo {
        let fileManager = FileManager.default
        var manifestPath: String?
        var explicit = false

        if let explicitDirectory {
            explicit = true
            manifestPath = absolutePath(explicitDirectory) + "/sysemble-vm.json"
        } else if let override = ProcessInfo.processInfo.environment["SYSEMBLE_VM_IMAGE_DIR"],
                  !override.isEmpty {
            explicit = true
            manifestPath = absolutePath(override) + "/sysemble-vm.json"
        } else {
            let candidate = fileManager.currentDirectoryPath
                + "/engine/vm/image/build/sysemble-vm.json"
            if fileManager.fileExists(atPath: candidate) {
                manifestPath = candidate
            }
        }

        guard let path = manifestPath else {
            return BuildModeInfo(mode: nil, reason: nil)
        }
        guard fileManager.fileExists(atPath: path) else {
            return BuildModeInfo(
                mode: nil,
                reason: explicit ? "manifest not found: \(path)" : nil
            )
        }

        do {
            let data = try Data(contentsOf: URL(fileURLWithPath: path))
            guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let guest = object["guest"] as? [String: Any],
                  let mode = guest["build_mode"] as? String,
                  !mode.isEmpty else {
                return BuildModeInfo(
                    mode: nil,
                    reason: explicit ? "manifest has no guest.build_mode: \(path)" : nil
                )
            }
            return BuildModeInfo(mode: mode, reason: nil)
        } catch {
            return BuildModeInfo(
                mode: nil,
                reason: explicit ? "cannot read \(path): \(error)" : nil
            )
        }
    }

    private struct EntitlementCheck {
        let entitled: Bool
        let explanation: String
        let note: String?
    }

    /// Build a throw-away 1 MiB kernel/initrd/disk and ask VZ to validate a
    /// configuration that references them. An unsigned process fails before
    /// any guest code runs; no VM is started.
    private static func checkEntitlement() -> EntitlementCheck {
        let fileManager = FileManager.default
        let directory = fileManager.temporaryDirectory
            .appendingPathComponent("sysemble-vm-probe-\(UUID().uuidString)", isDirectory: true)
        defer { try? fileManager.removeItem(at: directory) }

        do {
            try fileManager.createDirectory(
                at: directory,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
            let megabyte = Data(count: 1024 * 1024)
            for name in ["vmlinuz", "initrd.img", "disk.img"] {
                try megabyte.write(to: directory.appendingPathComponent(name))
            }
        } catch {
            // Without the throw-away image we cannot ask VZ to validate. Report
            // false conservatively, but make clear this is a setup failure and
            // not a rejected signature.
            return EntitlementCheck(
                entitled: false,
                explanation:
                    "could not create probe files under \(directory.path): \(error). "
                        + "Entitlement could not be determined.",
                note: nil
            )
        }

        do {
            let bootLoader = VZLinuxBootLoader(
                kernelURL: directory.appendingPathComponent("vmlinuz")
            )
            bootLoader.initialRamdiskURL = directory.appendingPathComponent("initrd.img")
            bootLoader.commandLine = "console=hvc0"

            let attachment = try VZDiskImageStorageDeviceAttachment(
                url: directory.appendingPathComponent("disk.img"),
                readOnly: true
            )
            let disk = VZVirtioBlockDeviceConfiguration(attachment: attachment)

            let configuration = VZVirtualMachineConfiguration()
            configuration.bootLoader = bootLoader
            configuration.storageDevices = [disk]
            configuration.cpuCount = VZVirtualMachineConfiguration.minimumAllowedCPUCount
            configuration.memorySize = VZVirtualMachineConfiguration.minimumAllowedMemorySize

            try configuration.validate()
            return EntitlementCheck(
                entitled: true,
                explanation: "",
                note: nil
            )
        } catch {
            let detail = detailedErrorDescription(error)
            let lowered = detail.lowercased()
            let mentionsEntitlement = lowered.contains("entitlement")
                || lowered.contains("com.apple.security.virtualization")
            // A host that cannot virtualize at all reports a support error, not
            // a signing error. Do not blame the signature for that; report it
            // as a note instead. The boolean still means "validate() did not
            // reject the signature".
            let mentionsUnsupportedHost = lowered.contains("not supported")
                || lowered.contains("unsupported")
                || lowered.contains("nested virtualization")

            if mentionsEntitlement {
                return EntitlementCheck(
                    entitled: false,
                    explanation:
                        "VZVirtualMachineConfiguration.validate() rejected this executable: "
                            + "\(detail). Re-run engine/vm/macos/build.sh so the binary is "
                            + "ad-hoc signed with com.apple.security.virtualization.",
                    note: nil
                )
            }
            if mentionsUnsupportedHost {
                return EntitlementCheck(
                    entitled: true,
                    explanation: "",
                    note:
                        "VZVirtualMachineConfiguration.validate() failed for a host-support "
                            + "reason, not a signing reason: \(detail)"
                )
            }
            if lowered.contains("virtualization") {
                return EntitlementCheck(
                    entitled: false,
                    explanation:
                        "VZVirtualMachineConfiguration.validate() failed while loading "
                            + "Virtualization.framework: \(detail). Sign the helper with "
                            + "com.apple.security.virtualization.",
                    note: nil
                )
            }
            return EntitlementCheck(
                entitled: true,
                explanation: "",
                note:
                    "VZVirtualMachineConfiguration.validate() returned a non-entitlement "
                        + "error: \(detail)"
            )
        }
    }
}
