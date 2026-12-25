// A machine kept with its memory (docs/design/0028-suspend-resume.md,
// section 5): whether this machine can be, writing the memory to a file, and
// going on from one. The framework does both; what is here is what it asks
// for and what it does not say.
//
// The framework encrypts the file with a key the Mac's security chip gives
// out only while the screen is unlocked (S31: with the screen locked, a save
// fails with "permission denied" and nothing else). So that is looked at
// first, and said in words.

import CoreGraphics
import Foundation
import Virtualization

enum SavedMemory {
    /// The first system that has it.
    static let needs = "14.0"
    /// Writing gigabytes to a slow disk; the parent has its own patience.
    static let patience: TimeInterval = 900

    /// What the `ready` event and `status` say as `save_restore`. Asked of
    /// the configuration before the machine is made from it. When the
    /// framework refuses, each kind of device is taken out in turn and put
    /// back, to name the ones without which it would not.
    static func support(of configuration: VZVirtualMachineConfiguration) -> [String: Any] {
        let version = ProcessInfo.processInfo.operatingSystemVersion
        let system = "\(version.majorVersion).\(version.minorVersion).\(version.patchVersion)"
        var said: [String: Any] = ["supported": false, "system": system, "needs": needs]
        #if arch(arm64)
        guard #available(macOS 14.0, *) else {
            said["kind"] = "system"
            return said
        }
        do {
            try configuration.validateSaveRestoreSupport()
            said["supported"] = true
        } catch {
            said["kind"] = "configuration"
            said["error"] = detailedErrorDescription(error)
            said["blocked_by"] = blockers(of: configuration)
        }
        #else
        said["kind"] = "system"
        #endif
        return said
    }

    /// The same for a machine that is not asked about: one started without a
    /// display.
    static let notAsked: [String: Any] = ["supported": false, "kind": "mode", "needs": needs]

    #if arch(arm64)
    @available(macOS 14.0, *)
    private static func blockers(of configuration: VZVirtualMachineConfiguration) -> [String] {
        var found: [String] = []
        func without<T>(
            _ name: String, _ devices: ReferenceWritableKeyPath<VZVirtualMachineConfiguration, [T]>
        ) {
            let had = configuration[keyPath: devices]
            guard !had.isEmpty else { return }
            configuration[keyPath: devices] = []
            if (try? configuration.validateSaveRestoreSupport()) != nil {
                found.append(name)
            }
            configuration[keyPath: devices] = had
        }
        without("directory_shares", \.directorySharingDevices)
        without("network", \.networkDevices)
        without("graphics", \.graphicsDevices)
        without("audio", \.audioDevices)
        without("keyboards", \.keyboards)
        without("pointing_devices", \.pointingDevices)
        without("serial_ports", \.serialPorts)
        without("entropy", \.entropyDevices)
        // Of the disks only the removable ones are taken out (design 0031): a
        // machine without its main disk is no machine to ask about.
        let disks = configuration.storageDevices
        let fixed = disks.filter { !($0 is VZUSBMassStorageDeviceConfiguration) }
        if fixed.count < disks.count {
            configuration.storageDevices = fixed
            if (try? configuration.validateSaveRestoreSupport()) != nil {
                found.append("removable_storage")
            }
            configuration.storageDevices = disks
        }
        return found
    }
    #endif

    /// Whether the screen of the user's session is locked. A process outside
    /// a session of that kind cannot tell, and says no.
    static var screenIsLocked: Bool {
        guard let session = CGSessionCopyCurrentDictionary() as? [String: Any] else {
            return false
        }
        return (session["CGSSessionScreenIsLocked"] as? NSNumber)?.boolValue ?? false
    }

    static let lockedWords = "the screen of this Mac is locked, and the system gives out "
        + "the key for a machine's memory only while it is not"

    /// Why a save or restore did not happen: the framework's words, or the
    /// lock when that is what is behind them.
    struct Failure: Error {
        let message: String
        let locked: Bool

        init(_ error: Error) {
            locked = SavedMemory.screenIsLocked
            message = locked ? SavedMemory.lockedWords : detailedErrorDescription(error)
        }

        init(message: String, locked: Bool = false) {
            self.message = message
            self.locked = locked
        }

        /// The word for `kind` in an answer.
        var kind: String { locked ? "locked" : "failed" }
    }

    /// Write the memory of the paused `machine` to `path`, which does not
    /// exist yet; its size in bytes. `pump` turns the main loop. Nothing is
    /// left at `path` when this fails.
    static func write(
        _ machine: VZVirtualMachine, to path: String, pump: (TimeInterval) -> Void
    ) -> Result<Int, Failure> {
        if screenIsLocked {
            return .failure(Failure(message: lockedWords, locked: true))
        }
        #if arch(arm64)
        guard #available(macOS 14.0, *) else {
            return .failure(Failure(message: "this system cannot save a machine's memory"))
        }
        let url = URL(fileURLWithPath: path)
        let failure = wait(pump) { done in
            machine.saveMachineStateTo(url: url, completionHandler: done)
        }
        if let failure {
            try? FileManager.default.removeItem(at: url)
            return .failure(failure)
        }
        // The memory has everything the guest had in it, passwords too.
        chmod(path, 0o600)
        guard let bytes = fileSize(path), bytes > 0 else {
            try? FileManager.default.removeItem(at: url)
            return .failure(Failure(message: "the system wrote no memory to \(path)"))
        }
        return .success(Int(bytes))
        #else
        return .failure(Failure(message: "this system cannot save a machine's memory"))
        #endif
    }

    /// Bring the memory in `file` back into `machine`, which has not been
    /// started, and let it run.
    static func read(
        _ machine: VZVirtualMachine, from file: URL, pump: (TimeInterval) -> Void
    ) -> Failure? {
        if screenIsLocked {
            return Failure(message: lockedWords, locked: true)
        }
        #if arch(arm64)
        guard #available(macOS 14.0, *) else {
            return Failure(message: "this system cannot restore a machine's memory")
        }
        let failure = wait(pump) { done in
            machine.restoreMachineStateFrom(url: file, completionHandler: done)
        }
        if let failure { return failure }
        return wait(pump) { done in
            machine.__resume { error in done(error) }
        }
        #else
        return Failure(message: "this system cannot restore a machine's memory")
        #endif
    }

    /// Start something of the framework's and turn the main loop until it is
    /// done; `nil` when it went well.
    private static func wait(
        _ pump: (TimeInterval) -> Void, _ start: (@escaping (Error?) -> Void) -> Void
    ) -> Failure? {
        final class Answer { var given = false; var error: Error? }
        let answer = Answer()
        start { error in
            answer.error = error
            answer.given = true
        }
        let deadline = Date().addingTimeInterval(patience)
        while !answer.given && Date() < deadline {
            pump(0.002)
        }
        guard answer.given else {
            return Failure(message: "no answer from the system within \(Int(patience)) s")
        }
        return answer.error.map { Failure($0) }
    }

    /// The machine identifier kept in `file`, made there the first time. A
    /// memory goes on only in a machine that has the one it had.
    static func machineIdentifier(in file: URL) throws -> VZGenericMachineIdentifier {
        if let data = try? Data(contentsOf: file),
           let identifier = VZGenericMachineIdentifier(dataRepresentation: data) {
            return identifier
        }
        let identifier = VZGenericMachineIdentifier()
        try identifier.dataRepresentation.write(to: file)
        return identifier
    }

    /// The file a `save` may write: directly in `suspending` in the state
    /// directory, and not there yet. `nil`: it may.
    static func refusal(of path: String, stateDir: URL) -> String? {
        let directory = stateDir.appendingPathComponent("suspending", isDirectory: true)
        guard isDirectory(directory.path), isFile(path, directlyIn: directory) else {
            return "the path is not a file in `suspending` in the state directory"
        }
        return FileManager.default.fileExists(atPath: path)
            ? "there is a file at the path already" : nil
    }
}
