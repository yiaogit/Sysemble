// The disks of TargetStorage.swift as devices of the framework (design 0031,
// section 7).
//
// Who boots is not said here: the framework has no boot order to set, and the
// firmware finds it by itself, from the boot entries in the variable store or,
// with an empty main disk, from the disc (S39 is to show it).

import Foundation
import Virtualization

enum TargetStorageDevices {
    /// The devices to come after the main disk, in their order.
    static func make(_ storage: TargetStorage) throws -> [VZStorageDeviceConfiguration] {
        var made: [VZStorageDeviceConfiguration] = []
        for disk in storage.devices {
            let attachment = try attach(disk)
            if disk.option.removable {
                made.append(VZUSBMassStorageDeviceConfiguration(attachment: attachment))
            } else {
                made.append(VZVirtioBlockDeviceConfiguration(attachment: attachment))
            }
        }
        return made
    }

    /// Cached and synchronized as the main disk is (Target.swift), and for the
    /// same reason. What is read-only is so here, whatever the guest thinks.
    private static func attach(_ disk: TargetDisk) throws -> VZDiskImageStorageDeviceAttachment {
        do {
            return try VZDiskImageStorageDeviceAttachment(
                url: URL(fileURLWithPath: disk.path),
                readOnly: disk.option.readOnly,
                cachingMode: .cached,
                synchronizationMode: .fsync
            )
        } catch {
            throw HelperError.paths(
                "cannot attach \(disk.option.rawValue) \(disk.path): \(detailedErrorDescription(error))"
            )
        }
    }
}
