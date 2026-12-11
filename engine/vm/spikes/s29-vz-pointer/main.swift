// S2 spike: boot the existing arm64 image with a virtio display and try to
// capture its framebuffer without ever showing a window.
//
// Build/sign with run.sh. The app uses NSApplication's accessory activation
// policy (no Dock item), a hidden borderless window, and an in-process
// VZVirtualMachineView. No screen capture or accessibility API is used.

import AppKit
import CoreImage
import Foundation
import IOSurface
import Virtualization

final class Spike: NSObject, NSApplicationDelegate {
    let imageDir: URL
    let workDir: URL
    let framesDir: URL
    let logDir: URL
    let cpus: Int
    let memoryMiB: Int
    let durationSeconds: Double
    var injectUser: String?
    var injectDeadline: Date?
    var vm: VZVirtualMachine!
    var view: VZVirtualMachineView!
    var window: NSWindow!
    var serialLog: FileHandle!
    var serialIn: FileHandle!
    var serialLogURL: URL!
    var outURL: URL!
    var sentCommands = false
    var commandIndex = 0
    var nextCommandAt = Date()
    var pointerSent = false
    var started = Date()
    var timer: Timer?
    var frameIndex = 0
    var intervals: [Double] = []
    var lastCapture: Date?
    var captureMethod = "cacheDisplay"
    var failures: [String] = []
    var finished = false

    init(args: [String]) throws {
        func value(_ name: String, _ fallback: String? = nil) -> String? {
            if let i = args.firstIndex(of: name), i + 1 < args.count { return args[i + 1] }
            return fallback
        }
        imageDir = URL(fileURLWithPath: value("--image-dir")!)
        workDir = URL(fileURLWithPath: value("--work-dir")!)
        framesDir = URL(fileURLWithPath: value("--frames-dir")!)
        logDir = URL(fileURLWithPath: value("--log-dir")!)
        cpus = Int(value("--cpus", "2")!)!
        memoryMiB = Int(value("--memory-mb", "2048")!)!
        durationSeconds = Double(value("--seconds", "90")!)!
        injectUser = value("--inject-user")
        outURL = URL(fileURLWithPath: value("--out", logDir.appendingPathComponent("stage-a-serial.log").path)!)
        super.init()
    }

