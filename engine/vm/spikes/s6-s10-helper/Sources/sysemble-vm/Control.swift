// Spike S6/S10: parent-death detection and the stdin control channel.
//
// The parent process starts the helper with the *read* end of a pipe as the
// helper's stdin and keeps the write end open. Commands are one JSON object per
// line:
//
//   {"cmd":"pause"}   {"cmd":"resume"}   {"cmd":"stop"}   {"cmd":"status"}
//
// The helper answers every command with one JSON line on stdout (including the
// elapsed time). When the parent exits or is killed, the write end closes and
// this reader sees EOF, which the serve loop treats as "tear the guest down":
// requestStop, wait at most --shutdown-timeout seconds, force stop, exit.
//
// Reading happens on a dedicated thread so the main run loop never blocks on
// the pipe; the main loop drains complete lines and never polls the parent pid.

import Darwin
import Foundation

/// One line-oriented event source over file descriptor 0.
final class ControlChannel {
    private let lock = NSLock()
    private var lines: [String] = []
    private var eof = false
    private var started = false

    /// Begin reading stdin. Safe to call once; later calls do nothing.
    func start() {
        lock.lock()
        let already = started
        started = true
        lock.unlock()
        guard !already else { return }

        let thread = Thread { [weak self] in self?.readLoop() }
        thread.name = "sysemble-spike-control"
        thread.stackSize = 256 * 1024
        thread.start()
    }

    /// Next complete command line, or nil when no line is pending.
    func takeLine() -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard !lines.isEmpty else { return nil }
        return lines.removeFirst()
    }

    /// True once the write end of the pipe has closed (parent gone).
    var sawEOF: Bool {
        lock.lock()
        defer { lock.unlock() }
        return eof
    }

    private func readLoop() {
        var pending: [UInt8] = []
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            let count = read(0, &buffer, buffer.count)
            if count > 0 {
                pending.append(contentsOf: buffer[0..<count])
                while let newline = pending.firstIndex(of: 0x0A) {
                    let bytes = pending[0..<newline]
                    pending.removeFirst(newline + 1)
                    let line = String(decoding: bytes, as: UTF8.self)
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if !line.isEmpty {
                        push(line)
                    }
                }
            } else if count == 0 {
                // EOF: no writer is left. Anything still buffered without a
                // trailing newline is not a complete command; drop it.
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

    private func push(_ line: String) {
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
