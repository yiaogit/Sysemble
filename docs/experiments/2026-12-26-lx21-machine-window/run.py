#!/usr/bin/env python3
"""A machine's window under a screen of its own (Xvfb and openbox): this
program is the helper and QEMU's remote display at once, and xdotool is the
user. It needs Xvfb, openbox, xdotool, xclip, xprop and ImageMagick's import.

  run.py PROGRAM      PROGRAM is what `--window-program` would name
"""

import json
import os
import re
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

WIDTH, HEIGHT = 1024, 768
FAILED = []


def check(condition, what, detail=""):
    print("%s: %s%s" % ("PASS" if condition else "FAIL", what, "" if condition and not detail else " - %s" % (detail,)))
    if not condition:
        FAILED.append(what)
    return condition


def until(condition, timeout=10):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        found = condition()
        if found:
            return found
        time.sleep(0.02)
    return None


class Remote:
    """QEMU's side of the picture: a server of RFB that notes what comes."""

    def __init__(self, connection):
        self.connection = connection
        self.size = (WIDTH, HEIGHT)
        self.keys, self.points = [], []  # (time, position, down), (time, buttons, x, y)
        self.asked = threading.Semaphore(0)
        self.over = threading.Event()
        threading.Thread(target=self.serve, daemon=True).start()

    def take(self, count):
        data = b""
        while len(data) < count:
            more = self.connection.recv(count - len(data))
            if not more:
                raise EOFError
            data += more
        return data

    def serve(self):
        try:
            self.connection.sendall(b"RFB 003.008\n")
            self.take(12)
            self.connection.sendall(b"\1\1")
            self.take(1)
            self.connection.sendall(struct.pack(">I", 0))
            self.take(1)
            self.connection.sendall(struct.pack(">HH", *self.size) + bytes(16) + struct.pack(">I", 0))
            while True:
                kind = self.take(1)[0]
                if kind == 0:
                    self.take(19)
                elif kind == 2:
                    self.take(1)
                    self.take(4 * struct.unpack(">H", self.take(2))[0])
                    # The keys go by position, as with the real one.
                    self.connection.sendall(b"\0\0" + struct.pack(">H", 1) + struct.pack(">HHHHi", 0, 0, 0, 0, -258))
                elif kind == 3:
                    self.take(9)
                    self.asked.release()
                elif kind == 5:
                    self.points.append((time.monotonic(), *struct.unpack(">BHH", self.take(5))))
                elif kind == 255:
                    sub, down, symbol, position = struct.unpack(">BHII", self.take(11))
                    self.keys.append((time.monotonic(), position, bool(down)))
                else:
                    raise ValueError("message %d" % kind)
        except (EOFError, OSError):
            self.over.set()

    def fill(self, x, y, width, height, colour):
        """One rectangle of one colour (red, green, blue)."""
        self.asked.acquire(timeout=5)
        red, green, blue = colour
        self.connection.sendall(b"\0\0" + struct.pack(">H", 1) + struct.pack(">HHHHi", x, y, width, height, 0)
                                + bytes([blue, green, red, 0]) * (width * height))

    def resize(self, width, height):
        self.asked.acquire(timeout=5)
        self.size = (width, height)
        self.connection.sendall(b"\0\0" + struct.pack(">H", 1) + struct.pack(">HHHHi", 0, 0, width, height, -223))


class Program:
    """The window program, started as the helper starts it."""

    def __init__(self, path, environment, log):
        self.line, its = socket.socketpair()
        ours, picture = socket.socketpair()
        self.said, self.started = [], time.monotonic()
        self.log = log
        with open(log, "wb") as output:
            self.process = subprocess.Popen([path, "--machine-window", str(its.fileno()), str(picture.fileno())],
                                            pass_fds=[its.fileno(), picture.fileno()], env=environment,
                                            stdin=subprocess.DEVNULL, stdout=output, stderr=output)
        its.close()
        picture.close()
        self.remote = Remote(ours)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.line.makefile("r", encoding="utf-8"):
            self.said.append((time.monotonic(), json.loads(line)))

    def tell(self, **what):
        self.line.sendall(json.dumps(what).encode() + b"\n")

    def heard(self, said, after=0.0, timeout=10):
        """The next line of this kind after a time: (time, line)."""
        return until(lambda: next(((when, line) for when, line in self.said if line["said"] == said and when > after), None), timeout)

    def end(self):
        if self.process.poll() is None:
            self.process.kill()
        return self.process.wait()


