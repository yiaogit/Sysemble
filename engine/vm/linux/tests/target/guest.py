"""Runs in the machine under test: one JSON line on the serial port for every
input event, for what is typed on console 8, and for what comes in by the
serial port."""
import fcntl
import glob
import json
import os
import re
import select
import struct
import subprocess
import tty

port = os.open("/dev/hvc0", os.O_RDWR | os.O_NOCTTY)
tty.setraw(port)


def say(**what):
    data = ("@TARGET " + json.dumps(what) + "\n").encode()
    while data:
        data = data[os.write(port, data):]


def read(path):
    try:
        with open(path, encoding="utf-8") as handle:
            return handle.read().strip()
    except OSError as error:
        return str(error)


def disks():
    """Every disk but the main one: its size, whether it can be written to,
    where it is on USB, how it begins, and what comes of writing to it."""
    subprocess.run(["udevadm", "settle"], check=False)
    found = {}
    for path in sorted(glob.glob("/sys/block/[vs]*")):
        name = os.path.basename(path)
        usb = re.search(r"/usb\d+/(?:[^/]+/)*?\d+-([\d.]+):", os.path.realpath(path))
        one = {"bytes": int(read(path + "/size")) * 512, "ro": read(path + "/ro") == "1", "usb": usb and usb.group(1)}
        if name != "vda":
            try:
                with open("/dev/" + name, "rb") as handle:
                    one["begins"] = handle.read(8).decode("latin-1")
                with open("/dev/" + name, "r+b", buffering=0) as handle:
                    handle.write(b"WRITTEN!".ljust(4096, b"\0"))
                    os.fsync(handle.fileno())
                one["wrote"] = True
            except OSError as error:
                one["wrote"] = error.strerror
        found[name] = one
    return found


console = os.open("/dev/tty8", os.O_RDWR | os.O_NOCTTY)
fcntl.ioctl(console, 0x5606, 8)  # VT_ACTIVATE
fcntl.ioctl(console, 0x5607, 8)  # VT_WAITACTIVE
tty.setraw(console)
os.write(console, b"\x1b[2J\x1b[H\x1b[?25l")
devices = {}
for path in sorted(glob.glob("/dev/input/event*")):
    name = read("/sys/class/input/%s/device/name" % os.path.basename(path))
    devices[os.open(path, os.O_RDONLY | os.O_NONBLOCK)] = name
say(ready=True, efi=os.path.isdir("/sys/firmware/efi"), screen=read("/sys/class/graphics/fb0/virtual_size"),
    uuid=read("/sys/class/dmi/id/product_uuid"), devices=sorted(devices.values()),
    cards=[read(path) for path in glob.glob("/sys/class/net/e*/address")], started=read("/proc/cmdline"))
line = b""
while True:
    for fd in select.select([console, port, *devices], [], [])[0]:
        data = os.read(fd, 24 * 64)
        if fd == port:
            line += data
            say(serial=data.decode("latin-1"))
            if line.endswith(b"disks\n"):
                say(disks=disks())
            if line.endswith(b"poweroff\n"):
                subprocess.run(["systemctl", "poweroff"], check=False)
            if line.endswith(b"reboot\n"):
                subprocess.run(["systemctl", "reboot"], check=False)
        elif fd == console:
            say(typed=data.decode("latin-1"))
        else:
            events = [struct.unpack("qqHHi", data[at:at + 24])[2:] for at in range(0, len(data), 24)]
            events = [event for event in events if event[0] in (1, 2, 3)]
            if events:
                say(device=devices[fd], events=events)
