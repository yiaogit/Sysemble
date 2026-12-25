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
import struct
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

    def __init__(self, box, network=False, more=(), disk=None, state=None):
        self.box = box
        self.lines, self.said = [], []
        self.news = threading.Condition()
        self.card = None
        self.state = state or box.state
        arguments = [HELPER, "serve", "--mode", "target", "--state-dir", self.state, "--name", "test",
                     "--disk", disk or box.disk, "--cpus", "2", "--memory-mb", "1024", "--display", "%dx%d" % SIZE,
                     "--control-stdin", *more]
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
        path, at, rest = os.path.join(self.state, "serial.log"), 0, b""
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
        return self.ask(cmd="frame", path=os.path.join(self.state, "frame.png"), **more)

    def qemu(self):
        found = subprocess.run(["pgrep", "-f", "guest=sysemble-target-test .*%s" % re.escape(self.state)],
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


MIB = 1 << 20
ESP = (1 * MIB, 256 * MIB)  # where make-disk.sh puts it


def image(path, begins, mib):
    with open(path, "wb") as handle:
        handle.write(begins)
        handle.truncate(mib * MIB)
    return path


def begins(path):
    with open(path, "rb") as handle:
        return handle.read(8)


def copy(source, to):
    subprocess.run(["cp", "--reflink=auto", "--sparse=always", source, to], check=True)
    return to


def starts_as(disk, offset, word, root):
    """The boot loader on this disk starts the system on `root` and says `word`."""
    entry = disk + ".entry"
    place = "%s@@%d" % (disk, offset)
    environment = {**os.environ, "MTOOLS_SKIP_CHECK": "1"}
    subprocess.run(["mcopy", "-o", "-i", place, "::loader/entries/entry.conf", entry], check=True, env=environment)
    with open(entry, encoding="utf-8") as handle:
        text = handle.read()
    with open(entry, "w", encoding="utf-8") as handle:
        handle.write(re.sub(r"root=\S+", "root=%s started=%s" % (root, word), text))
    subprocess.run(["mcopy", "-o", "-i", place, entry, "::loader/entries/entry.conf"], check=True, env=environment)
    os.unlink(entry)


def make_disc(path, source):
    """An installation disc as UEFI wants one, and nothing more: a volume
    descriptor, a boot record and a catalogue that name the system partition of
    the disk `source`. No partition table: started from a stick it does nothing."""
    first, sector = 20, 2048
    length = first * sector + ESP[1]
    volume = bytearray(sector)
    volume[0:7] = b"\x01CD001\x01"
    volume[40:72] = b"TEST-DISC".ljust(32)
    volume[80:88] = struct.pack("<I", length // sector) + struct.pack(">I", length // sector)
    volume[128:132] = struct.pack("<H", sector) + struct.pack(">H", sector)
    record = bytearray(sector)
    record[0:7] = b"\x00CD001\x01"
    record[7:30] = b"EL TORITO SPECIFICATION"
    record[71:75] = struct.pack("<I", 19)
    end = bytearray(sector)
    end[0:7] = b"\xffCD001\x01"
    catalogue = bytearray(sector)
    catalogue[0:2] = b"\x01\xef"
    catalogue[30:32] = b"\x55\xaa"
    catalogue[28:30] = struct.pack("<H", -sum(struct.unpack("<16H", catalogue[:32])) & 0xffff)
    catalogue[32:44] = struct.pack("<BBHBBHI", 0x88, 0, 0, 0xef, 0, 0, first)
    with open(source, "rb") as disk, open(path, "wb") as disc:
        disc.write(bytes(16 * sector) + volume + record + end + catalogue)
        disk.seek(ESP[0])
        for _ in range(ESP[1] // MIB):
            block = disk.read(MIB)
            if block.count(0) == MIB:
                disc.seek(MIB, os.SEEK_CUR)
            else:
                disc.write(block)
        disc.truncate(length)
    return path


def more_disks(box):
    """disks: two more, a disc and two sticks beside the main one; the power button"""
    name = lambda what: os.path.join(box.work, what)  # noqa: E731
    data, other = image(name("data-a.img"), b"DATA---A", 32), image(name("data-b.img"), b"DATA---B", 48)
    disc, stick = image(name("disc.iso"), b"THE-DISC", 8), image(name("stick.img"), b"STICK--1", 16)
    fixed = image(name("stick-ro.img"), b"STICK-RO", 24)
    target = Target(box, more=["--disc", disc, "--data-disk", data, "--usb-disk", stick, "--data-disk", other,
                               "--usb-disk-ro", fixed])
    try:
        target.up()
        since = len(target.said)
        target.ask(cmd="serial", data="ZGlza3MK")  # disks
        answer = target.hears(lambda one: "disks" in one, 60, since)
        found = answer["disks"] if answer else {}
        size = os.path.getsize(box.disk)
        virtio = {disk: one["bytes"] for disk, one in found.items() if disk.startswith("vd")}
        note(virtio == {"vda": size, "vdb": 32 * MIB, "vdc": 48 * MIB}, "the main disk is vda, the data disks vdb and vdc",
             virtio)
        usb = {one["bytes"] // MIB: one for one in found.values() if one["usb"]}
        disc_ = found.get("sr0", {})
        note(disc_.get("bytes") == 8 * MIB and sorted(usb) == [16, 24], "a disc in a drive and two sticks on USB",
             sorted(found))
        places = [usb[mib]["usb"] for mib in (16, 24) if mib in usb]
        note(places == sorted(places) and not any("." in place for place in places),
             "the sticks as they were given, and no hub in between", places)
        note([found.get(disk, {}).get("begins") for disk in ("vdb", "vdc")] == ["DATA---A", "DATA---B"]
             and [one.get("begins") for one in (disc_, usb.get(16, {}), usb.get(24, {}))]
             == ["THE-DISC", "STICK--1", "STICK-RO"],
             "each has the content of its file")
        wrote = [one["bytes"] // MIB for disk, one in found.items() if one.get("wrote") is True]
        note(sorted(wrote) == [16, 32, 48], "the guest writes to the data disks and the one stick only",
             {disk: one.get("wrote") for disk, one in found.items()})
        target.ask(cmd="pause")
        refused = target.ask(cmd="shutdown")
        target.ask(cmd="resume")
        time.sleep(3)
        note(refused.get("kind") == "paused" and target.process.poll() is None and target.ask(cmd="status")["ok"],
             "the power button is refused while it is paused, and is not made up for later", refused)
        begin = time.monotonic()
        pressed = target.ask(cmd="shutdown")
        took = time.monotonic() - begin
        last, code = target.leave()
        note(pressed["ok"] and took < 1 and last["reason"] == "guest-stopped" and code == 0 and not target.qemu(),
             "pressed: answered in %.0f ms, off after %.1f s" % (took * 1000, time.monotonic() - begin))
        note([begins(path) for path in (data, other, stick, disc, fixed)]
             == [b"WRITTEN!"] * 3 + [b"THE-DISC", b"STICK-RO"], "the files on the host are what the guest made of them")
    finally:
        target.end()


def from_a_disc(box):
    """disc: an empty main disk and a disc; then what is on the main disk comes first"""
    name = lambda what: os.path.join(box.work, what)  # noqa: E731
    system = copy(box.disk, name("system.img"))
    starts_as(system, ESP[0], "disc", "/dev/vdb2")
    disc = make_disc(name("install.iso"), system)
    subprocess.run(["mdel", "-i", "%s@@%d" % (system, ESP[0]), "::EFI/BOOT/BOOTX64.EFI"], check=True,
                   env={**os.environ, "MTOOLS_SKIP_CHECK": "1"})
    empty, state = image(name("empty.img"), b"", 1024), name("installing")
    os.mkdir(state)
    target = Target(box, more=["--data-disk", system, "--disc", disc], disk=empty, state=state)
    try:
        guest = target.hears(lambda one: "ready" in one, 90)
        note(bool(guest) and "started=disc" in guest["started"], "with nothing on the main disk the machine starts from the disc",
             "%.1f s" % (time.monotonic() - target.started) if guest else "no")
    finally:
        target.end()
    # As after an installation: the same variables, a system on the main disk.
    installed = copy(box.disk, name("installed.img"))
    starts_as(installed, ESP[0], "installed", "/dev/vda2")
    for what, more in (("without the disc", []), ("with a stick that could be started too", ["--usb-disk", "STICK"])):
        if more:
            stick = copy(box.disk, name("bootable-stick.img"))
            starts_as(stick, ESP[0], "stick", "/dev/vda2")
            more = ["--usb-disk", stick]
            state = name("with-a-stick")
            os.mkdir(state)
        target = Target(box, more=more, disk=installed, state=state)
        try:
            guest = target.hears(lambda one: "ready" in one, 90)
            said = re.findall(r"started=(\w+)", guest["started"]) if guest else []
            note(said == ["installed"], "%s the main disk starts" % what, said)
        finally:
            target.end()


def main():
    words = [word for word in sys.argv[1:] if not word.startswith("-")]
    missing = [name for name in ("debugfs", "mkfs.fat", "mcopy", "mdel", "sfdisk", "qemu-system-x86_64") if not shutil.which(name)]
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
        for test in (the_first_start, the_second_start, the_ends, more_disks, from_a_disc):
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
