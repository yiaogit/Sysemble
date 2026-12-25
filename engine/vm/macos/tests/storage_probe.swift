// Static probe for TargetStorage.swift (compiled with it and Support.swift by
// tests/vm_test.sh, no VM).
//
// usage: storage-probe <an empty directory>
//
// What the options for a peer target's further disks say (design 0031,
// section 7): which device each makes, their order, and every refusal with
// its exit code, before anything of the framework is touched.

import Darwin
import Foundation

@main
struct StorageProbe {
    static var passed = 0
    static var failed = 0

    static func check(_ name: String, _ condition: Bool, _ detail: String = "") {
        if condition {
            passed += 1
            print("PASS: storage-probe \(name)")
        } else {
            failed += 1
            print("FAIL: storage-probe \(name) \(detail)")
        }
    }

    /// The exit code `body` is refused with, and why; 0 when it is not.
    static func refusal(_ body: () throws -> Void) -> (code: Int32, why: String) {
        do {
            try body()
            return (code: 0, why: "")
        } catch let error as HelperError {
            return (code: error.code, why: error.message)
        } catch {
            return (code: -1, why: "\(error)")
        }
    }

    static func storage(_ given: [(TargetDiskOption, String)]) throws -> TargetStorage {
        var storage = TargetStorage()
        for (option, path) in given {
            try storage.add(option, path)
        }
        return storage
    }

    static func main() {
        options()
        order()
        files(URL(fileURLWithPath: CommandLine.arguments[1]))
        print("storage-probe: \(passed) passed, \(failed) failed")
        exit(failed == 0 ? 0 : 1)
    }

    static func options() {
        // The option, whether it is removable, whether it is read-only.
        let spelled: [(String, TargetDiskOption, Bool, Bool)] = [
            ("--data-disk", .data, false, false),
            ("--disc", .disc, true, true),
            ("--usb-disk", .stick, true, false),
            ("--usb-disk-ro", .readOnlyStick, true, true),
        ]
        for (name, option, removable, readOnly) in spelled {
            check("\(name) is its device",
                  TargetDiskOption(rawValue: name) == option
                  && option.removable == removable && option.readOnly == readOnly)
        }
        check("no other option is one of them",
              ["--disk", "--extra-disk", "--usb-disk-rw", "--disc=", "disc", ""]
                  .allSatisfy { TargetDiskOption(rawValue: $0) == nil })

        let empty = refusal { _ = try storage([(.data, "")]) }
        check("an empty value is a usage error",
              empty.code == 2 && empty.why.contains("--data-disk requires a non-empty value"),
              "\(empty)")
        let twice = refusal { _ = try storage([(.disc, "/a.iso"), (.data, "/b"), (.disc, "/c.iso")]) }
        check("a second disc is a usage error",
              twice.code == 2 && twice.why.contains("--disc may be given only once"), "\(twice)")
        let repeated = refusal {
            _ = try storage([
                (.data, "/a"), (.data, "/b"), (.stick, "/c"), (.stick, "/d"),
                (.readOnlyStick, "/e"), (.readOnlyStick, "/f"),
            ])
        }
        check("the other three may be repeated", repeated.code == 0, "\(repeated)")
    }

    static func order() {
        check("without the options there is nothing beside the main disk",
              TargetStorage().devices.isEmpty)
        let mixed = (try? storage([
            (.stick, "/s1"), (.disc, "/disc.iso"), (.data, "/d1"), (.readOnlyStick, "/s2"),
            (.data, "/d2"), (.stick, "/s3"),
        ])) ?? TargetStorage()
        check("the data disks, the disc, the sticks, each kind as it was given",
              mixed.devices.map(\.path) == ["/d1", "/d2", "/disc.iso", "/s1", "/s2", "/s3"],
              "\(mixed.devices.map(\.path))")
        check("a device keeps its option",
              mixed.devices.map(\.option)
                  == [.data, .data, .disc, .stick, .readOnlyStick, .stick],
              "\(mixed.devices.map(\.option.rawValue))")
        let relative = (try? storage([(.data, "a disk.img")])) ?? TargetStorage()
        let made = relative.devices.first?.path ?? ""
        check("a relative path is made absolute, spaces and all",
              made.hasPrefix("/") && made.hasSuffix("/a disk.img"), made)
    }

