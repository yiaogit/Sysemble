#!/usr/bin/env python3
"""S33-M: one sample of the resident size and the physical footprint of the
processes that matter (our helpers, the runtime, the spike, the framework's
virtual machine processes), read through libproc, without ps or top (which a
sandbox may not let us run). macOS only. Prints

  P <pid> <resident KiB> <footprint KiB> <command line>

one line per process it could read, and "E <n>" with the number of matching
processes it could not read. It only reads; it never signals anything.
"""
import ctypes, struct, sys

WANT = ("sysemble-vm", "s33n", "sysemble-testhost", "Virtualization.VirtualMachine", "qemu-system")
libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
libc.proc_listallpids.argtypes = [ctypes.c_void_p, ctypes.c_int]
libc.proc_listallpids.restype = ctypes.c_int
libc.proc_pidpath.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32]
libc.proc_pidpath.restype = ctypes.c_int
libc.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int]
libc.proc_pidinfo.restype = ctypes.c_int
libc.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
libc.proc_pid_rusage.restype = ctypes.c_int
libc.sysctl.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_uint, ctypes.c_void_p,
                        ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p, ctypes.c_size_t]
libc.sysctl.restype = ctypes.c_int

# Sizes and offsets from the system headers (checked on macOS 26.6 with a
# compiled program: sizeof(struct proc_taskinfo) = 96, pti_resident_size at
# 8; ri_phys_footprint of struct rusage_info_v2 at 72).
PROC_PIDTASKINFO = 4
TASKINFO_SIZE = 96          # struct proc_taskinfo; resident size is the second uint64
RUSAGE_INFO_V2 = 2          # struct rusage_info_v2; phys_footprint at byte 72
KERN_PROCARGS2 = 49


def pids():
    n = libc.proc_listallpids(None, 0)
    buf = (ctypes.c_int * (n + 256))()
    n = libc.proc_listallpids(buf, ctypes.sizeof(buf))
    return [buf[i] for i in range(max(n, 0)) if buf[i] > 0]


def path_of(pid):
    buf = ctypes.create_string_buffer(4096)
    n = libc.proc_pidpath(pid, buf, 4096)
    return buf.raw[:n].decode("utf-8", "replace") if n > 0 else ""


def args_of(pid):
    mib = (ctypes.c_int * 3)(1, KERN_PROCARGS2, pid)
    size = ctypes.c_size_t(262144)
    buf = ctypes.create_string_buffer(size.value)
    if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, 0) != 0:
        return None
    raw = buf.raw[:size.value]
    if len(raw) < 4:
        return None
    argc = struct.unpack_from("i", raw, 0)[0]
    rest = raw[4:]
    end = rest.find(b"\0")
    rest = rest[end:].lstrip(b"\0")
    parts = rest.split(b"\0")[:argc]
    return " ".join(p.decode("utf-8", "replace") for p in parts)


def sizes(pid):
    ti = ctypes.create_string_buffer(TASKINFO_SIZE)
    rss = None
    if libc.proc_pidinfo(pid, PROC_PIDTASKINFO, 0, ti, TASKINFO_SIZE) == TASKINFO_SIZE:
        rss = struct.unpack_from("QQ", ti.raw, 0)[1] // 1024
    ru = ctypes.create_string_buffer(512)
    fp = None
    if libc.proc_pid_rusage(pid, RUSAGE_INFO_V2, ru) == 0:
        fp = struct.unpack_from("Q", ru.raw, 72)[0] // 1024
    return rss, fp


def main():
    bad = 0
    for pid in pids():
        p = path_of(pid)
        if not p or not any(w in p for w in WANT):
            continue
        rss, fp = sizes(pid)
        cmd = args_of(pid) or p
        if rss is None and fp is None:
            bad += 1
            continue
        print("P %d %d %d %s" % (pid, rss or 0, fp or 0, cmd[:300].replace("\n", " ")))
    print("E %d" % bad)


if __name__ == "__main__":
    main()
