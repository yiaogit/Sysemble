// Paths the parent names for the helper to write to (the `frame` command).
//
// Foundation only, so that tests/statepath_probe.swift can be compiled with
// this file alone (tests/vm_test.sh, no VM).

import Foundation

/// Whether `path` names a file directly inside `directory`, with nothing in
/// it that leads elsewhere: an absolute path with no `..` and no `.` part,
/// whose directory is `directory` itself once links are followed on both
/// sides, and whose last part is a regular file or does not exist yet. A
/// link in the last place is refused whatever it points to. A doubled slash
/// is read as one, as the system reads it (a temporary directory's name
/// often ends in one).
func isFile(_ path: String, directlyIn directory: URL) -> Bool {
    guard path.hasPrefix("/"), !path.hasSuffix("/") else {
        return false
    }
    let parts = path.split(separator: "/").map(String.init)
    guard !parts.isEmpty, !parts.contains(".."), !parts.contains(".") else {
        return false
    }
    let plain = "/" + parts.joined(separator: "/")
    let parent = URL(fileURLWithPath: plain).deletingLastPathComponent()
        .resolvingSymlinksInPath().standardizedFileURL
    let wanted = directory.resolvingSymlinksInPath().standardizedFileURL
    guard parent.path == wanted.path else {
        return false
    }
    var info = stat()
    if lstat(plain, &info) == 0 {
        return (info.st_mode & S_IFMT) == S_IFREG
    }
    return errno == ENOENT
}

/// Make `path` anew with `data` in it. Fails when something has that name
/// already, and never writes through a link.
func writeNewFile(_ path: String, _ data: Data) throws {
    let descriptor = open(path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard descriptor >= 0 else {
        throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno), userInfo: [
            NSLocalizedDescriptionKey: "cannot create \(path): \(String(cString: strerror(errno)))",
        ])
    }
    let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
    try handle.write(contentsOf: data)
    try handle.close()
}
