#!/usr/bin/env python3
"""`serve --mode target` on a real machine: KVM, QEMU, OVMF.

  python3 tests/target_test.py [--keep] [NAME...]     words in a check's name

SYSEMBLE_VM_HELPER (default: target/release/sysemble-vm next to this directory),
SYSEMBLE_VM_IMAGE_DIR (default: ../image/build), SYSEMBLE_VM_TEST_DIR (where the
disk and the state directory go; default: next to the helper).
"""
import fcntl
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
PACKAGE = os.path.dirname(HERE)
ROOT = os.path.abspath(os.path.join(PACKAGE, "..", "..", ".."))
HELPER = os.path.abspath(os.environ.get("SYSEMBLE_VM_HELPER", os.path.join(PACKAGE, "target/release/sysemble-vm")))
IMAGE = os.path.abspath(os.environ.get("SYSEMBLE_VM_IMAGE_DIR", os.path.join(PACKAGE, "../image/build")))
LOCK = os.environ.get("SYSEMBLE_VM_LOCK", "/run/user/%d/sysemble-vm.lock" % os.getuid())
MAC = "02:33:00:00:00:02"
SIZE = (1280, 800)
RESULTS = {"PASS": 0, "FAIL": 0}


def note(good, name, detail=""):
    RESULTS["PASS" if good else "FAIL"] += 1
    print("%s %s%s" % ("PASS" if good else "FAIL", name, ": %s" % detail if detail else ""), flush=True)


