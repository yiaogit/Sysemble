#!/usr/bin/env python3
"""Read-only helpers for the S11 spike.

Subcommands:
  rss PID            resident set size in bytes (proc_pidinfo, no ps(1))
  alive PID          exit 0 if the pid exists
  front              ASN of the frontmost application (lsappinfo, read-only)
  front-name         display name of the frontmost application
  appinfo [BUNDLE]   lsappinfo info for the spike app (application type etc.)
  find [BUNDLE]      ASN of the spike app, if LaunchServices knows it
"""
import ctypes
import ctypes.util
import os
import subprocess
import sys

BUNDLE = "tech.sysemble.spike.s11"
PROC_PIDTASKINFO = 4


class ProcTaskInfo(ctypes.Structure):
    _fields_ = [
        ("pti_virtual_size", ctypes.c_uint64),
        ("pti_resident_size", ctypes.c_uint64),
        ("pti_total_user", ctypes.c_uint64),
        ("pti_total_system", ctypes.c_uint64),
        ("pti_threads_user", ctypes.c_uint64),
        ("pti_threads_system", ctypes.c_uint64),
        ("pti_policy", ctypes.c_int32),
        ("pti_faults", ctypes.c_int32),
        ("pti_pageins", ctypes.c_int32),
        ("pti_cow_faults", ctypes.c_int32),
        ("pti_messages_sent", ctypes.c_int32),
        ("pti_messages_received", ctypes.c_int32),
        ("pti_syscalls_mach", ctypes.c_int32),
        ("pti_syscalls_unix", ctypes.c_int32),
        ("pti_csw", ctypes.c_int32),
        ("pti_threadnum", ctypes.c_int32),
        ("pti_numrunning", ctypes.c_int32),
        ("pti_priority", ctypes.c_int32),
    ]


def rss(pid: int) -> int:
    libc = ctypes.CDLL(ctypes.util.find_library("c"), use_errno=True)
    info = ProcTaskInfo()
    got = libc.proc_pidinfo(pid, PROC_PIDTASKINFO, 0, ctypes.byref(info), ctypes.sizeof(info))
    if got != ctypes.sizeof(info):
        raise SystemExit(f"proc_pidinfo({pid}) failed: errno={ctypes.get_errno()}")
    return info.pti_resident_size


def run(*argv: str) -> str:
    return subprocess.run(argv, capture_output=True, text=True).stdout.strip()


def asn(bundle: str) -> str:
    return run("lsappinfo", "find", f"bundleID={bundle}")


def main() -> None:
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "rss":
        print(rss(int(sys.argv[2])))
    elif cmd == "alive":
        pid = int(sys.argv[2])
        try:
            os.kill(pid, 0)
        except OSError:
            sys.exit(1)
        print("alive")
    elif cmd == "front":
        print(run("lsappinfo", "front"))
    elif cmd == "front-name":
        front = run("lsappinfo", "front")
        if not front:
            print("(none)")
        else:
            print(run("lsappinfo", "info", "-only", "name", front).strip())
    elif cmd == "appinfo":
        bundle = sys.argv[2] if len(sys.argv) > 2 else BUNDLE
        entry = asn(bundle)
        if not entry:
            print("(not registered)")
            sys.exit(1)
        print(entry)
        print(run("lsappinfo", "info", "-only", "name,pid,ApplicationType,LSDisplayName", entry))
    elif cmd == "find":
        bundle = sys.argv[2] if len(sys.argv) > 2 else BUNDLE
        entry = asn(bundle)
        if not entry:
            sys.exit(1)
        print(entry)
    else:
        print(__doc__)
        sys.exit(2)


if __name__ == "__main__":
    main()