class User:
    def __init__(self, display, environment):
        self.environment = environment

    def do(self, *words, **options):
        return subprocess.run(["xdotool", *map(str, words)], env=self.environment, check=True, capture_output=True, text=True,
                              **options).stdout

    def window(self):
        found = until(lambda: subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "guest screen|客户机画面"],
                                             env=self.environment, capture_output=True, text=True).stdout.split())
        return found[-1] if found else None

    def about(self, window, name):
        return subprocess.run(["xprop", "-id", window, name], env=self.environment, capture_output=True, text=True).stdout

    def picture(self, window, path):
        subprocess.run(["import", "-window", window, path], env=self.environment, check=True)

    def pixel(self, window, x, y):
        text = subprocess.run("import -window %s -crop 1x1+%d+%d txt:- " % (window, x, y), shell=True, env=self.environment,
                              capture_output=True, text=True).stdout
        found = re.search(r"#([0-9A-Fa-f]{12}|[0-9A-Fa-f]{6})\b", text)
        # Two digits a colour, however many the program prints.
        return "".join(found[1][at:at + 2] for at in range(0, len(found[1]), len(found[1]) // 3)).upper() if found else text

    def copy(self, text, target="UTF8_STRING"):
        subprocess.run(["xclip", "-selection", "clipboard", "-t", target], input=text.encode(), env=self.environment, check=True)


def short(keys):
    return [("+" if down else "-") + "%02x" % position for _, position, down in keys]


def main(path, out):
    os.makedirs(out, exist_ok=True)
    number = ":%d" % (50 + os.getpid() % 40)
    children = [subprocess.Popen(["Xvfb", number, "-screen", "0", "1600x1000x24"], stderr=subprocess.DEVNULL)]
    environment = {**os.environ, "DISPLAY": number, "NO_AT_BRIDGE": "1", "GDK_BACKEND": "x11"}
    environment.pop("WAYLAND_DISPLAY", None)
    until(lambda: os.path.exists("/tmp/.X11-unix/X" + number[1:]))
    children.append(subprocess.Popen(["openbox"], env=environment, stderr=subprocess.DEVNULL))
    time.sleep(1)
    user = User(number, environment)
    try:
        trial(path, environment, user, out)
        refusals(path, environment, out)
    finally:
        for child in reversed(children):
            child.kill()
            child.wait()
    print("\n%s" % ("FAILED: " + "; ".join(FAILED) if FAILED else "all passed"))
    return 1 if FAILED else 0


def trial(path, environment, user, out):
    program = Program(path, environment, os.path.join(out, "window.log"))
    remote = program.remote
    program.tell(do="show", title="dev", lang="en")
    shown = program.heard("shown")
    if not check(shown, "it comes up and says so", "" if shown else open(program.log).read()[-400:]):
        return
    print("     %.0f ms after its start" % ((shown[0] - program.started) * 1000))
    window = user.window()
    check("dev — guest screen; input goes to the guest" in user.about(window, "_NET_WM_NAME"), "the title says whose screen it is",
          user.about(window, "_NET_WM_NAME"))
    remote.fill(0, 0, WIDTH, HEIGHT, (200, 30, 40))
    remote.fill(0, 0, 100, 50, (10, 220, 30))
    size = program.heard("size")
    check(size and (size[1]["width"], size[1]["height"]) == (WIDTH, HEIGHT) and size[0] - shown[0] >= 0.45,
          "the size of the picture is told once it has settled", size)
    geometry = user.do("getwindowgeometry", "--shell", window)
    wide, high = (int(re.search(name + r"=(\d+)", geometry)[1]) for name in ("WIDTH", "HEIGHT"))
    strip = high - HEIGHT
    check(wide == WIDTH and 20 <= strip <= 60, "the picture is as large as it is, below a strip", (wide, high))
    user.picture(window, os.path.join(out, "open.png"))
    pixels = [user.pixel(window, 5, strip + 5), user.pixel(window, 500, strip + 400), user.pixel(window, WIDTH - 1, high - 1),
              user.pixel(window, 99, strip + 49), user.pixel(window, 100, strip + 50)]
    check(pixels == ["0ADC1E", "C81E28", "C81E28", "0ADC1E", "C81E28"], "every colour is in its place", pixels)

    # --- the pointer
    def point(x, y):
        user.do("mousemove", "--window", window, x, strip + y)
        time.sleep(0.05)
        return remote.points[-1][1:] if remote.points else None
    spots = [(0, 0), (1, 1), (511, 300), (WIDTH - 1, HEIGHT - 1), (WIDTH - 1, 0), (0, HEIGHT - 1)]
    got = [point(*spot) for spot in spots]
    check(got == [(0, x + 1, y + 1) for x, y in spots], "every spot is the pixel under it (sent one further, LX19)", got)
    remote.points.clear()
    user.do("mousemove", "--window", window, 200, strip + 100, "mousedown", 1, "mousemove", "--window", window, 260, strip + 140,
            "mouseup", 1, "click", 3, "click", 2)
    time.sleep(0.2)
    buttons = [entry[1] for entry in remote.points]
    pressed = [value for at, value in enumerate(buttons) if at == 0 or value != buttons[at - 1]]
    check(pressed in ([0, 1, 0, 4, 0, 2, 0], [1, 0, 4, 0, 2, 0]), "a drag, the right and the middle button", remote.points)
    remote.points.clear()
    user.do("click", 5, "click", 5, "click", 4)
    time.sleep(0.2)
    wheel = [entry[1] for entry in remote.points if entry[1]]
    check(wheel == [16, 16, 8], "the wheel, down and up", remote.points)

    # --- the keyboard
    remote.keys.clear()
    user.do("key", "--window", 0, "a", "Tab", "shift+b", "Escape", "Up", "Delete", "KP_Enter", "F12", 108, 105)  # the last two by number: right Alt, right Control
    time.sleep(0.3)
    check(short(remote.keys) == ["+1e", "-1e", "+0f", "-0f", "+2a", "+30", "-2a", "-30", "+01", "-01", "+c8", "-c8", "+d3", "-d3",
                                 "+9c", "-9c", "+58", "-58", "+b8", "-b8", "+9d", "-9d"], "keys go by where they are", short(remote.keys))
    remote.keys.clear()
    user.do("key", "Super_L")
    time.sleep(0.1)
    check(remote.keys == [], "the command key stays with this computer", short(remote.keys))
    user.do("keydown", "k")
    time.sleep(1.2)
    user.do("keyup", "k")
    time.sleep(0.1)
    down = [entry for entry in short(remote.keys) if entry == "+25"]
    check(len(down) > 5 and short(remote.keys)[-1] == "-25" and short(remote.keys).count("-25") == 1, "a key that is held repeats, and comes up once",
          short(remote.keys)[-3:])
    remote.keys.clear()
    user.do("keydown", "shift", "keydown", "j", "mousedown", 1)
    time.sleep(0.1)
    other = subprocess.Popen(["xclock"] if subprocess.run(["which", "xclock"], capture_output=True).returncode == 0
                             else ["xev"], env=environment, stdout=subprocess.DEVNULL)
    lost = until(lambda: {"-24", "-2a"} <= set(short(remote.keys)), 5)
    check(lost and remote.points[-1][1] == 0, "looking away lets go of every key and button", (short(remote.keys), remote.points[-1]))
    other.kill()
    other.wait()
    user.do("keyup", "j", "keyup", "shift", "mouseup", 1)
    user.do("windowactivate", "--sync", window)
    time.sleep(0.2)

    # --- full screen
    now = time.monotonic()
    program.tell(do="show", title="dev", lang="zh", fullscreen=True)
    again, full = program.heard("shown", now), program.heard("fullscreen", now)
    check(again and full and again[0] <= full[0] and full[1]["on"] is True, "full screen when the helper says so", (again, full))
    check("dev — 客户机画面，输入会送进客户机" in user.about(window, "_NET_WM_NAME"), "and in the other language")
    time.sleep(0.4)
    subprocess.run(["import", "-window", "root", os.path.join(out, "full.png")], env=environment, check=True)
    corner = subprocess.run("import -window root -crop 1x1+2+500 txt:-", shell=True, env=environment, capture_output=True, text=True).stdout
    middle = subprocess.run("import -window root -crop 1x1+800+500 txt:-", shell=True, env=environment, capture_output=True, text=True).stdout
    check("(0,0,0)" in corner and "(200,30,40)" in middle or "(51400,7710,10280)" in middle, "the picture keeps its shape, with black beside it", (corner[-60:], middle[-60:]))
    now = time.monotonic()
    remote.keys.clear()
    user.do("key", "ctrl+alt+f")
    left = program.heard("fullscreen", now)
    check(left and left[1]["on"] is False, "the shortcut leaves it", left)
    time.sleep(0.2)
    check(short(remote.keys) == ["+1d", "+38", "-38", "-1d"], "the machine sees the modifiers come and go, and no F", short(remote.keys))

    # --- a desktop that gives it less room than half the picture (LX22)
    user.do("windowsize", window, 300, 400)
    time.sleep(0.4)
    geometry = user.do("getwindowgeometry", "--shell", window)
    size = tuple(int(re.search(name + r"=(\d+)", geometry)[1]) for name in ("WIDTH", "HEIGHT"))
    shown = size[0] * HEIGHT / WIDTH
    edge = strip + (size[1] - strip + shown) / 2
    user.do("mousemove", "--window", window, size[0] - 1, int(edge) - 1)
    time.sleep(0.1)
    corner = remote.points[-1][2:] if remote.points else (0, 0)
    check(size == (300, 400) and corner[0] > WIDTH - 5 and corner[1] > HEIGHT - 8, "in a small window the whole picture is there", (size, corner))

    # --- another size
    now = time.monotonic()
    remote.resize(800, 600)
    remote.fill(0, 0, 800, 600, (0, 0, 255))
    size = program.heard("size", now)
    check(size and (size[1]["width"], size[1]["height"]) == (800, 600), "the machine's screen has another size", size)
    remote.resize(WIDTH, HEIGHT)
    remote.fill(0, 0, WIDTH, HEIGHT, (90, 90, 90))

    # --- typing the clipboard
    def typed(text, keys, kind="typed", then=None, timeout=30):
        now = time.monotonic()
        remote.keys.clear()
        user.copy(text)
        user.do("key", *keys)
        if then:
            then()
        return program.heard(kind, now, timeout)
    done = typed("Hello, World_1~", ["ctrl+alt+v"])
    check(done and done[1]["chars"] == 15, "the clipboard is typed", done)
    text = short(remote.keys)[4:]
    check(text[:6] == ["+2a", "+23", "-23", "-2a", "+12", "-12"] and text.count("+2a") == 4 and len(text) == 15 * 2 + 4 * 2, "key by key", text)
    gaps = [b[0] - a[0] for a, b in zip(remote.keys[4:], remote.keys[5:])]
    check(min(gaps) >= 0.0085, "never faster than QEMU hands them on", "least %.1f ms, most %.1f ms" % (min(gaps) * 1000, max(gaps) * 1000))

    def stop():
        until(lambda: len(remote.keys) > 60)
        user.do("key", "x")
    stopped = typed("m" * 500, ["ctrl+alt+v"], "type_cancelled", stop)
    held = {}
    for _, position, down in remote.keys:
        held[position] = down
    check(stopped and 20 < stopped[1]["chars"] < 200 and not any(held.values()), "any key stops it, and nothing stays down", (stopped, short(remote.keys)[-6:]))
    check(short(remote.keys)[-2:] == ["+2d", "-2d"], "that key itself goes to the machine", short(remote.keys)[-4:])

    now = time.monotonic()
    remote.keys.clear()
    user.copy("ls\nrm x\n")
    user.do("key", "ctrl+alt+v")
    time.sleep(0.8)
    subprocess.run(["import", "-window", "root", os.path.join(out, "question.png")], env=environment, check=True)
    check(short(remote.keys) == ["+1d", "+38", "-38", "-1d"], "lines are asked about first", short(remote.keys))
    user.do("key", "Return")
    done = program.heard("typed", now)
    check(done and done[1]["chars"] == 8 and short(remote.keys)[-2:] == ["+1c", "-1c"], "and typed after a yes", done)
    for name, prepare in (("a character without a key", lambda: user.copy("naïve")), ("601 characters", lambda: user.copy("y" * 601)),
                          ("a file", lambda: user.copy("file:///tmp/x", "text/uri-list"))):
        time.sleep(0.3)
        now = time.monotonic()
        remote.keys.clear()
        prepare()
        user.do("key", "ctrl+alt+v")
        time.sleep(0.6)
        subprocess.run(["import", "-window", "root", os.path.join(out, name.replace(" ", "-") + ".png")], env=environment, check=True)
        user.do("key", "Return")
        time.sleep(0.2)
        check(not program.heard("typed", now, 0.3) and len(remote.keys) == 4, "%s: nothing is typed" % name, short(remote.keys))
    time.sleep(0.2)
    now = time.monotonic()
    user.copy("z" * 400)
    user.do("key", "ctrl+alt+v")
    until(lambda: program.heard("typed", now, 0) or len(remote.keys) > 40)
    program.tell(do="machine", running=False)
    stopped = program.heard("type_cancelled", now)
    check(stopped, "a pause stops it", stopped)
    program.tell(do="machine", running=True)

    # --- the end
    log = open(program.log).read()
    check("Hello" not in log and "zzz" not in log, "no text in its log", log[-300:])
    now = time.monotonic()
    user.do("windowclose" if False else "key", "alt+F4")
    leave = program.heard("leave", now, 3)
    if not leave:  # openbox has the shortcut; the machine must not have lost a key to it
        subprocess.run(["xdotool", "windowquit", window], env=environment)
        leave = program.heard("leave", now, 5)
    code = until(lambda: program.process.poll() is not None and [program.process.poll()], 5)
    check(leave and code == [0], "the close button leaves, and says so", (leave, code))
    check(remote.over.wait(5), "its connection to the picture has gone with it")


def refusals(path, environment, out):
    log = os.path.join(out, "second.log")
    program = Program(path, environment, log)
    program.tell(do="show", title="x", lang="zh", fullscreen=True)
    full = program.heard("fullscreen")
    order = [line["said"] for _, line in program.said][:2]
    check(full and order == ["shown", "fullscreen"], "full screen from the start: first shown, then full", order)
    now = time.monotonic()
    program.tell(do="close")
    check(program.process.wait(5) == 0, "it leaves when it is told to", "%.0f ms" % ((time.monotonic() - now) * 1000))
    check(all(line["said"] != "leave" for _, line in program.said), "and does not say that the user did")
    program = Program(path, environment, log)
    program.tell(do="show", title="x", lang="zh")
    program.heard("shown")
    program.remote.connection.shutdown(socket.SHUT_RDWR)
    check(program.process.wait(5) == 1 and "picture ended" in open(log).read(), "without a picture it ends and says why", open(log).read())
    program = Program(path, environment, log)
    program.tell(do="show", title="x", lang="zh")
    program.heard("shown")
    program.line.shutdown(socket.SHUT_RDWR)
    check(program.process.wait(5) == 0, "without a helper it ends")
    program = Program(path, {**environment, "DISPLAY": ":999"}, log)
    check(program.process.wait(10) == 1 and "cannot be reached" in open(log).read(), "without a screen it says so", open(log).read().strip())
    one, two = socket.socketpair()
    three, four = socket.socketpair()
    fds = [two.fileno(), four.fileno()]
    for what, command in (("not from the helper", ["sh", "-c", '"$0" "$@" & wait $!', path]), ("a path", [path])):
        words = ["--machine-window", *(map(str, fds) if what != "a path" else ["/tmp/a", "/tmp/b"])]
        done = subprocess.run(command + words, pass_fds=fds, env=environment, capture_output=True, text=True, timeout=20)
        check(done.returncode == 2, "%s: refused" % what, done.stderr.strip())


if __name__ == "__main__":
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    sys.exit(main(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="window-")))