class Target:
    """One helper, its control channel and what the guest says."""

    def __init__(self, box, network=False):
        self.box = box
        self.lines, self.said = [], []
        self.news = threading.Condition()
        self.card = None
        arguments = [HELPER, "serve", "--mode", "target", "--state-dir", box.state, "--name", "test", "--disk", box.disk,
                     "--cpus", "2", "--memory-mb", "1024", "--display", "%dx%d" % SIZE, "--control-stdin"]
        inherit = ()
        if network:
            self.card, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
            arguments += ["--net-fd", str(theirs.fileno()), "--mac", MAC]
            inherit = (theirs.fileno(),)
        self.started = time.monotonic()
        # The runtime starts the helper from a thread, too: it must not die with that.
        self.process = subprocess.Popen(arguments, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=open(os.path.join(box.work, "helper.log"), "ab"), pass_fds=inherit)
        if network:
            theirs.close()
        threading.Thread(target=self.read, daemon=True).start()
        self.over = False
        threading.Thread(target=self.follow, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            with self.news:
                self.lines.append(json.loads(line))
                self.news.notify_all()
        with self.news:
            self.lines.append(None)
            self.news.notify_all()

    def follow(self):
        """The serial log, as the runtime reads it."""
        path, at, rest = os.path.join(self.box.state, "serial.log"), 0, b""
        while not self.over:
            try:
                if os.path.getsize(path) < at:
                    at, rest = 0, b""
                with open(path, "rb") as handle:
                    handle.seek(at)
                    data = handle.read()
            except OSError:
                data = b""
            at += len(data)
            *lines, rest = (rest + data).split(b"\n")
            for line in lines:
                start = line.find(b"@TARGET ")
                if start >= 0 and time.monotonic() - self.started > 1:
                    with self.news:
                        self.said.append(json.loads(line[start + 8:]))
                        self.news.notify_all()
            time.sleep(.005)

    def line(self, timeout=30):
        with self.news:
            if not self.news.wait_for(lambda: self.lines, timeout):
                raise AssertionError("no line within %d s" % timeout)
            return self.lines.pop(0)

    def ask(self, timeout=60, **command):
        self.process.stdin.write((json.dumps(command) + "\n").encode())
        self.process.stdin.flush()
        return self.line(timeout)

    def hears(self, what, timeout=60, since=0):
        with self.news:
            find = lambda: next((one for one in self.said[since:] if what(one)), None)  # noqa: E731
            self.news.wait_for(find, timeout)
            return find()

    def up(self):
        ready = self.line()
        guest = self.hears(lambda one: "ready" in one, 90)
        if not guest:
            raise AssertionError("the guest did not get ready; see %s" % self.box.work)
        time.sleep(.5)
        return ready, guest

    def collect(self, field, since):
        with self.news:
            return [one for one in self.said[since:] if field in one]

    def typed(self, since):
        return "".join(one["typed"] for one in self.collect("typed", since))

    def events(self, since):
        return [(one["device"], tuple(event)) for one in self.collect("events", since) for event in one["events"]]

    def frame(self, **more):
        return self.ask(cmd="frame", path=os.path.join(self.box.state, "frame.png"), **more)

    def qemu(self):
        found = subprocess.run(["pgrep", "-f", "guest=sysemble-target-test .*%s" % re.escape(self.box.state)],
                               capture_output=True, text=True, check=False)
        return found.stdout.split()

    def leave(self):
        """Its last line and its exit code."""
        last = None
        while True:
            line = self.line()
            if line is None:
                break
            last = line
        self.over = True
        return last, self.process.wait(20)

    def end(self):
        self.over = True
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait()


class Box:
    def __init__(self, work):
        self.work = work
        self.state = os.path.join(work, "state")
        self.disk = os.path.join(work, "disk.img")
        os.mkdir(self.state)


def keymap():
    """The codes the runtime sends: of each character, and of the other keys."""
    with open(os.path.join(ROOT, "spec/keymap/us-ascii.json"), encoding="utf-8") as handle:
        characters = json.load(handle)["entries"]
    with open(os.path.join(ROOT, "crates/sysemble-runtime/src/target/peer/keymap.rs"), encoding="utf-8") as handle:
        names = re.findall(r'"([a-z0-9_]+)" => (?:key|function)\((\d+),', handle.read())
    return characters, {name: int(code) for name, code in names}


# What the Linux kernel calls the keys that are no characters.
FUNCTION_KEYS = {"backspace": 14, "esc": 1, "insert": 110, "home": 102, "pgup": 104, "delete": 111, "end": 107,
                 "pgdn": 109, "left": 105, "right": 106, "down": 108, "up": 103, "f11": 87, "f12": 88,
                 **{"f%d" % number: 58 + number for number in range(1, 11)}}


def the_first_start(box):
    """begins: ready, the screen from the first moment, the guest's view of it"""
    target = Target(box, network=True)
    try:
        ready = target.line()
        took = time.monotonic() - target.started
        good = ready["event"] == "ready" and ready["save_restore"]["supported"] is False and ready["window"]["open"] is False
        note(good and took < 5, "ready", "%.2f s, %s" % (took, json.dumps(ready)[:160]))
        early = target.frame()
        deadline = time.monotonic() + 10
        while early.get("kind") == "no_picture" and time.monotonic() < deadline:
            blank = early
            time.sleep(.05)
            early = target.frame()
        note((early.get("width"), early.get("height")) == SIZE, "the firmware's picture has the size asked for",
             "after %.2f s, before it: %s" % (time.monotonic() - target.started,
                                              blank.get("error") if "blank" in locals() else "nothing"))
        guest = target.hears(lambda one: "ready" in one, 90)
        note(bool(guest) and guest["efi"] and guest["screen"] == "%d,%d" % SIZE, "the guest booted through UEFI",
             "%.1f s, %s" % (time.monotonic() - target.started, guest))
        if not guest:
            return
        note(not any("USB Keyboard" in name for name in guest["devices"])
             and any("USB Tablet" in name for name in guest["devices"]), "a PS/2 keyboard and a USB pointer")
        time.sleep(1)

        first = target.frame()
        with open(os.path.join(box.state, "frame.png"), "rb") as handle:
            png = handle.read()
        same = target.frame(known=first["seed"])
        note(png.startswith(b"\x89PNG") and len(png) == first["bytes"] and same.get("unchanged") is True,
             "a picture that has not changed is not written again", json.dumps(same))
        note(target.ask(cmd="frame", path="/tmp/elsewhere.png").get("kind") == "invalid", "only into the state directory")

        characters, codes = keymap()
        since = len(target.said)
        presses = [{"mods": ["shift"] if one["shift"] else [], "keys": [{"code": one["mac_key_code"]}]} for one in characters]
        begin = time.monotonic()
        answer = target.ask(cmd="keys", presses=presses, hold_ms=50, gap_ms=50)
        time.sleep(.5)
        want = "".join(one["char"].replace("\n", "\r") for one in characters)
        note(answer.get("sent") == len(presses) and target.typed(since) == want, "every character arrives",
             "%d in %.1f s" % (len(want), time.monotonic() - begin))
        wrong = {}
        for name, expected in FUNCTION_KEYS.items():
            since = len(target.said)
            target.ask(cmd="keys", presses=[{"keys": [{"code": codes[name]}]}], hold_ms=20, gap_ms=60)
            down = [event[1] for _, event in target.events(since) if event[0] == 1 and event[2] == 1]
            if down != [expected]:
                wrong[name] = down
        note(not wrong, "%d other keys arrive" % len(FUNCTION_KEYS), json.dumps(wrong) if wrong else "")
        # Not with Delete: the guest would restart.
        since = len(target.said)
        target.ask(cmd="keys", presses=[{"mods": ["control", "option"], "keys": [{"code": codes["insert"]}]}])
        time.sleep(.2)
        order = [(event[1], event[2]) for _, event in target.events(since) if event[0] == 1 and event[2] < 2]
        note(order == [(29, 1), (56, 1), (110, 1), (110, 0), (56, 0), (29, 0)], "a chord goes down and up in order", order)

        # Let the pointer wake up first.
        target.ask(cmd="pointer", actions=[{"action": "move", "x": 7, "y": 7}])
        time.sleep(.5)
        where, wrong = {}, []
        points = [(0, 0), (1279, 799), (640, 400), (1, 1)] + [(x * 97 % 1280, x * 61 % 800) for x in range(3, 40)]
        for x, y in points:
            since = len(target.said)
            target.ask(cmd="pointer", actions=[{"action": "move", "x": x, "y": y}])
            time.sleep(.04)
            where.update({event[1]: event[2] for _, event in target.events(since) if event[0] == 3})
            got = (where.get(0, -1) * 1280 // 32768, where.get(1, -1) * 800 // 32768)
            if got != (x, y):
                wrong.append(((x, y), got))
        note(not wrong, "%d points are where they should be" % len(points), wrong[:3] if wrong else "")
        since = len(target.said)
        answer = target.ask(cmd="pointer", gap_ms=20, actions=[
            {"action": "click", "x": 5, "y": 5, "button": "right"}, {"action": "press", "button": "left"},
            {"action": "release", "button": "left"}, {"action": "scroll", "lines": 3}, {"action": "scroll", "lines": -1}])
        time.sleep(.3)
        events = target.events(since)
        keys = [(event[1], event[2]) for _, event in events if event[0] == 1]
        wheel = [event[2] for _, event in events if event[0] == 2 and event[1] == 8]
        note(answer.get("sent") == 5 and keys == [(273, 1), (273, 0), (272, 1), (272, 0)] and wheel == [-1, -1, -1, 1],
             "buttons and the wheel", "%s %s" % (keys, wheel))
        note({name for name, _ in events} == {"QEMU QEMU USB Tablet"}, "all of it from the one pointer")

        since = len(target.said)
        text = "".join(chr(33 + at % 90) for at in range(2000))
        import base64
        answer = target.ask(cmd="serial", data=base64.b64encode(text.encode()).decode())
        time.sleep(.5)
        got = "".join(one["serial"] for one in target.collect("serial", since))
        note(answer.get("sent") == 2000 and got == text, "2000 bytes go in by the serial port")

        target.ask(cmd="pause")
        paused = target.frame()
        refused = target.ask(cmd="keys", presses=presses[:1])
        status = target.ask(cmd="status")
        resumed = target.ask(cmd="resume")
        note(paused.get("ok") is True and refused.get("kind") == "paused" and status["paused"] and not resumed["paused"],
             "paused: a picture, but no keys")

        target.card.settimeout(5)
        try:
            frame = target.card.recv(2048)
        except OSError as error:
            frame = str(error).encode()
        note(guest["cards"] == [MAC] and frame[6:12] == bytes.fromhex(MAC.replace(":", "")), "its card talks to the runtime",
             "%d bytes, cards %s" % (len(frame), guest["cards"]))

        begin = time.monotonic()
        stopped = target.ask(cmd="stop")
        last, code = target.leave()
        took = time.monotonic() - begin
        note(stopped["ok"] and last["reason"] == "stop-command" and code == 0 and took < 1 and not target.qemu(),
             "stop cuts its power", "%.0f ms" % (took * 1000))
        box.uuid = guest["uuid"]
    finally:
        target.end()


def the_second_start(box):
    """goes on: the same machine, its variables, a restart and a power-off of its own"""
    variables = os.path.join(box.state, "efi-vars.fd")
    mode = os.stat(variables).st_mode & 0o777
    target = Target(box)
    try:
        _, guest = target.up()
        note(guest["uuid"] == box.uuid and mode == 0o600 and guest["cards"] == [],
             "after a cut it boots again as the same machine", "%s, no card" % guest["uuid"])
        since = len(target.said)
        target.ask(cmd="serial", data="cmVib290Cg==")  # reboot
        again = target.hears(lambda one: "ready" in one, 90, since)
        note(bool(again) and target.process.poll() is None and target.ask(cmd="status")["ok"], "a guest that restarts goes on")
        time.sleep(.5)
        target.ask(cmd="serial", data="cG93ZXJvZmYK")  # poweroff
        last, code = target.leave()
        note(last["reason"] == "guest-stopped" and code == 0 and not target.qemu(), "a guest that powers off ends it with 0")
    finally:
        target.end()


def the_ends(box):
    """ends: a closed channel, a signal, and a helper that is killed"""
    for name, act, reason in (
            ("its channel is closed", lambda one: one.process.stdin.close(), "stdin-eof"),
            ("SIGTERM", lambda one: one.process.send_signal(signal.SIGTERM), "sigterm")):
        target = Target(box)
        try:
            target.line()
            time.sleep(.3)
            act(target)
            last, code = target.leave()
            note(last["reason"] == reason and code == 0 and not target.qemu(), name)
        finally:
            target.end()
    target = Target(box)
    target.line()
    running = target.qemu()
    target.end()
    deadline = time.monotonic() + 5
    while target.qemu() and time.monotonic() < deadline:
        time.sleep(.02)
    note(len(running) == 1 and not target.qemu(), "a killed helper leaves no machine")


def main():
    words = [word for word in sys.argv[1:] if not word.startswith("-")]
    missing = [name for name in ("debugfs", "mkfs.fat", "mcopy", "sfdisk", "qemu-system-x86_64") if not shutil.which(name)]
    if not os.path.exists("/usr/lib/systemd/boot/efi/systemd-bootx64.efi"):
        missing.append("systemd-boot")
    if missing or not os.access("/dev/kvm", os.W_OK):
        print("SKIP needs KVM and %s" % ", ".join(missing or ["access to it"]))
        return 0
    lock = open(LOCK, "a", encoding="utf-8")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        print("another machine is running; waiting for %s" % LOCK, flush=True)
        fcntl.flock(lock, fcntl.LOCK_EX)
    work = tempfile.mkdtemp(prefix="target-test-", dir=os.environ.get("SYSEMBLE_VM_TEST_DIR", os.path.dirname(HELPER)))
    try:
        box = Box(work)
        subprocess.run(["bash", os.path.join(HERE, "target/make-disk.sh"), IMAGE, box.disk], check=True)
        for test in (the_first_start, the_second_start, the_ends):
            if words and not any(word in test.__doc__ for word in words):
                continue
            print("--- %s" % test.__doc__, flush=True)
            try:
                test(box)
            except Exception as error:  # noqa: BLE001: one test must not take the others with it
                note(False, test.__name__, "%s: %s" % (type(error).__name__, error))
    finally:
        if "--keep" in sys.argv:
            print("kept: %s" % work)
        else:
            shutil.rmtree(work, ignore_errors=True)
    print("SUMMARY %(PASS)d passed, %(FAIL)d failed" % RESULTS)
    return 1 if RESULTS["FAIL"] else 0


if __name__ == "__main__":
    sys.exit(main())
