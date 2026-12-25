"""In the guest: every input event and every character typed on tty8, one JSON
line each on hvc1, with what the screen is."""
import fcntl, glob, json, os, select, struct, subprocess, termios, threading, time, tty

out = open("/dev/hvc1", "w", buffering=1)
lock = threading.Lock()
def say(**what):
    with lock:
        out.write("@LX15 " + json.dumps(what) + "\r\n"); out.flush()
def read(path):
    try: return open(path).read().strip()
    except OSError as e: return str(e)

t = os.open("/dev/tty8", os.O_RDWR | os.O_NOCTTY)
fcntl.ioctl(t, 0x5606, 8)  # VT_ACTIVATE
fcntl.ioctl(t, 0x5607, 8)  # VT_WAITACTIVE
tty.setraw(t)
os.write(t, b"\x1b[2J\x1b[H\x1b[?25lLX15 READY\r\n")
say(ready=time.monotonic(), fb=read("/sys/class/graphics/fb0/virtual_size"), fbname=read("/sys/class/graphics/fb0/name"),
    drm=[(p.split("/")[-2], read(p)) for p in glob.glob("/sys/class/drm/*/status")],
    efi=os.path.isdir("/sys/firmware/efi"), modules=[m for m in ("bochs", "usbhid", "simpledrm") if os.path.isdir("/sys/module/" + m)],
    dmi=read("/sys/class/dmi/id/product_uuid"), machine=read("/etc/machine-id"))
devices = {}
for path in sorted(glob.glob("/dev/input/event*")):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    name = read("/sys/class/input/" + os.path.basename(path) + "/device/name")
    devices[fd] = name
    ranges = {}
    for axis in (0, 1):
        try: ranges[axis] = struct.unpack("6i", fcntl.ioctl(fd, 0x80184540 + axis, bytes(24)))[1:3]
        except OSError: pass
    say(device=name, path=path, abs=ranges)
say(listening=True)
line = b""
while True:
    for fd in select.select([t, *devices], [], [])[0]:
        data = os.read(fd, 24 * 64)
        if fd == t:
            say(typed=data.decode("latin-1"))
            line = (line + data)[-64:]
            if line.endswith(b"poweroff\r"): say(bye=True); subprocess.run(["systemctl", "poweroff"])
            if line.endswith(b"reboot\r"): say(again=True); subprocess.run(["systemctl", "reboot"])
            continue
        events = []
        for i in range(0, len(data), 24):
            _, _, kind, code, value = struct.unpack("qqHHi", data[i:i + 24])
            if kind in (1, 2, 3): events.append([kind, code, value])
        if events: say(from_=devices[fd], ev=events)
