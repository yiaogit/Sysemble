#!/usr/bin/env python3
"""The window program against a real QEMU without KVM, under Xvfb. The guest is
`keyboard.S`: a boot sector that repeats on the serial port what its keyboard
says (scan code set 1).

  against_qemu.py PROGRAM
"""

import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

sys.dont_write_bytecode = True
from run import User, check, until  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
ROWS = [(0x02, "1234567890-=", "!@#$%^&*()_+"), (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
        (0x1e, "asdfghjkl;'`", 'ASDFGHJKL:"~'), (0x2b, "\\zxcvbnm,./", "|ZXCVBNM<>?"), (0x39, " ", " ")]
SIGNS = {first + at: pair for first, plain, shifted in ROWS for at, pair in enumerate(zip(plain, shifted))}


def disk(directory):
    image = os.path.join(directory, "keyboard.img")
    subprocess.run(["as", "--32", "-o", image + ".o", os.path.join(HERE, "keyboard.S")], check=True)
    subprocess.run(["ld", "-m", "elf_i386", "-Ttext", "0x7c00", "--oformat", "binary", "-o", image, image + ".o"], check=True)
    os.truncate(image, 1 << 20)
    return image


def read(codes):
    """What was typed, and which keys are still down."""
    text, shift, down = "", False, set()
    for code in codes:
        if code & 0x7f == 0x2a:
            shift = code == 0x2a
        elif code >= 0x80:
            down.discard(code & 0x7f)
        else:
            down.add(code)
            text += SIGNS[code][shift] if code in SIGNS else "?"
    return text, down


def main(path):
    directory = tempfile.mkdtemp(prefix="window-")
    number = ":%d" % (50 + os.getpid() % 40)
    environment = {**os.environ, "DISPLAY": number, "NO_AT_BRIDGE": "1", "GDK_BACKEND": "x11"}
    environment.pop("WAYLAND_DISPLAY", None)
    children = [subprocess.Popen(["Xvfb", number, "-screen", "0", "1600x1000x24"], stderr=subprocess.DEVNULL)]
    until(lambda: os.path.exists("/tmp/.X11-unix/X" + number[1:]))
    children.append(subprocess.Popen(["openbox"], env=environment, stderr=subprocess.DEVNULL))
    monitor, its_monitor = socket.socketpair()
    serial, its_serial = socket.socketpair()
    children.append(subprocess.Popen(
        ["qemu-system-x86_64", "-accel", "tcg", "-m", "64", "-nodefaults", "-display", "none", "-vnc", "none", "-device", "VGA",
         "-drive", "if=ide,format=raw,file=" + disk(directory),
         "-chardev", "socket,id=m,fd=%d" % its_monitor.fileno(), "-qmp", "chardev:m",
         "-chardev", "socket,id=s,fd=%d" % its_serial.fileno(), "-serial", "chardev:s"],
        pass_fds=[its_monitor.fileno(), its_serial.fileno()], stdin=subprocess.DEVNULL))
    answers = monitor.makefile("r")
    answers.readline()

    def ask(command, passed=None, **arguments):
        words = json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n"
        rights = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack("i", passed))] if passed else []
        monitor.sendmsg([words], rights)
        return next(answer for answer in map(json.loads, answers) if "event" not in answer)

    ask("qmp_capabilities")
    print("     QEMU %(major)d.%(minor)d.%(micro)d" % ask("query-version")["return"]["qemu"])
    codes = bytearray()

    def listen():
        while data := serial.recv(256):
            codes.extend(data)
    threading.Thread(target=listen, daemon=True).start()
    until(lambda: codes, 20)
    line, its_line = socket.socketpair()
    qemus, picture = socket.socketpair()
    ask("getfd", passed=qemus.fileno(), fdname="window")
    ask("add_client", protocol="vnc", fdname="window", skipauth=True)
    qemus.close()
    program = subprocess.Popen([path, "--machine-window", str(its_line.fileno()), str(picture.fileno())],
                               pass_fds=[its_line.fileno(), picture.fileno()], env=environment)
    children.append(program)
    its_line.close()
    picture.close()
    said = line.makefile("r")
    line.sendall(b'{"do":"show","title":"real","lang":"en"}\n')
    said.readline(), said.readline()
    user = User(number, environment)
    user.window()
    time.sleep(0.5)

    def press(*keys):
        codes.clear()
        user.do("key", *keys)
        time.sleep(0.4)
        return codes.hex(" ")
    for name, key, wanted in (("a", "a", "1e 9e"), ("Up", 111, "e0 48 e0 c8"), ("keypad Enter", 104, "e0 1c e0 9c"),
                              ("Home", 110, "e0 47 e0 c7"), ("right Alt", 108, "e0 38 e0 b8"), ("right Control", 105, "e0 1d e0 9d"),
                              ("Menu", 135, "e0 5d e0 dd"), ("F11", 95, "57 d7"), ("keypad /", 106, "e0 35 e0 b5"),
                              ("Insert", 118, "e0 52 e0 d2"), ("Caps Lock", 66, "3a ba"), ("Pause", 127, "e1 1d 45 e1 9d c5"),
                              ("< beside the left Shift", 94, "56 d6")):
        got = press(key)
        check(got == wanted, name, got)
    for what, text in (("every sign", "".join(plain + shifted for _, plain, shifted in ROWS)),
                       ("585 characters", "The quick brown fox jumps over the lazy dog. " * 13)):
        user.copy(text)
        codes.clear()
        user.do("key", "ctrl+alt+v")
        begun = time.monotonic()
        end = json.loads(said.readline())
        took = time.monotonic() - begun
        time.sleep(0.3)
        got, down = read(codes[4:])  # after the shortcut's own Control and Alt
        check(end == {"said": "typed", "chars": len(text)} and got == text and not down, "%s, typed" % what,
              "%.1f s" % took if got == text else (got, down))
    line.sendall(b'{"do":"close"}\n')
    program.wait(5)
    ask("quit")
    for child in reversed(children):
        child.poll() is None and child.kill()
        child.wait()


if __name__ == "__main__":
    main(sys.argv[1])
