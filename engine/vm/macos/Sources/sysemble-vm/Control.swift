// The stdin control channel (`serve --control-stdin`, contract K5).
//
// The parent process starts the helper with the read end of a pipe as stdin and
// keeps the write end open. The parent writes one JSON object per line:
//
//   {"cmd":"pause"}   {"cmd":"resume"}   {"cmd":"stop"}   {"cmd":"status"}
//   {"cmd":"frame","path":"<a file in the state directory>","known":"<seed>"}
//   {"cmd":"window","id":1,"action":"open","title":"work","lang":"zh","cause":"app"}
//   {"cmd":"save","path":"<state directory>/suspending/<a new file>"}
//
// `save` (design 0028 §5) pauses the machine, writes its memory to the file and
// leaves it paused, for `stop` (which then cuts the power) or `resume`.
// `frame` (design 0024 §3) is for a workspace started with `--display`: the
// picture of its display is written to `path` as a PNG, unless `known` still
// names the picture, in which case the answer says `"unchanged":true` and
// nothing is written. `known` may be left out.
//
// The helper answers every complete line with one JSON object per line on
// stdout. When the parent exits (or is killed) the write end closes; the helper
// sees EOF and tears the guest down: resume if paused, request a graceful guest
// shutdown, wait at most --shutdown-timeout seconds, force stop, write
// state.json, exit 0.
//
// Reading happens on a dedicated thread so the main run loop never blocks on the
// pipe. The main loop drains complete lines and never polls the parent pid. A
// line is only a command once its terminating newline arrives; whatever a
// closing pipe leaves without a newline is dropped (it is not a complete
// command, and acting on a truncated line would be worse than ignoring it).

import Darwin
import Foundation

/// One parsed command line. `name` is echoed in the reply; `action` is nil for
/// a malformed or unknown command, with `error` explaining why.
struct ControlCommand {
    enum Action {
        case pause
        case resume
        case stop
        case status
        case frame(path: String, known: String?)
        case save(path: String)
        case window(WindowCommand)
        case testWindow([String: Any])
    }

    let action: Action?
    let name: String
    let error: String?
    var windowID: Int? = nil

    static func parse(_ line: String) -> ControlCommand {
        guard let data = line.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return ControlCommand(
                action: nil,
                name: "",
                error: "malformed command line: expected one JSON object"
            )
        }
        guard let name = object["cmd"] as? String else {
            return ControlCommand(
                action: nil,
                name: "",
                error: "malformed command line: missing string field \"cmd\""
            )
        }
        let action: Action?
        switch name {
        case "pause": action = .pause
        case "resume": action = .resume
        case "stop": action = .stop
        case "status": action = .status
        case "frame":
            guard let path = object["path"] as? String, !path.isEmpty else {
                return ControlCommand(
                    action: nil,
                    name: name,
                    error: "frame needs a string field \"path\""
                )
            }
            action = .frame(path: path, known: object["known"] as? String)
        case "save":
            guard let path = object["path"] as? String, !path.isEmpty else {
                return ControlCommand(
                    action: nil,
                    name: name,
                    error: "save needs a string field \"path\""
                )
            }
            action = .save(path: path)
        case "test-window":
            if ProcessInfo.processInfo.environment["SYSEMBLE_VM_TEST_WINDOW_ACTIONS"] == "1" {
                return ControlCommand(
                    action: .testWindow(object), name: name, error: nil
                )
            }
            action = nil
        case "window":
            let windowID = object["id"] as? Int
            switch WindowCommand.parse(object) {
            case .success(let command):
                return ControlCommand(
                    action: .window(command), name: name, error: nil,
                    windowID: command.id
                )
            case .failure(let message):
                return ControlCommand(
                    action: nil, name: name, error: message, windowID: windowID
                )
            }
        default: action = nil
        }
        if action == nil {
            return ControlCommand(
                action: nil,
                name: name,
                error: "unknown command: \(name)"
            )
        }
        return ControlCommand(action: action, name: name, error: nil)
    }
}

/// A line-oriented source over a file descriptor, normally stdin.
final class ControlChannel {
    private let fd: Int32
    private let lock = NSLock()
    private var lines: [String] = []
    private var eof = false
    private var started = false

    init(fd: Int32 = STDIN_FILENO) {
        self.fd = fd
    }

    /// Begin reading. Safe to call more than once; later calls do nothing.
    func start() {
        lock.lock()
        let alreadyStarted = started
        started = true
        lock.unlock()
        guard !alreadyStarted else { return }

        let thread = Thread { [weak self] in self?.readLoop() }
        thread.name = "sysemble-control"
        thread.stackSize = 256 * 1024
        thread.start()
    }

    /// Next complete command line, or nil when none is pending.
    func takeLine() -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard !lines.isEmpty else { return nil }
        return lines.removeFirst()
    }

    /// True once the write end of the pipe has closed (the parent is gone).
    var sawEOF: Bool {
        lock.lock()
        defer { lock.unlock() }
        return eof
    }

    private func readLoop() {
        var pending: [UInt8] = []
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            let count = read(fd, &buffer, buffer.count)
            if count > 0 {
                pending.append(contentsOf: buffer[0..<count])
                while let newline = pending.firstIndex(of: 0x0A) {
                    let bytes = pending[0..<newline]
                    pending.removeFirst(newline + 1)
                    let line = String(decoding: bytes, as: UTF8.self)
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if !line.isEmpty {
                        append(line)
                    }
                }
            } else if count == 0 {
                markEOF()
                return
            } else if errno == EINTR {
                continue
            } else {
                markEOF()
                return
            }
        }
    }

    private func append(_ line: String) {
        lock.lock()
        lines.append(line)
        lock.unlock()
    }

    private func markEOF() {
        lock.lock()
        eof = true
        lock.unlock()
    }
}
