#!/usr/bin/env python3
"""LX19: the screen of a workspace with a desktop, and the App's client on it.

A workspace is started by the real helper. QEMU is started through a wrapper
that adds what the design would add: a card, a tablet, a remote display that
listens nowhere, and a second monitor for this script. The App's own client
(`poke` and `display_probe`, built from apps/desktop/src-tauri/src/host) gets
its connection the way the design has it: this script takes it on a socket
file, reads the token, and hands the connection to QEMU.

  SYSEMBLE_VM_HELPER, SYSEMBLE_VM_IMAGE_DIR: as for control_test.py
  LX19_TESTS: the directory of control_test.py
  LX19_BIN: where poke and display-probe are
  LX19_VNC: QEMU's -vnc option (default: none, which listens nowhere)
  run.py OUT_DIR
"""

import array
import hashlib
import json
import os
import shlex
import socket
import statistics
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.environ["LX19_TESTS"])
sys.dont_write_bytecode = True
import control_test as base  # noqa: E402

OUT = os.path.abspath(sys.argv[1])
BIN = os.environ["LX19_BIN"]
SIZE = (1280, 800)
RESULT = {}


def note(name, value):
    RESULT[name] = value
    print("%s: %s" % (name, json.dumps(value, ensure_ascii=False)), flush=True)
    with open(os.path.join(OUT, "result.json"), "w", encoding="utf-8") as handle:
        json.dump(RESULT, handle, ensure_ascii=False, indent=1)


class Monitor:
    """A QMP connection of this script's own, which can pass a descriptor."""

    def __init__(self, path):
        deadline = time.time() + 20
        while True:
            self.socket = socket.socket(socket.AF_UNIX)
            try:
                self.socket.connect(path)
                break
            except OSError:
                if time.time() > deadline:
                    raise
                time.sleep(0.05)
        self.lines = self.socket.makefile("r", encoding="utf-8")
        self.lines.readline()
        self.lock = threading.Lock()
        self.call("qmp_capabilities")

    def call(self, command, fd=None, **arguments):
        with self.lock:
            line = (json.dumps({"execute": command, "arguments": arguments}) + "\n").encode()
            passed = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))] if fd is not None else []
            self.socket.sendmsg([line], passed)
            while True:
                answer = json.loads(self.lines.readline())
                if "return" in answer or "error" in answer:
                    return answer


class Door:
    """A socket file; whoever says the token first is handed to QEMU."""

    def __init__(self, monitor, path):
        self.monitor, self.path, self.number, self.answers = monitor, path, 0, []
        self.listener = socket.socket(socket.AF_UNIX)
        self.listener.bind(path)
        self.listener.listen(4)
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            client, _ = self.listener.accept()
            line = b""
            while not line.endswith(b"\n"):
                line += client.recv(1)
            self.number += 1
            name = "client%d" % self.number
            self.answers.append(self.monitor.call("getfd", fd=client.fileno(), fdname=name))
            self.answers.append(self.monitor.call("add_client", protocol="vnc", fdname=name, skipauth=True))
            client.close()


class Poke:
    def __init__(self, door):
        self.proc = subprocess.Popen([os.path.join(BIN, "poke"), door.path], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True, bufsize=1)
        self.proc.stdin.write("token\n")
        self.hello = json.loads(self.proc.stdout.readline())
        # No key is sent before the server has said that it takes positions.
        self.say("watch 200")

    def say(self, line):
        self.proc.stdin.write(line + "\n")
        answer = json.loads(self.proc.stdout.readline())
        return answer

    def leave(self, rudely=False):
        if rudely:
            self.proc.kill()
        self.proc.stdin.close()
        self.proc.wait()


ASK = r'''
import ctypes, sys, time
x = ctypes.CDLL("libX11.so.6")
x.XOpenDisplay.restype = ctypes.c_void_p
x.XDefaultRootWindow.argtypes = [ctypes.c_void_p]; x.XDefaultRootWindow.restype = ctypes.c_ulong
d = x.XOpenDisplay(b":0")
root = x.XDefaultRootWindow(d)
print(x.XDisplayWidth(ctypes.c_void_p(d), 0), x.XDisplayHeight(ctypes.c_void_p(d), 0), flush=True)
r, c = ctypes.c_ulong(), ctypes.c_ulong()
a, b, e, f = (ctypes.c_int() for _ in range(4))
m = ctypes.c_uint()
for line in sys.stdin:
    x.XQueryPointer(ctypes.c_void_p(d), ctypes.c_ulong(root), *(ctypes.byref(v) for v in (r, c, a, b, e, f, m)))
    print(a.value, b.value, m.value, flush=True)
'''


