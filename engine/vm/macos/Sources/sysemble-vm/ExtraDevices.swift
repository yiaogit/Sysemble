// What a machine may be given beyond the devices every one has
// (docs/design/0029-network-and-devices.md, section 7): sound output, and for
// a peer target a second network card that reaches out. Neither is there
// unless it was asked for. A sealed machine gets neither: its modes do not
// take the options.

import Foundation
import Virtualization

enum ExtraDevices {
    /// Sound output through the host's own output device. There is no input
    /// stream, so there is no microphone to ask about.
    static func sound() -> VZVirtioSoundDeviceConfiguration {
        let output = VZVirtioSoundDeviceOutputStreamConfiguration()
        output.sink = VZHostAudioOutputStreamSink()
        let device = VZVirtioSoundDeviceConfiguration()
        device.streams = [output]
        return device
    }

    /// The card that reaches out, on the host's shared network. It is there
    /// beside the runtime's own card, which still lets SSH in.
    static func outboundCard(mac: String) throws -> VZVirtioNetworkDeviceConfiguration {
        guard let address = VZMACAddress(string: mac), address.isUnicastAddress else {
            throw HelperError.usage("--outbound-mac is not a network card address: '\(mac)'")
        }
        let card = VZVirtioNetworkDeviceConfiguration()
        card.attachment = VZNATNetworkDeviceAttachment()
        card.macAddress = address
        return card
    }
}
