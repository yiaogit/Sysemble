// The workspace's own display (design 0024 §3): `serve --display <W>x<H>`.
//
// A workspace started with a display gets a virtio graphics device, a USB
// keyboard and a pointing device, and the kernel command line says so
// (`sysemble.display=1`); an image with a desktop starts it when it sees that.
// On the host the picture is never shown by this file: the machine's view
// lives in a borderless window far off the screen that is never ordered in,
// and the picture is read from the view's surface when the runtime asks
// (`{"cmd":"frame"}` on the control channel).
//
// What makes that work was measured (S32): the view must be in a window, and
// the process must take and send application events — turning only the run
// loop is not enough once there is an application object. So a helper with a
// display pumps events where a helper without one turns the run loop; a
// helper without a display creates no application object and is unchanged.

import AppKit
import Foundation
import IOSurface
import Virtualization

/// `--display <W>x<H>`.
struct DisplaySize: Equatable {
    let width: Int
    let height: Int

    static let widthRange = 640...1920
    static let heightRange = 480...1080

    /// Parse `<W>x<H>`; nil when it is not two whole numbers, out of range,
    /// or odd.
    static func parse(_ text: String) -> DisplaySize? {
        let parts = text.split(separator: "x", omittingEmptySubsequences: false)
        guard parts.count == 2,
              let width = Int(parts[0]), let height = Int(parts[1]),
              String(width) == parts[0], String(height) == parts[1],
              widthRange.contains(width), heightRange.contains(height),
              width % 2 == 0, height % 2 == 0
        else {
            return nil
        }
        return DisplaySize(width: width, height: height)
    }
}

/// What asking for a frame came to.
enum FrameOutcome {
    /// The picture is the one named by `known`: nothing was written.
    case unchanged(seed: String, width: Int, height: Int)
    /// The picture was written to the path.
    case written(seed: String, width: Int, height: Int, bytes: Int)
    /// The guest has not lit the display yet (or the surface is gone for the
    /// moment, as after the host slept).
    case noPicture
    case failed(String)
}

final class WorkspaceDisplay {
    let size: DisplaySize
    private var window: NSWindow?
    private var view: VZVirtualMachineView?

    /// Before the machine is made: the application object, as a program
    /// without a Dock icon that is never activated.
    static func prepareApplication() {
        let application = NSApplication.shared
        application.setActivationPolicy(.accessory)
    }

    /// After the machine is made and before the main loop: the view, in a
    /// window that is never shown, and the word that launching is over.
    init(size: DisplaySize, machine: VZVirtualMachine) {
        self.size = size
        let frame = NSRect(x: 0, y: 0, width: size.width, height: size.height)
        let machineView = VZVirtualMachineView(frame: frame)
        machineView.virtualMachine = machine
        machineView.wantsLayer = true
        machineView.capturesSystemKeys = false
        if #available(macOS 14.0, *) {
            // The guest keeps the size it was given; the window never changes.
            machineView.automaticallyReconfiguresDisplay = false
        }
        let hidden = NSWindow(
            contentRect: NSRect(x: -30000, y: -30000, width: size.width, height: size.height),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        hidden.isReleasedWhenClosed = false
        hidden.contentView = machineView
        hidden.orderOut(nil)
        view = machineView
        window = hidden
        NSApplication.shared.finishLaunching()
    }

    /// One turn of the main loop for a helper with a display: wait at most
    /// `interval` for an application event, send it and whatever else is
    /// already there, and let the windows update. The run loop (and with it
    /// the main queue: the machine's callbacks, the signal sources) is turned
    /// by the wait itself.
    static func pump(_ interval: TimeInterval) {
        autoreleasepool {
            let application = NSApplication.shared
            var until = Date(timeIntervalSinceNow: interval)
            while let event = application.nextEvent(
                matching: .any, until: until, inMode: .default, dequeue: true
            ) {
                application.sendEvent(event)
                // What is already queued is taken without waiting again.
                until = Date.distantPast
            }
            application.updateWindows()
        }
    }

    /// The number of the window that is never shown, for the events made
    /// for the view (a peer target's keys and pointer).
    var windowNumber: Int {
        window?.windowNumber ?? 0
    }

