#!/usr/bin/env python3
"""Inside a peer target (the MP segment, R504): print what the pointer device
reports, one event per line, for a number of seconds.

    mp-events <seconds>

Finds the input device that reports absolute X and Y, prints its ranges
(`MP-EV-READY <device> <xmin> <xmax> <ymin> <ymax>`), then every event as
`E <type> <code> <value>`, and `MP-EV-END` at the end."""
import fcntl
import glob
import os
import select
import struct
import sys
import time

EV_ABS = 3
ABS_X, ABS_Y = 0, 1


def eviocgbit(kind, length):
    # _IOC(_IOC_READ, 'E', 0x20 + kind, length)
    return (2 << 30) | (length << 16) | (ord("E") << 8) | (0x20 + kind)


def eviocgabs(axis):
    # _IOC(_IOC_READ, 'E', 0x40 + axis, sizeof(struct input_absinfo) = 24)
    return (2 << 30) | (24 << 16) | (ord("E") << 8) | (0x40 + axis)


def absolute(path):
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    except OSError:
        return None
    try:
        bits = bytearray(8)
        fcntl.ioctl(fd, eviocgbit(EV_ABS, len(bits)), bits)
        if not (bits[0] & 1 and bits[0] & 2):
            os.close(fd)
            return None
        ranges = []
        for axis in (ABS_X, ABS_Y):
            info = bytearray(24)
            fcntl.ioctl(fd, eviocgabs(axis), info)
            _value, low, high = struct.unpack_from("<iii", info)
            ranges += [low, high]
        return fd, ranges
    except OSError:
        os.close(fd)
        return None


def main():
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 20
    found = None
    for path in sorted(glob.glob("/dev/input/event*")):
        found = absolute(path)
        if found:
            name = path
            break
    if not found:
        print("MP-EV-NONE no device reports absolute X and Y", flush=True)
        print("MP-EV-END", flush=True)
        return 1
    fd, ranges = found
    # The others too: a wheel may come from another node of the same device.
    others = []
    for path in sorted(glob.glob("/dev/input/event*")):
        if path == name:
            continue
        try:
            others.append(os.open(path, os.O_RDONLY | os.O_NONBLOCK))
        except OSError:
            pass
    print("MP-EV-READY %s %d %d %d %d" % (name, *ranges), flush=True)
    end = time.time() + seconds
    descriptors = [fd] + others
    while time.time() < end:
        ready, _, _ = select.select(descriptors, [], [], 0.2)
        for each in ready:
            try:
                data = os.read(each, 24 * 64)
            except BlockingIOError:
                continue
            for offset in range(0, len(data) - 23, 24):
                _sec, _usec, kind, code, value = struct.unpack_from("<qqHHi", data, offset)
                print("E %d %d %d" % (kind, code, value), flush=True)
    print("MP-EV-END", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
