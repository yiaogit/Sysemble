// The network card of a sealed machine made from a workspace's checkpoint
// (docs/plan/MC-contract.md, item 3).
//
// `serve --mode runner` boots the base image and may use the host's network:
// that image's own start-up script lets nothing out. A checkpoint's disk is
// one an agent had root on, so its script proves nothing. For it the runtime
// hands over the other end of the card as a datagram socket (`--net-fd`), as
// it does for a peer target, and the machine is on no network at all.

import Darwin
import Foundation
import Virtualization

enum SealedCard {
    /// The descriptor `--net-fd` names, checked; nil when it was not given.
    /// Only a runner takes one here (a peer target has its own parser), and
    /// only together with `--mac`.
    static func descriptor(_ text: String?, mode: ServeMode, mac: String?) throws -> Int32? {
        guard let text else { return nil }
        guard mode == .runner else {
            throw HelperError.usage("--net-fd is only for --mode target and --mode runner")
        }
        guard mac != nil else {
            throw HelperError.usage("--net-fd and --mac go together")
        }
        guard let fd = Int32(text), fd > 2 else {
            throw HelperError.usage("--net-fd must be a descriptor number above 2, got '\(text)'")
        }
        var type: Int32 = 0
        var length = socklen_t(MemoryLayout<Int32>.size)
        guard getsockopt(fd, SOL_SOCKET, SO_TYPE, &type, &length) == 0, type == SOCK_DGRAM else {
            throw HelperError.usage("--net-fd \(fd) is not a datagram socket")
        }
        return fd
    }

    /// What the card is attached to: the descriptor, or the host's network
    /// when there is none.
    static func attachment(_ descriptor: Int32?) -> VZNetworkDeviceAttachment {
        guard let descriptor else { return VZNATNetworkDeviceAttachment() }
        return VZFileHandleNetworkDeviceAttachment(
            fileHandle: FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        )
    }
}