    /// Hand an input event to the machine's view, as the window would hand
    /// it a real one (a peer target's keys and pointer; MP contract item 4).
    func deliver(_ event: NSEvent) {
        guard let view else { return }
        switch event.type {
        case .keyDown: view.keyDown(with: event)
        case .keyUp: view.keyUp(with: event)
        case .flagsChanged: view.flagsChanged(with: event)
        case .mouseMoved: view.mouseMoved(with: event)
        case .leftMouseDown: view.mouseDown(with: event)
        case .leftMouseUp: view.mouseUp(with: event)
        case .leftMouseDragged: view.mouseDragged(with: event)
        case .rightMouseDown: view.rightMouseDown(with: event)
        case .rightMouseUp: view.rightMouseUp(with: event)
        case .rightMouseDragged: view.rightMouseDragged(with: event)
        case .otherMouseDown: view.otherMouseDown(with: event)
        case .otherMouseUp: view.otherMouseUp(with: event)
        case .otherMouseDragged: view.otherMouseDragged(with: event)
        case .scrollWheel: view.scrollWheel(with: event)
        default: writeStderr("sysemble-vm: warning: an input event of an unexpected type \(event.type.rawValue)")
        }
    }

    /// Whether the window is on screen, key, or the process active: none of
    /// these may ever be true (the picture is read, never shown).
    var shown: Bool {
        guard let window else { return false }
        return window.isVisible || window.isKeyWindow || NSApplication.shared.isActive
    }

    private func surface() -> IOSurface? {
        func find(_ layer: CALayer?, _ depth: Int) -> IOSurface? {
            guard let layer, depth < 5 else { return nil }
            if let surface = layer.contents as? IOSurface { return surface }
            for sublayer in layer.sublayers ?? [] {
                if let surface = find(sublayer, depth + 1) { return surface }
            }
            return nil
        }
        return find(view?.layer, 0)
    }

    /// The picture as it is now. `known` is the seed of the picture the
    /// caller already has; when it still names the picture, nothing is
    /// copied or written. Otherwise the picture is written to `path` as a
    /// PNG, through a temporary name beside it.
    func frame(to path: String, known: String?) -> FrameOutcome {
        guard let surface = surface() else { return .noPicture }
        // The surface's number and its change count together: a count alone
        // starts over when the system gives the view another surface.
        let seed = "\(IOSurfaceGetID(surface)):\(surface.seed)"
        let width = surface.width
        let height = surface.height
        guard width > 0, height > 0 else { return .noPicture }
        if let known, known == seed {
            return .unchanged(seed: seed, width: width, height: height)
        }

        surface.lock(options: .readOnly, seed: nil)
        let bytesPerRow = surface.bytesPerRow
        let pixels = Data(bytes: surface.baseAddress, count: bytesPerRow * height)
        surface.unlock(options: .readOnly, seed: nil)

        let info = CGBitmapInfo(
            rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
                | CGBitmapInfo.byteOrder32Little.rawValue
        )
        guard let provider = CGDataProvider(data: pixels as CFData),
              let image = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                  bytesPerRow: bytesPerRow, space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: info, provider: provider, decode: nil,
                  shouldInterpolate: false, intent: .defaultIntent
              ),
              let png = NSBitmapImageRep(cgImage: image)
                  .representation(using: .png, properties: [:])
        else {
            return .failed("cannot encode the picture")
        }

        let temporary = path + ".tmp"
        do {
            // Whatever has that name goes first, and the new file is made
            // without following a link: nothing is written through one.
            unlink(temporary)
            try writeNewFile(temporary, png)
        } catch {
            return .failed("cannot write \(temporary): \(error.localizedDescription)")
        }
        guard rename(temporary, path) == 0 else {
            let reason = String(cString: strerror(errno))
            unlink(temporary)
            return .failed("cannot move the picture to \(path): \(reason)")
        }
        return .written(seed: seed, width: width, height: height, bytes: png.count)
    }

    /// When the machine has stopped: the view lets go of it first, then the
    /// window is closed.
    func close() {
        view?.virtualMachine = nil
        window?.contentView = nil
        window?.close()
        view = nil
        window = nil
    }
}
