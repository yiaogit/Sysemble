#!/usr/bin/env python3
"""Simulate the on-disk effects of one boot/shutdown cycle (no daemon started)."""
import os, random, struct, sys, time

root = sys.argv[1]
rng = random.Random(20261201)

def p(rel):
    return os.path.join(root, rel.lstrip("/"))

def write(rel, data, mode=0o644):
    path = p(rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if os.path.lexists(path):
        os.unlink(path)
    with open(path, "wb") as f:
        f.write(data)
    os.chmod(path, mode)

def append(rel, data, mode=0o640):
    path = p(rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "ab") as f:
        f.write(data)
    os.chmod(path, mode)

stamp = time.strftime("%Y-%m-%dT%H:%M:%S+0000", time.gmtime())

# logs
for name in ("syslog", "auth.log", "kern.log", "daemon.log", "messages"):
    append("/var/log/" + name,
           (f"{stamp} host systemd[1]: Started {name} test message\n" * 40).encode())
append("/var/log/dpkg.log", (f"{stamp} status installed base-files:arm64 13.8\n").encode())
append("/var/log/alternatives.log", (f"{stamp} update-alternatives: test\n").encode())
write("/var/log/btmp", bytes(rng.getrandbits(8) for _ in range(4096)), 0o600)
write("/var/log/wtmp", bytes(rng.getrandbits(8) for _ in range(4096)), 0o664)
write("/var/log/lastlog", bytes(292 * 1024), 0o664)

# journal
write("/var/log/journal/0123456789abcdef/system.journal",
      b"\x00" * 16 + bytes(rng.getrandbits(8) for _ in range(65536)), 0o640)

# runtime dirs and temp files
os.makedirs(p("/run/systemd/system"), exist_ok=True)
os.makedirs(p("/run/systemd/sessions"), exist_ok=True)
write("/run/utmp", bytes(rng.getrandbits(8) for _ in range(4096)), 0o664)
write("/run/systemd/random-seed", bytes(rng.getrandbits(8) for _ in range(32)), 0o600)
write("/run/systemd/clock", struct.pack("<Q", int(time.time() * 1000000)), 0o600)
write("/run/systemd/notify", b"")
write("/tmp/.X11-unix/.keep", b"")
write("/tmp/systemd-private-abc-systemd-logind.service-xyz/tmp/foo", b"tmp noise\n")
write("/var/tmp/systemd-private-abc/tmp/bar", b"var tmp noise\n")

# system identity / seed
write("/var/lib/systemd/random-seed", bytes(rng.getrandbits(8) for _ in range(32)), 0o600)
write("/var/lib/systemd/clock", struct.pack("<Q", int(time.time() * 1000000)), 0o600)
os.makedirs(p("/var/lib/systemd/timers"), exist_ok=True)
open(p("/var/lib/systemd/timers/stamp-e2scrub_all.timer"), "wb").close()
write("/etc/machine-id", ("%032x\n" % rng.getrandbits(128)).encode(), 0o444)
write("/etc/resolv.conf", b"nameserver 192.0.2.53\nsearch lan\n", 0o644)
write("/root/.bash_history", b"ls -la\ncat /etc/os-release\nexit\n", 0o600)
write("/var/log/journal/0123456789abcdef/system.journal~", b"rotated\n", 0o640)

print("boot noise written")
