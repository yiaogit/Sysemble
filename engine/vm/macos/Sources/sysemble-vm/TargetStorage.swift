// The disks a peer target may have beside its main one (design 0031, section
// 7): what `--disc`, `--data-disk`, `--usb-disk` and `--usb-disk-ro` say, what
// is refused, and the order in which the guest is given the devices. Making
// them is TargetStorageDevices.swift.
//
// Nothing of the framework here, so that tests/storage_probe.swift can be
// compiled with this file and Support.swift alone (tests/vm_test.sh, no VM).

import Darwin
import Foundation

/// The four options, spelled as they are given.
enum TargetDiskOption: String {
    /// A disk like the main one: `/dev/vdb` onwards.
    case data = "--data-disk"
    /// The installation disc.
    case disc = "--disc"
    /// The image of a USB stick, and one the guest cannot write to.
    case stick = "--usb-disk"
    case readOnlyStick = "--usb-disk-ro"

    /// A USB mass storage device rather than a virtio one.
    var removable: Bool { self != .data }

    var readOnly: Bool {
        switch self {
        case .data, .stick: return false
        case .disc, .readOnlyStick: return true
        }
    }
}

struct TargetDisk: Equatable {
    let option: TargetDiskOption
    /// Absolute, links not followed: the file as the caller named it.
    let path: String
}

struct TargetStorage: Equatable {
    /// In the order of the command line.
    private(set) var given: [TargetDisk] = []

    /// The first macOS with a USB mass storage device for a guest. The helper
    /// itself runs on nothing older, so the device is always there; it is asked
    /// all the same, so that what is missing is said should that ever change.
    static let removableNeeds = 13

    /// Take one option with its value. Only the command line is looked at.
    mutating func add(_ option: TargetDiskOption, _ value: String) throws {
        guard !value.isEmpty else {
            throw HelperError.usage("\(option.rawValue) requires a non-empty value")
        }
        if option == .disc, given.contains(where: { $0.option == .disc }) {
            throw HelperError.usage("--disc may be given only once: there is one installation disc")
        }
        given.append(TargetDisk(option: option, path: absolutePath(value)))
    }

    /// The devices after the main disk, in the guest's order: the data disks,
    /// so that they follow `/dev/vda` whatever else there is, the disc, the
    /// sticks. Disks of one kind stay in the order they were given; the two
    /// options for sticks are one kind.
    var devices: [TargetDisk] {
        func taken(_ options: TargetDiskOption...) -> [TargetDisk] {
            given.filter { options.contains($0.option) }
        }
        return taken(.data) + taken(.disc) + taken(.stick, .readOnlyStick)
    }

    /// Refuse what cannot be attached, before anything is made: a system
    /// without the device (exit 4), a file that is not there, is not a plain
    /// one or has a length no disk has (exit 3), one file given twice, the
    /// main disk's included (exit 2). Links are followed, so two names of one
    /// file are the same file.
    func check(
        mainDisk: String,
        system: Int = ProcessInfo.processInfo.operatingSystemVersion.majorVersion
    ) throws {
        if system < Self.removableNeeds, given.contains(where: { $0.option.removable }) {
            throw HelperError.vm("this system version has no removable storage device")
        }
        var seen: [(name: String, file: FileIdentity)] = []
        // Whether the main disk is there is its own check's to say.
        if let info = Self.status(of: mainDisk) {
            seen.append((name: "--disk", file: FileIdentity(info)))
        }
        for disk in given {
            let name = disk.option.rawValue
            guard let info = Self.status(of: disk.path), (info.st_mode & S_IFMT) == S_IFREG else {
                throw HelperError.paths("\(name) is not a regular file: \(disk.path)")
            }
            guard info.st_size > 0, info.st_size % 512 == 0 else {
                throw HelperError.paths(
                    "\(name) is not a raw image, its length of \(info.st_size) bytes "
                        + "is not a positive multiple of 512: \(disk.path)"
                )
            }
            let file = FileIdentity(info)
            if let other = seen.first(where: { $0.file == file }) {
                throw HelperError.usage(
                    "the file of \(name) is given already, as \(other.name): \(disk.path)"
                )
            }
            seen.append((name: name, file: file))
        }
    }

    /// What makes a file the same one under another name.
    private struct FileIdentity: Equatable {
        let device: dev_t
        let number: ino_t

        init(_ info: stat) {
            device = info.st_dev
            number = info.st_ino
        }
    }

    /// What the system says of the file at `path`, links followed; nil when
    /// there is none.
    private static func status(of path: String) -> stat? {
        var info = stat()
        guard stat(path, &info) == 0 else { return nil }
        return info
    }
}