    func log(_ message: String) {
        let line = "\(ISO8601DateFormatter().string(from: Date())) \(message)\n"
        FileHandle.standardError.write(line.data(using: .utf8)!)
        if let h = try? FileHandle(forWritingTo: logDir.appendingPathComponent("spike.log")) {
            h.seekToEndOfFile(); h.write(line.data(using: .utf8)!); try? h.close()
        } else {
            try? line.write(to: logDir.appendingPathComponent("spike.log"), atomically: true, encoding: .utf8)
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        do {
            try startVM()
        } catch {
            log("FATAL start: \(error)")
            finish(2)
        }
    }

    func startVM() throws {
        let pipe = Pipe()
        serialIn = pipe.fileHandleForWriting
        let serialRead = pipe.fileHandleForReading
        serialLogURL = logDir.appendingPathComponent("serial.log")
        FileManager.default.createFile(atPath: serialLogURL.path, contents: nil)
        serialLog = try FileHandle(forWritingTo: serialLogURL)

        let boot = VZLinuxBootLoader(kernelURL: imageDir.appendingPathComponent("vmlinuz"))
        boot.initialRamdiskURL = imageDir.appendingPathComponent("initrd.img")
        boot.commandLine = "console=hvc0 root=/dev/vda rw rootfstype=ext4 init=/bin/bash"

        let disk = try VZDiskImageStorageDeviceAttachment(
            url: workDir.appendingPathComponent("disk.img"), readOnly: false)
        let config = VZVirtualMachineConfiguration()
        config.platform = VZGenericPlatformConfiguration()
        config.cpuCount = cpus
        config.memorySize = UInt64(memoryMiB) * 1024 * 1024
        config.bootLoader = boot
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: 1024, heightInPixels: 768)]
        config.graphicsDevices = [graphics]
        config.keyboards = [VZUSBKeyboardConfiguration()]
        config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: serialRead, fileHandleForWriting: serialLog)
        config.serialPorts = [serial]
        try config.validate()

        vm = VZVirtualMachine(configuration: config)
        view = VZVirtualMachineView(frame: NSRect(x: 0, y: 0, width: 1024, height: 768))
        view.virtualMachine = vm
        view.wantsLayer = true
        view.capturesSystemKeys = false
        view.automaticallyReconfiguresDisplay = false
        // A borderless window that is never ordered on screen. The view exists
        // in-process so AppKit still has a backing store for cacheDisplay.
        window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 1024, height: 768),
                          styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        // Hidden for the whole lifetime. Never order it on screen, never make it
        // key, never activate the process. `run.sh` does not offer another mode.
        window.orderOut(nil)
        window.makeFirstResponder(view)
        guard hiddenStateIsClean() else {
            finish(3)
            return
        }
        log("responder=\(String(describing: window.firstResponder.map { Swift.type(of: $0) })) acceptsFirstResponder=\(view.acceptsFirstResponder)")
        log("activationPolicy=\(NSApp.activationPolicy().rawValue) windowVisible=\(window.isVisible) appActive=\(NSApp.isActive) keyWindow=\(window.isKeyWindow) frame=\(window.frame) alpha=\(window.alphaValue) onActiveSpace=\(window.isOnActiveSpace)")

        started = Date()
        log("starting vm")
        vm.start { [weak self] result in
            guard let self else { return }
            switch result {
            case .failure(let error):
                self.log("FATAL vm.start: \(error)")
                self.finish(2)
            case .success:
                self.log("vm started")
                DispatchQueue.main.asyncAfter(deadline: .now() + 2.0) { self.postBoot() }
            }
        }
    }

    func postBoot() {
        log("view inWindow=\(view.window != nil) windowVisible=\(window.isVisible) appActive=\(NSApp.isActive) keyWindow=\(window.isKeyWindow) frame=\(window.frame) alpha=\(window.alphaValue)")
        let end = Date().addingTimeInterval(durationSeconds)
        timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            guard let self else { return }
            if Date() >= end { self.finish(0); return }
            if !self.sentCommands && Date().timeIntervalSince(self.started) > 8 && Date() >= self.nextCommandAt {
                let cmds = [
                    "mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev; modprobe -a hid hid_generic usbhid evdev; timeout 6 cat /dev/input/event2 | od -An -v -tx1; echo __S29_PTR_END__"
                ]
                if self.commandIndex < cmds.count {
                    let cmd = cmds[self.commandIndex] + "; echo __S29_DONE_\(self.commandIndex+1)_$?__\n"
                    var pos = cmd.startIndex
                    while pos < cmd.endIndex {
                        let end = cmd.index(pos, offsetBy: 16, limitedBy: cmd.endIndex) ?? cmd.endIndex
                        self.serialIn.write(String(cmd[pos..<end]).data(using: .utf8)!)
                        Thread.sleep(forTimeInterval: 0.005)
                        pos = end
                    }
                    self.commandIndex += 1
                    self.nextCommandAt = Date().addingTimeInterval(0.6)
                } else {
                    self.sentCommands = true
                }
            }
            if self.sentCommands, Date().timeIntervalSince(self.started) > 10 {
                if !self.pointerSent { self.pointerSent = true; self.pointerBurst() }
            }
            if self.sentCommands && self.serialContains("__S29_PTR_END__") {
                if let data = try? String(contentsOf: self.serialLogURL, encoding: .utf8) {
                    try? data.write(to: self.outURL, atomically: true, encoding: .utf8)
                }
                self.finishNow(0)
                return
            }
            if let user = self.injectUser, self.serialContains("login:") {
                if self.injectDeadline == nil {
                    self.injectDeadline = Date().addingTimeInterval(2.0)
                    self.log("login prompt observed; injection scheduled")
                } else if let deadline = self.injectDeadline, Date() >= deadline {
                    self.injectUser = nil
                    self.injectDeadline = nil
                    self.type(user + "\n")
                }
            }
            if self.serialContains("login:") || !self.framesExist() {
                if let image = self.capture() {
                    self.save(image, name: self.framesExist() ? "frame-\(self.frameIndex).png" : "login.png")
                }
            }
        }
        if let _ = injectUser {
            log("will inject after login prompt")
        }
    }

    func serialContains(_ needle: String) -> Bool {
        guard let text = try? String(contentsOf: serialLogURL, encoding: .utf8) else { return false }
        return text.contains(needle)
    }

    func framesExist() -> Bool { frameIndex > 0 }

    func hiddenStateIsClean() -> Bool {
        if window.isVisible || NSApp.isActive || window.isKeyWindow {
            log("POLICY violation: visible=\(window.isVisible) active=\(NSApp.isActive) key=\(window.isKeyWindow)")
            return false
        }
        return true
    }

    func capture() -> NSImage? {
        guard hiddenStateIsClean() else {
            finish(4)
            return nil
        }
        // In-process layer rendering: the VZ view is layer-backed; never reads
        // the screen and never asks the window server for screen content.
        let bounds = view.bounds
        guard bounds.width > 0, bounds.height > 0 else { return nil }
        if let surface = view.layer?.sublayers?.first?.contents as? IOSurface {
            log("surface width=\(surface.width) height=\(surface.height) bpr=\(surface.bytesPerRow) fmt=\(surface.pixelFormat) alloc=\(surface.allocationSize)")
            surface.lock(options: .readOnly, seed: nil)
            defer { surface.unlock(options: .readOnly, seed: nil) }
            let width = surface.width
            let height = surface.height
            let bytesPerRow = surface.bytesPerRow
            let base = surface.baseAddress
            do {
                let count = bytesPerRow * height
                let data = Data(bytes: base, count: count)
                let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue
                    | CGBitmapInfo.byteOrder32Little.rawValue)
                if let provider = CGDataProvider(data: data as CFData),
                   let cg = CGImage(width: width, height: height, bitsPerComponent: 8,
                                    bitsPerPixel: 32, bytesPerRow: bytesPerRow,
                                    space: CGColorSpaceCreateDeviceRGB(),
                                    bitmapInfo: info, provider: provider,
                                    decode: nil, shouldInterpolate: false,
                                    intent: .defaultIntent) {
                    log("capture source=IOSurface raw size=\(width)x\(height)")
                    return NSImage(cgImage: cg, size: bounds.size)
                }
            }
            failures.append("IOSurface raw conversion failed")
        }
        if let layer = view.layer {
            let width = Int(bounds.width)
            let height = Int(bounds.height)
            guard let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                isPlanar: false, colorSpaceName: .deviceRGB,
                bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
            guard let ctx = NSGraphicsContext(bitmapImageRep: rep) else { return nil }
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = ctx
            ctx.cgContext.setFillColor(NSColor.black.cgColor)
            ctx.cgContext.fill(CGRect(x: 0, y: 0, width: width, height: height))
            layer.displayIfNeeded()
            layer.render(in: ctx.cgContext)
            NSGraphicsContext.restoreGraphicsState()
            if !framesExist() { dumpLayer(layer, depth: 0) }
            let image = NSImage(size: bounds.size)
            image.addRepresentation(rep)
            return image
        }
        guard let rep = view.bitmapImageRepForCachingDisplay(in: bounds) else { return nil }
        rep.size = bounds.size
        view.cacheDisplay(in: bounds, to: rep)
        let image = NSImage(size: bounds.size)
        image.addRepresentation(rep)
        return image
    }

    func dumpLayer(_ layer: CALayer, depth: Int) {
        guard depth < 4 else { return }
        let contentsType = layer.contents.map { String(describing: Swift.type(of: $0)) } ?? "nil"
        log("layer depth=\(depth) class=\(Swift.type(of: layer)) contents=\(contentsType) sublayers=\(layer.sublayers?.count ?? 0) bounds=\(layer.bounds)")
        for sub in layer.sublayers ?? [] { dumpLayer(sub, depth: depth + 1) }
    }

    func save(_ image: NSImage, name: String) {
        guard let tiff = image.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else {
            failures.append("PNG encode failed for \(name)")
            return
        }
        let path = framesDir.appendingPathComponent(name)
        try? png.write(to: path)
        let now = Date()
        if let last = lastCapture {
            intervals.append(now.timeIntervalSince(last))
        }
        lastCapture = now
        frameIndex += 1
        log("capture \(name) bytes=\(png.count) frames=\(frameIndex) interval=\(intervals.last ?? -1) visible=\(window.isVisible) active=\(NSApp.isActive)")
        // Also dump a tiny RGB histogram so a black/empty frame is obvious.
        if let data = rep.bitmapData {
            let count = min(rep.bytesPerRow * rep.pixelsHigh, 1024 * 768 * 4)
            var nonzero = 0
            for i in stride(from: 0, to: count, by: 97) where data[i] != 0 { nonzero += 1 }
            log("pixels nonzero_samples=\(nonzero)")
        }
    }

    func mouse(_ type: NSEvent.EventType, _ p: NSPoint) {
        guard let e = NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) else { return }
        switch type {
        case .mouseMoved: view.mouseMoved(with: e)
        case .leftMouseDown: view.mouseDown(with: e)
        case .leftMouseUp: view.mouseUp(with: e)
        default: break
        }
    }
    func pointerBurst() {
        let pts = [NSPoint(x:0,y:0),NSPoint(x:1023,y:0),NSPoint(x:0,y:767),NSPoint(x:1023,y:767),NSPoint(x:512,y:384)]
        for p in pts { mouse(.mouseMoved,p); Thread.sleep(forTimeInterval:0.2) }
        mouse(.leftMouseDown,NSPoint(x:512,y:384)); Thread.sleep(forTimeInterval:0.1); mouse(.leftMouseUp,NSPoint(x:512,y:384))
        log("pointer burst sent")
    }

    func keyEvent(_ chars: String, keyCode: UInt16) {
        let timestamp = ProcessInfo.processInfo.systemUptime
        if let down = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
                                       timestamp: timestamp, windowNumber: window.windowNumber,
                                       context: nil, characters: chars,
                                       charactersIgnoringModifiers: chars,
                                       isARepeat: false, keyCode: keyCode) {
            view.keyDown(with: down)
        }
        if let up = NSEvent.keyEvent(with: .keyUp, location: .zero, modifierFlags: [],
                                     timestamp: timestamp, windowNumber: window.windowNumber,
                                     context: nil, characters: chars,
                                     charactersIgnoringModifiers: chars,
                                     isARepeat: false, keyCode: keyCode) {
            view.keyUp(with: up)
        }
    }

    func type(_ text: String) {
        let map: [Character: UInt16] = ["a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,
            "b":11,"q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,"6":22,
            "5":23,"9":25,"7":26,"8":28,"0":29,"o":31,"u":32,"i":34,"p":35,"l":37,"j":38,"k":40,
            "n":45,"m":46,".":47," ":49,"\n":36]
        for ch in text { if let code = map[ch] { keyEvent(String(ch), keyCode: code) } }
        log("injected \(text.count) key(s)")
    }

    func finish(_ code: Int32) {
        if finished { return }
        finished = true
        timer?.invalidate()
        if vm != nil, vm.state != .stopped {
            vm.stop { [weak self] error in
                if let error { self?.log("stop error: \(error)") }
                self?.log("vm stopped")
                self?.finishNow(code)
            }
        } else { finishNow(code) }
    }

    func finishNow(_ code: Int32) {
        let summary: [String: Any] = ["frames": frameIndex, "intervals": intervals,
            "median_interval": intervals.sorted().isEmpty ? -1 : intervals.sorted()[intervals.count/2],
            "activation_policy": NSApp.activationPolicy().rawValue,
            "window_visible": window.isVisible, "app_active": NSApp.isActive,
            "failures": failures]
        if let data = try? JSONSerialization.data(withJSONObject: summary, options: [.prettyPrinted, .sortedKeys]) {
            try? data.write(to: logDir.appendingPathComponent("summary.json"))
            FileHandle.standardOutput.write(data); FileHandle.standardOutput.write("\n".data(using: .utf8)!)
        }
        NSApp.terminate(nil)
        exit(code)
    }
}

let args = Array(CommandLine.arguments.dropFirst())
do {
    let app = NSApplication.shared
    let spike = try Spike(args: args)
    app.delegate = spike
    app.setActivationPolicy(.accessory)
    app.run()
} catch {
    FileHandle.standardError.write("FATAL args: \(error)\n".data(using: .utf8)!)
    exit(2)
}
