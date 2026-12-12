// Static probe for StatePath.swift (compiled by tests/vm_test.sh, no VM).
//
// usage: statepath-probe <an empty directory>
//
// Builds a small tree under the directory and prints one `<label>:<yes|no>`
// line per path asked about, then `<label>:<what happened>` for the writes.

import Foundation

@main
struct StatePathProbe {
    static func main() {
        let root = URL(fileURLWithPath: CommandLine.arguments[1])
        let manager = FileManager.default
        let state = root.appendingPathComponent("state")
        let other = root.appendingPathComponent("other")
        let sibling = root.appendingPathComponent("state-x")
        for directory in [state, other, sibling, state.appendingPathComponent("control")] {
            try? manager.createDirectory(at: directory, withIntermediateDirectories: true)
        }
        manager.createFile(atPath: state.appendingPathComponent("there.png").path, contents: Data("old".utf8))
        manager.createFile(atPath: other.appendingPathComponent("victim").path, contents: Data("keep".utf8))
        // A link to a file elsewhere, a link to nothing, a link to the
        // directory itself, and a link inside it to another directory.
        try? manager.createSymbolicLink(
            atPath: state.appendingPathComponent("link.png").path,
            withDestinationPath: other.appendingPathComponent("victim").path
        )
        try? manager.createSymbolicLink(
            atPath: state.appendingPathComponent("dangling.png").path,
            withDestinationPath: other.appendingPathComponent("not-there").path
        )
        try? manager.createSymbolicLink(
            atPath: root.appendingPathComponent("state-link").path,
            withDestinationPath: state.path
        )
        try? manager.createSymbolicLink(
            atPath: state.appendingPathComponent("away").path,
            withDestinationPath: other.path
        )

        let base = state.path
        let asked: [(String, String)] = [
            ("new-file", base + "/frame.png"),
            ("existing-file", base + "/there.png"),
            ("through-a-link-to-the-directory", root.path + "/state-link/frame.png"),
            ("link-to-a-file-elsewhere", base + "/link.png"),
            ("link-to-nothing", base + "/dangling.png"),
            ("a-directory", base + "/control"),
            ("in-a-subdirectory", base + "/control/frame.png"),
            ("through-a-link-out", base + "/away/frame.png"),
            ("climbing-out", base + "/../other/frame.png"),
            ("climbing-and-back", base + "/../state/frame.png"),
            ("sibling-with-the-same-start", base + "-x/frame.png"),
            ("the-directory-itself", base),
            ("trailing-slash", base + "/frame.png/"),
            ("doubled-slash", base + "//frame.png"),
            ("doubled-slash-into-a-subdirectory", base + "//control//frame.png"),
            ("dot-part", base + "/./frame.png"),
            ("relative", "state/frame.png"),
            ("empty", ""),
            ("elsewhere", other.path + "/frame.png"),
        ]
        for (label, path) in asked {
            print("\(label):\(isFile(path, directlyIn: state) ? "yes" : "no")")
        }

        // A new file is made; a name that is taken, or a link, is not
        // written to, and what the link points at stays as it was.
        func attempt(_ label: String, _ path: String) {
            do {
                try writeNewFile(path, Data("new".utf8))
                print("\(label):written")
            } catch {
                print("\(label):refused")
            }
        }
        attempt("write-new", base + "/fresh.tmp")
        attempt("write-taken", base + "/there.png")
        attempt("write-through-a-link", base + "/link.png")
        attempt("write-through-a-dangling-link", base + "/dangling.png")
        let victim = (try? String(contentsOf: other.appendingPathComponent("victim"), encoding: .utf8)) ?? "?"
        let made = manager.fileExists(atPath: other.appendingPathComponent("not-there").path)
        print("victim:\(victim)")
        print("made-elsewhere:\(made ? "yes" : "no")")
    }
}
