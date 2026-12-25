// Build the VZVirtualMachineConfiguration for the Sysemble engine VM.
//
// `run` device set (frozen by the workplan): virtio-blk root disk, two virtiofs
// shares (repo read-only, out read-write), virtio-net NAT, virtio entropy, and
// one virtio console serial port whose output goes to <out>/vm-serial.log.
//
// `serve` device set (P2-a2 + M1-K5): virtio-blk root disk plus any
// --extra-disk images in flag order, virtiofs repo read-write at /work (absent
// with --no-repo), virtiofs control read-write at /run/sysemble, virtio-net NAT
// with an optional persistent MAC, virtio entropy, and the serial console. The
// kernel cmdline carries sysemble.mode=env and, with --mode runner,
// sysemble.runner=1. There is no graphics device, no vsock, and no port proxy
// in either mode; the host reaches the guest over VZ NAT.

import Foundation
import Virtualization

enum VZVMBuilder {
    /// Kernel command line frozen by the P1-e3 workplan. The E3a image boots a
    /// raw ext4 root on /dev/vda and starts the systemd multi-user target,
    /// whose sysemble-vm-agent.service handles the file protocol. The `serve`
    /// composition lives in ServeCommandLine.swift (pure, unit-testable).
    static let kernelCommandLine = ServeCommandLine.base

    /// Kept as named constants for the existing static checks and readers; the
    /// authoritative composition is `ServeCommandLine.make(...)`.
    static let envModeFragment = ServeCommandLine.envModeFragment
    static let runnerModeFragment = ServeCommandLine.runnerModeFragment
    static let noRepoFragment = ServeCommandLine.noRepoFragment
    static let repoROFragment = ServeCommandLine.repoROFragment
    static let egressOffFragment = ServeCommandLine.egressOffFragment
    static let serveKernelCommandLine = ServeCommandLine.make(
        mode: .env, noRepo: false, repoRO: false, egressOff: false
    )