    static func files(_ root: URL) {
        let manager = FileManager.default
        func path(_ name: String) -> String { root.appendingPathComponent(name).path }
        func make(_ name: String, _ bytes: Int) -> String {
            manager.createFile(atPath: path(name), contents: Data(count: bytes))
            return path(name)
        }
        let mainDisk = make("main.img", 1024)
        let disc = make("disc.iso", 2048)
        let data = make("data.img", 512)
        let stick = make("stick.img", 4096)
        let empty = make("empty.img", 0)
        let odd = make("odd.img", 1000)
        try? manager.createDirectory(atPath: path("directory"), withIntermediateDirectories: false)
        try? manager.createSymbolicLink(atPath: path("link.iso"), withDestinationPath: disc)
        try? manager.createSymbolicLink(
            atPath: path("dangling.iso"), withDestinationPath: path("not-there")
        )
        try? manager.linkItem(atPath: data, toPath: path("data-again.img"))
        mkfifo(path("pipe"), 0o600)

        func answer(
            _ given: [(TargetDiskOption, String)], system: Int = 13
        ) -> (code: Int32, why: String) {
            refusal { try storage(given).check(mainDisk: mainDisk, system: system) }
        }

        let good = answer([(.disc, disc), (.data, data), (.stick, stick)])
        check("plain files of whole sectors are taken", good.code == 0, "\(good)")
        let none = answer([])
        check("no options, nothing to refuse", none.code == 0, "\(none)")
        let link = answer([(.disc, path("link.iso"))])
        check("a link to a plain file is taken", link.code == 0, "\(link)")

        let notPlain: [(String, String)] = [
            ("a file that is not there", path("missing.img")),
            ("a directory", path("directory")),
            ("a pipe", path("pipe")),
            ("a device", "/dev/null"),
            ("a link to nothing", path("dangling.iso")),
        ]
        for (label, file) in notPlain {
            let refused = answer([(.data, data), (.readOnlyStick, file)])
            check("\(label) is refused as a path (exit 3)",
                  refused.code == 3
                  && refused.why == "--usb-disk-ro is not a regular file: \(absolutePath(file))",
                  "\(refused)")
        }
        for (file, bytes) in [(empty, "0 bytes"), (odd, "1000 bytes")] {
            let refused = answer([(.data, file)])
            check("a length of \(bytes) is refused (exit 3)",
                  refused.code == 3 && refused.why.contains(bytes)
                  && refused.why.contains("positive multiple of 512"),
                  "\(refused)")
        }

        let twins: [(String, [(TargetDiskOption, String)], String)] = [
            ("one file under one name", [(.data, data), (.stick, data)], "--data-disk"),
            ("the same option twice", [(.data, data), (.data, data)], "--data-disk"),
            ("a link and what it leads to", [(.disc, disc), (.readOnlyStick, path("link.iso"))],
             "--disc"),
            ("two names of one file", [(.data, data), (.stick, path("data-again.img"))],
             "--data-disk"),
            ("the main disk's file", [(.stick, mainDisk)], "--disk"),
        ]
        for (label, given, first) in twins {
            let refused = answer(given)
            check("\(label) is a usage error (exit 2)",
                  refused.code == 2 && refused.why.contains("is given already, as \(first):"),
                  "\(refused)")
        }

        let old = "this system version has no removable storage device"
        let removables: [(TargetDiskOption, String)] = [
            (.disc, disc), (.stick, stick), (.readOnlyStick, stick),
        ]
        for (option, file) in removables {
            let refused = answer([(option, file)], system: 12)
            check("macOS 12 has no device for \(option.rawValue) (exit 4)",
                  refused.code == 4 && refused.why == old, "\(refused)")
        }
        let plain = answer([(.data, data)], system: 12)
        check("a data disk asks for no removable storage", plain.code == 0, "\(plain)")
        let present = refusal { try storage([(.disc, disc)]).check(mainDisk: mainDisk) }
        check("this system has it", present.code == 0, "\(present)")
    }
}
