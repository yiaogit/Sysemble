#!/usr/bin/env python3
"""Does a systemd transient timer thaw a frozen root filesystem?

Freeze with FIFREEZE, leave the thaw to `systemd-run --on-active=4 .../thaw.py`,
wait 8 s, then ask: is the filesystem frozen or thawed? The verdict is written
to /run/sysemble/a2-probe, which is virtiofs shared memory and therefore not
covered by the root filesystem freeze.
"""
import fcntl
import os
import sys
import time

FIFREEZE = 0xC0045877
FITHAW = 0xC0045878
RESULT = "/run/sysemble/a2-probe"
marker = sys.argv[1] if len(sys.argv) > 1 else "A2"


def report(text):
    with open(RESULT, "w") as handle:
        handle.write(text + "\n")


os.sync()
fd = os.open("/", os.O_RDONLY)
fcntl.ioctl(fd, FIFREEZE, 0)
print("%s-FROZEN" % marker, flush=True)
time.sleep(8)
verdict = ""
try:
    fcntl.ioctl(fd, FITHAW, 0)
    verdict = "still-frozen: the timer did not thaw it (this process thawed it)"
except OSError as error:
    verdict = "already-thawed: FITHAW failed with errno %d" % error.errno
try:
    with open("/var/tmp/spike/a2-write-probe", "a") as handle:
        handle.write("x\n")
    verdict += " / ext4-write-ok"
except OSError as error:
    verdict += " / ext4-write-failed: %s" % error
report(verdict)
print("%s-DONE %s" % (marker, verdict), flush=True)