    static func serveCommandLine(
        mode: ServeMode,
        noRepo: Bool,
        repoRO: Bool = false,
        egressOff: Bool = false,
        display: Bool = false
    ) -> String {
        var line = ServeCommandLine.make(
            mode: mode, noRepo: noRepo, repoRO: repoRO, egressOff: egressOff,
            display: display
        )
        // Test-only hook (documented in README): append a diagnostic fragment
        // such as `init=/bin/sh` so a test can read /proc/cmdline on an image
        // whose bootstrap does not know the no-repo marker yet. Unset in normal
        // runs, so the production cmdline is exactly ServeCommandLine's output.
        if let extra = ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_EXTRA_CMDLINE"] {
            let trimmed = extra.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                line += " " + trimmed
            }
        }
        return line
    }

    static let repoTag = "sysemble-repo"
    static let outTag = "sysemble-out"
    static let rosettaTag = "rosetta"
    static let engineTag = "sysemble-engine"
    static let controlTag = "sysemble-control"

    /// Validate CPU/memory against the ranges Virtualization.framework reports
    /// for this host. These are usage errors (exit 2), checked before --out is
    /// touched.
    static func validateResources(cpus: Int, memoryMB: Int) throws {
        let minimumCPUs = VZVirtualMachineConfiguration.minimumAllowedCPUCount
        let maximumCPUs = VZVirtualMachineConfiguration.maximumAllowedCPUCount
        guard cpus >= minimumCPUs && cpus <= maximumCPUs else {
            throw HelperError.usage(
                "--cpus \(cpus) is outside this host's Virtualization.framework range "
                    + "\(minimumCPUs)...\(maximumCPUs)"
            )
        }

        let bytesPerMiB: UInt64 = 1024 * 1024
        guard memoryMB > 0, UInt64(memoryMB) <= UInt64.max / bytesPerMiB else {
            throw HelperError.usage("--memory-mb \(memoryMB) is not a valid memory size")
        }
        let memoryBytes = UInt64(memoryMB) * bytesPerMiB
        let minimumMemory = VZVirtualMachineConfiguration.minimumAllowedMemorySize
        let maximumMemory = VZVirtualMachineConfiguration.maximumAllowedMemorySize
        guard memoryBytes >= minimumMemory && memoryBytes <= maximumMemory else {
            throw HelperError.usage(
                "--memory-mb \(memoryMB) is outside this host's Virtualization.framework "
                    + "range \(minimumMemory / bytesPerMiB)...\(maximumMemory / bytesPerMiB) MiB"
            )
        }
    }

    static func makeConfiguration(
        imageDirectory: URL,
        diskImage: URL,
        repo: URL,
        out: URL,
        cpus: Int,
        memoryMB: Int,
        rosetta: Bool,
        engineImage: URL?,
        serialRead: FileHandle,
        serialWrite: FileHandle
    ) throws -> VZVirtualMachineConfiguration {
        try validateResources(cpus: cpus, memoryMB: memoryMB)

        let bootLoader = VZLinuxBootLoader(
            kernelURL: imageDirectory.appendingPathComponent("vmlinuz")
        )
        bootLoader.initialRamdiskURL = imageDirectory.appendingPathComponent("initrd.img")
        bootLoader.commandLine = kernelCommandLine

        let disk: VZDiskImageStorageDeviceAttachment
        do {
            disk = try VZDiskImageStorageDeviceAttachment(
                url: diskImage,
                readOnly: false,
                cachingMode: .cached,
                synchronizationMode: .fsync
            )
        } catch {
            throw HelperError.paths(
                "cannot attach disk image \(diskImage.path): \(error). Expected a raw image "
                    + "whose size is a multiple of 512 bytes."
            )
        }
        let blockDevice = VZVirtioBlockDeviceConfiguration(attachment: disk)

        let repoShare = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: repo, readOnly: true)
        )
        let repoDevice = VZVirtioFileSystemDeviceConfiguration(tag: repoTag)
        repoDevice.share = repoShare

        let outShare = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: out, readOnly: false)
        )
        let outDevice = VZVirtioFileSystemDeviceConfiguration(tag: outTag)
        outDevice.share = outShare

        var directorySharingDevices: [VZDirectorySharingDeviceConfiguration] = [
            repoDevice, outDevice
        ]
        if let engineImage {
            // P1-e5 engine-in-VM: the engine archive's directory is shared
            // read-only at /engine; the guest mounts it and uses
            // /engine/<basename>. Runner has already checked that the archive
            // exists, is non-empty, and is not in the filesystem root.
            let engineShare = VZSingleDirectoryShare(
                directory: VZSharedDirectory(
                    url: engineImage.deletingLastPathComponent(),
                    readOnly: true
                )
            )
            let engineDevice = VZVirtioFileSystemDeviceConfiguration(tag: engineTag)
            engineDevice.share = engineShare
            directorySharingDevices.append(engineDevice)
        }
        if rosetta {
            // VZLinuxRosettaDirectoryShare.availability was already checked as
            // installed by Runner; init() can still fail (for example if the
            // host policy changed between the check and here).
            let rosettaShare: VZLinuxRosettaDirectoryShare
            do {
                rosettaShare = try VZLinuxRosettaDirectoryShare()
            } catch {
                throw HelperError.vm(
                    "cannot attach the Rosetta for Linux directory share: "
                        + "\(detailedErrorDescription(error)). Run "
                        + "'softwareupdate --install-rosetta' and retry."
                )
            }
            let rosettaDevice = VZVirtioFileSystemDeviceConfiguration(tag: rosettaTag)
            rosettaDevice.share = rosettaShare
            directorySharingDevices.append(rosettaDevice)
        }

        let network = VZVirtioNetworkDeviceConfiguration()
        network.attachment = VZNATNetworkDeviceAttachment()

        let entropy = VZVirtioEntropyDeviceConfiguration()

        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: serialRead,
            fileHandleForWriting: serialWrite
        )

        let configuration = VZVirtualMachineConfiguration()
        configuration.bootLoader = bootLoader
        configuration.storageDevices = [blockDevice]
        configuration.directorySharingDevices = directorySharingDevices
        configuration.networkDevices = [network]
        configuration.entropyDevices = [entropy]
        configuration.serialPorts = [serial]
        configuration.cpuCount = cpus
        configuration.memorySize = UInt64(memoryMB) * 1024 * 1024

        do {
            try configuration.validate()
        } catch {
            let detail = detailedErrorDescription(error)
            let lowered = detail.lowercased()
            let hint = lowered.contains("entitlement")
                || lowered.contains("com.apple.security.virtualization")
                ? " Hint: run bash engine/vm/macos/build.sh to ad-hoc sign the helper "
                    + "with com.apple.security.virtualization."
                : ""
            throw HelperError.vm(
                "Virtualization.framework rejected the VM configuration: \(detail).\(hint)"
            )
        }
        return configuration
    }

    /// `serve` configuration (P2-a2 + M1-K5): the repository is shared
    /// read-write at `/work` unless `--no-repo`, the control directory
    /// read-write at `/run/sysemble`, and any `--extra-disk` images are attached
    /// in command-line order as /dev/vdb, /dev/vdc, ...
    ///
    /// There is deliberately no vsock, no port proxy, and no out/rosetta/engine
    /// share here: the host reaches the guest over VZ NAT and `ssh`.
    static func makeServeConfiguration(
        imageDirectory: URL,
        diskImage: URL,
        repo: URL?,
        repoReadOnly: Bool,
        control: URL,
        extraDisks: [ExtraDisk],
        mode: ServeMode,
        egress: EgressMode,
        cpus: Int,
        memoryMB: Int,
        mac: String?,
        display: DisplaySize? = nil,
        sound: Bool = false,
        netDescriptor: Int32? = nil,
        serialRead: FileHandle,
        serialWrite: FileHandle
    ) throws -> VZVirtualMachineConfiguration {
        try validateResources(cpus: cpus, memoryMB: memoryMB)

        let bootLoader = VZLinuxBootLoader(
            kernelURL: imageDirectory.appendingPathComponent("vmlinuz")
        )
        bootLoader.initialRamdiskURL = imageDirectory.appendingPathComponent("initrd.img")
        bootLoader.commandLine = serveCommandLine(
            mode: mode,
            noRepo: repo == nil,
            repoRO: repo != nil && repoReadOnly,
            egressOff: egress == .off,
            display: display != nil
        )

        let disk: VZDiskImageStorageDeviceAttachment
        do {
            disk = try VZDiskImageStorageDeviceAttachment(
                url: diskImage,
                readOnly: false,
                cachingMode: .cached,
                synchronizationMode: .fsync
            )
        } catch {
            throw HelperError.paths(
                "cannot attach disk image \(diskImage.path): \(error). Expected a raw image "
                    + "whose size is a multiple of 512 bytes."
            )
        }
        var storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]

        // Extra disks become the second, third, ... block device in the order
        // the flags were given. A read-only one is attached read-only at the
        // Virtualization.framework layer, so guest writes fail.
        for extra in extraDisks {
            let attachment: VZDiskImageStorageDeviceAttachment
            do {
                attachment = try VZDiskImageStorageDeviceAttachment(
                    url: extra.url,
                    readOnly: extra.readOnly,
                    cachingMode: .cached,
                    synchronizationMode: .fsync
                )
            } catch {
                throw HelperError.paths(
                    "cannot attach extra disk \(extra.url.path): \(error). Expected a raw "
                        + "image whose size is a multiple of 512 bytes."
                )
            }
            storageDevices.append(VZVirtioBlockDeviceConfiguration(attachment: attachment))
        }

        var directorySharingDevices: [VZDirectorySharingDeviceConfiguration] = []
        if let repo {
            let repoShare = VZSingleDirectoryShare(
                directory: VZSharedDirectory(url: repo, readOnly: repoReadOnly)
            )
            let repoDevice = VZVirtioFileSystemDeviceConfiguration(tag: repoTag)
            repoDevice.share = repoShare
            directorySharingDevices.append(repoDevice)
        }

        let controlShare = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: control, readOnly: false)
        )
        let controlDevice = VZVirtioFileSystemDeviceConfiguration(tag: controlTag)
        controlDevice.share = controlShare
        directorySharingDevices.append(controlDevice)

        let network = VZVirtioNetworkDeviceConfiguration()
        network.attachment = SealedCard.attachment(netDescriptor)
        if let mac {
            // `env up` persists one locally-administered address per
            // environment so restarting the guest keeps its DHCP lease/IP.
            guard let address = VZMACAddress(string: mac) else {
                throw HelperError.usage("--mac '\(mac)' is not a valid MAC address")
            }
            guard address.isUnicastAddress else {
                throw HelperError.usage("--mac '\(mac)' is not a unicast address")
            }
            network.macAddress = address
        }

        let entropy = VZVirtioEntropyDeviceConfiguration()

        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: serialRead,
            fileHandleForWriting: serialWrite
        )

        let configuration = VZVirtualMachineConfiguration()
        configuration.bootLoader = bootLoader
        configuration.storageDevices = storageDevices
        configuration.directorySharingDevices = directorySharingDevices
        configuration.networkDevices = [network]
        configuration.entropyDevices = [entropy]
        configuration.serialPorts = [serial]
        configuration.cpuCount = cpus
        configuration.memorySize = UInt64(memoryMB) * 1024 * 1024
        if let display, mode != .runner {
            // One picture of the size asked for, a keyboard, and a pointing
            // device that works in the picture's own coordinates (design
            // 0024 §3; the three devices of S29 and S30).
            let graphics = VZVirtioGraphicsDeviceConfiguration()
            graphics.scanouts = [
                VZVirtioGraphicsScanoutConfiguration(
                    widthInPixels: display.width, heightInPixels: display.height
                )
            ]
            configuration.graphicsDevices = [graphics]
            configuration.keyboards = [VZUSBKeyboardConfiguration()]
            configuration.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
            if sound {
                configuration.audioDevices = [ExtraDevices.sound()]
            }
        }

        do {
            try configuration.validate()
        } catch {
            let detail = detailedErrorDescription(error)
            let lowered = detail.lowercased()
            let hint = lowered.contains("entitlement")
                || lowered.contains("com.apple.security.virtualization")
                ? " Hint: run bash engine/vm/macos/build.sh to ad-hoc sign the helper "
                    + "with com.apple.security.virtualization."
                : ""
            throw HelperError.vm(
                "Virtualization.framework rejected the VM configuration: \(detail).\(hint)"
            )
        }
        return configuration
    }
}