class Pointer:
    """Where the X server has the pointer, asked over one login."""

    def __init__(self, guest):
        guest.ssh("cat > /tmp/ask.py <<'END'\n%s\nEND" % ASK, check_rc=True)
        self.proc = subprocess.Popen(guest.arguments() + ["XAUTHORITY=$(ls /home/dev/.Xauthority /tmp/serverauth.* 2>/dev/null | head -1) python3 -u /tmp/ask.py"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1,
                                     env={**os.environ, "SHELL": "/bin/sh"})
        self.size = self.proc.stdout.readline().split()

    def ask(self):
        self.proc.stdin.write("\n")
        return tuple(int(part) for part in self.proc.stdout.readline().split())

    def close(self):
        self.proc.stdin.close()
        self.proc.wait()


def read_ppm(path):
    with open(path, "rb") as handle:
        data = handle.read()
    parts = data.split(maxsplit=4)
    width, height = int(parts[1]), int(parts[2])
    return width, height, data[-width * height * 3:]


def cpu(pid):
    with open("/proc/%d/stat" % pid) as handle:
        fields = handle.read().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def resident(pid):
    with open("/proc/%d/status" % pid) as handle:
        return {line.split(":")[0]: int(line.split()[1]) // 1024 for line in handle if line.startswith(("VmRSS", "RssAnon", "RssShmem"))}


def main():
    os.makedirs(OUT, exist_ok=True)
    driver = base.Driver()
    state = driver.state_dir("lx19")
    wrapper = os.path.join(driver.root, "qemu")
    monitor_path = os.path.join(driver.root, "trial.qmp")
    extra = ["-device", "bochs-display,xres=%d,yres=%d" % SIZE, "-device", "qemu-xhci,id=usb,p2=8,p3=8",
             "-device", "usb-tablet,bus=usb.0", "-vnc", os.environ.get("LX19_VNC", "none"), "-qmp", "unix:%s,server=on,wait=off" % monitor_path]
    with open(wrapper, "w", encoding="utf-8") as handle:
        handle.write("#!/bin/sh\ncase \"$*\" in *-kernel*) exec /usr/bin/qemu-system-x86_64 \"$@\" %s;; esac\n"
                     "exec /usr/bin/qemu-system-x86_64 \"$@\"\n" % shlex.join(extra))
    os.chmod(wrapper, 0o755)
    try:
        begun = time.time()
        with driver.helper("lx19", state=state, env_extra={
                "SYSEMBLE_VM_QEMU": wrapper, "SYSEMBLE_VM_TEST_EXTRA_CMDLINE": "sysemble.display=1"}) as helper:
            note("ready_s", round(time.time() - begun, 1))
            trial(helper, monitor_path, begun, driver)
    finally:
        note("left_behind", len(driver.close()))


def picture(monitor, name, kind="ppm"):
    path = os.path.join(OUT, name)
    begun = time.time()
    answer = monitor.call("screendump", filename=path, format=kind)
    if "error" in answer:
        raise AssertionError(answer)
    return path, round((time.time() - begun) * 1000, 1)


def digest(path):
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()[:16]


def end_of_file(poke):
    for key in ("ControlLeft down", "KeyD down", "KeyD up", "ControlLeft up"):
        poke.say("key " + key)
        time.sleep(0.05)
    time.sleep(0.5)


def type_at(guest, poke, pauses):
    """Type the same line at each pace, and read what arrived."""
    typed = {}
    text = "the quick brown fox 0123456789 Jumps-Over_THE lazy.dog, " * 4
    for pause in pauses:
        poke.say("type 40 cat > /tmp/typed%d\\n" % pause)
        time.sleep(1)
        took = poke.say("type %d %s\\n" % (pause, text))
        time.sleep(7)
        end_of_file(poke)
        got = guest.ssh("cat /tmp/typed%d" % pause)
        got = got.stdout.rstrip("\n") or got.stderr
        typed[str(pause)] = {"characters": len(text), "ms": took.get("ms"), "right": got == text,
                             "got": len(got), "different": None if got == text else got[-60:]}
    return typed


def trial(helper, monitor_path, begun, driver):
    guest = helper.guest
    monitor = Monitor(monitor_path)
    qemu = next(pid for (pid, _), name in helper.family.members.items() if name.startswith("qemu"))
    note("monitor", monitor.call("query-vnc"))

    # The desktop: every program there, and the picture at rest for a second.
    while guest.ssh("pgrep -x xfce4-panel && pgrep -x xfdesktop && pgrep -f xfce4-terminal").returncode != 0:
        if time.time() - begun > 90:
            note("desktop", guest.ssh("journalctl -u sysemble-desktop --no-pager | tail -40; ps aux | tail -30").stdout)
            picture(monitor, "no-desktop.png", "png")
            return
        time.sleep(0.3)
    last, since = None, time.time()
    while time.time() - since < 1.5:
        now = digest(picture(monitor, "rest.ppm")[0])
        if now != last:
            last, since = now, time.time()
        time.sleep(0.1)
    note("desktop_at_rest_s", round(since - begun, 1))
    note("screendump_png_ms", [picture(monitor, "desktop.png", "png")[1] for _ in range(5)])
    note("same_bytes_at_rest", len({digest(picture(monitor, "again.png", "png")[0]) for _ in range(5)}))
    note("cmdline", guest.cmdline())
    note("modules", guest.ssh("lsmod | awk '{print $1}' | grep -E 'bochs|virtio_gpu|drm|usbhid|xhci|evdev|psmouse|atkbd' | sort | tr '\\n' ' '").stdout.strip())
    note("x", guest.ssh("ps -o user=,args= -C Xorg; grep -hE 'modeset|Using input driver|glamor|ShadowFB|Virtual size|EE' "
                        "/var/log/Xorg.0.log /home/dev/.local/share/xorg/Xorg.0.log 2>/dev/null | cut -c1-140").stdout.splitlines())
    note("guest_used_mib", int(guest.ssh("free -m | awk '/Mem/{print $2-$7}'").stdout))
    note("qemu_memory_mib", resident(qemu))
    note("units_failed", guest.ssh("systemctl --failed --no-legend").stdout.strip())

    before = cpu(qemu)
    time.sleep(10)
    note("cpu_at_rest_nobody_looking", round((cpu(qemu) - before) / 10, 3))

    door = Door(monitor, os.path.join(driver.root, "door"))
    poke = Poke(door)
    note("client", poke.hello)
    note("handed_over", door.answers)
    poke.say("dump " + os.path.join(OUT, "client.ppm"))
    picture(monitor, "server.ppm")
    note("client_sees_the_same", read_ppm(os.path.join(OUT, "client.ppm")) == read_ppm(os.path.join(OUT, "server.ppm")))
    before = cpu(qemu)
    time.sleep(10)
    note("cpu_at_rest_with_a_client", round((cpu(qemu) - before) / 10, 3))

    # The pointer, in the desktop: what the X server says.
    pointer = Pointer(guest)
    note("x_size", pointer.size)
    points = [(x, y) for x in (0, 1, 7, 319, 640, 641, 959, 1278, 1279) for y in (0, 1, 13, 399, 400, 777, 798, 799)]
    for further in (0, 1):
        off, late = {}, []
        for x, y in points:
            before = pointer.ask()
            poke.say("pointer %d %d 0" % (x + further, y + further))
            sent = time.time()
            while (at := pointer.ask()) == before and time.time() - sent < 0.3:
                pass
            late.append(round((time.time() - sent) * 1000, 1))
            at = pointer.ask()
            if (x, y) != (0, 0) and not (further and (x == 1279 or y == 799)):
                by = "%+d %+d" % (at[0] - x, at[1] - y)
                off[by] = off.get(by, 0) + 1
        note("pointer_sent_%s" % ("one_further" if further else "as_it_is"),
             {"points": len(points), "off_by": off, "median_ms": statistics.median(late)})
    buttons = {}
    for name, held in (("left", 1), ("middle", 2), ("right", 4), ("none", 0)):
        poke.say("pointer 640 700 %d" % held)
        time.sleep(0.2)
        buttons[name] = pointer.ask()[2] >> 8
        poke.say("pointer 640 700 0")
        time.sleep(0.2)
    note("buttons_as_x_has_them", buttons)
    poke.say("key Escape down")
    poke.say("key Escape up")

    # Typing into the terminal of the desktop. A click gives it the keyboard.
    poke.say("pointer 640 400 1")
    poke.say("pointer 640 400 0")
    time.sleep(0.5)
    picture(monitor, "terminal.png", "png")
    note("typed_with_a_pause_of_ms", type_at(guest, poke, (30, 20, 10)))

    # Paused: nothing typed may come out later.
    poke.say("type 40 cat > /tmp/paused\\n")
    time.sleep(0.3)
    note("pause", helper.send("pause")[0])
    during = poke.say("type 0 while-paused")
    paused_picture = digest(picture(monitor, "paused.png", "png")[0])
    note("resume", helper.send("resume")[0])
    time.sleep(1)
    poke.say("type 40 after\\n")
    time.sleep(0.5)
    end_of_file(poke)
    time.sleep(0.5)
    note("typed_around_a_pause", {"client": during, "file": guest.ssh("cat /tmp/paused").stdout, "picture": paused_picture})

    # A client that vanishes with a key held.
    poke.say("type 40 cat > /tmp/held\\n")
    time.sleep(0.3)
    poke.say("key KeyH down")
    time.sleep(1)
    poke.leave(rudely=True)
    time.sleep(0.3)
    first = digest(picture(monitor, "held1.png", "png")[0])
    time.sleep(2)
    second_path = picture(monitor, "held2.png", "png")[0]
    poke = Poke(door)
    poke.say("type 40 \\n")
    time.sleep(0.5)
    size = len(guest.ssh("cat /tmp/held").stdout.strip())
    note("held_when_the_client_vanished", {"letters": size, "picture_changed_after": first != digest(second_path)})
    end_of_file(poke)
    # The same with Shift.
    poke.say("key ShiftLeft down")
    poke.leave(rudely=True)
    time.sleep(0.5)
    poke = Poke(door)
    poke.say("type 40 echo shift > /tmp/shift\\n")
    time.sleep(1)
    note("shift_held_when_the_client_vanished", guest.ssh("cat /tmp/shift").stdout.strip())

    # Something that keeps drawing.
    guest.ssh("cat > /tmp/draw.py <<'END'\n"
              "import sys, time\n"
              "end = time.time() + float(sys.argv[1]); n = 0\n"
              "while time.time() < end:\n"
              "    n += 1\n"
              "    sys.stdout.write(('%08d ' % n) * 12 + '\\n'); sys.stdout.flush(); time.sleep(0.005)\n"
              "END", check_rc=True)
    poke.say("type 40 python3 /tmp/draw.py 14\\n")
    time.sleep(1)
    before, began = cpu(qemu), time.time()
    seen = poke.say("watch 5000")
    seen["qemu_cpu"] = round((cpu(qemu) - before) / (time.time() - began), 2)
    seen["a_second"] = round(seen["pieces"] / (seen["ms"] / 1000), 1)
    note("watched", seen)
    poke.leave()
    before, began = cpu(qemu), time.time()
    time.sleep(4)
    note("cpu_drawing_nobody_looking", round((cpu(qemu) - before) / (time.time() - began), 2))
    time.sleep(6)

    # The time from a key to the picture.
    probe = subprocess.run([os.path.join(BIN, "display-probe"), door.path, "--keys", "40"], input="token\n",
                           capture_output=True, text=True, timeout=120)
    note("probe", json.loads(probe.stdout) if probe.returncode == 0 else probe.stderr)

    # Two at a time, and taking pictures beside them.
    one, two = Poke(door), Poke(door)
    note("two_clients", [one.say("watch 300"), two.say("watch 300"), len(monitor.call("query-vnc")["return"].get("clients", []))])
    one.leave()
    two.leave()

    # Too fast. Last, because a release that is lost spoils what comes after.
    poke = Poke(door)
    poke.say("type 40 \\n")
    note("typed_too_fast", {**type_at(guest, poke, (5,)), **type_at(guest, poke, (0,))})
    picture(monitor, "too-fast.png", "png")
    poke.leave()
    note("listening", subprocess.run("ss -lntpH | grep -c 'pid=%d,' ; ss -lxpH | grep 'pid=%d,' | wc -l" % (qemu, qemu),
                                     shell=True, capture_output=True, text=True).stdout.split())
    pointer.close()
    picture(monitor, "last.png", "png")
    for name in ("rest.ppm", "client.ppm", "server.ppm", "again.png", "paused.png", "held1.png", "held2.png"):
        os.unlink(os.path.join(OUT, name))


if __name__ == "__main__":
    main()
