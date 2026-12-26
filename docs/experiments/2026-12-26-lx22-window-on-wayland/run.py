#!/usr/bin/env python3
"""A real workspace in a real window on the user's own desktop: the helper, the
window program and the image as they are; the hands are the user's. What the
guest's keyboard and pointer say is written down in the guest (evdev), what
Hyprland makes of the window is asked every half second.

  run.py OUT          SYSEMBLE_VM_HELPER, SYSEMBLE_VM_IMAGE_DIR and LX22_PROGRAM
                      name the helper, the image and the window program

First the window is the user's until the user closes it, or for ten minutes.
Then it comes up once more by itself, in full screen and out of it.
"""

import json
import os
import shutil
import subprocess
import sys
import threading
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../../engine/vm/linux/tests"))
import control_test as base  # noqa: E402

PATIENCE = int(os.environ.get("LX22_PATIENCE", 600))
RECORDER = r'''
import fcntl, glob, os, select, struct, sys, time
size = struct.calcsize("llHHi")
files = {}
for path in sorted(glob.glob("/dev/input/event*")):
    handle = os.open(path, os.O_RDONLY)
    name = fcntl.ioctl(handle, 0x80004506 | 64 << 16, bytes(64)).split(b"\0")[0].decode()
    files[handle] = name
print("devices", list(files.values()), flush=True)
while True:
    for handle in select.select(list(files), [], [])[0]:
        data = os.read(handle, size * 64)
        for at in range(0, len(data), size):
            _, _, kind, code, value = struct.unpack("llHHi", data[at:at + size])
            if kind:
                print("%.3f" % time.time(), files[handle].replace(" ", "_"), kind, code, value, flush=True)
'''


def hyprland(out, stop):
    """What the desktop says about the window, whenever it says something else."""
    last = None
    while not stop.wait(0.5):
        try:
            text = subprocess.run(["hyprctl", "-j", "clients"], capture_output=True, text=True, timeout=5).stdout
            found = [client for client in json.loads(text) if client.get("class") == "tech.sysemble.desktop"]
        except (OSError, ValueError, subprocess.TimeoutExpired):
            continue
        now = [{key: client.get(key) for key in ("title", "size", "at", "floating", "fullscreen", "xwayland", "mapped", "focusHistoryID")}
               for client in found]
        if now != last:
            out.write(json.dumps({"t": time.time(), "windows": now}, ensure_ascii=False) + "\n")
            out.flush()
            last = now


def main(directory):
    os.makedirs(directory, exist_ok=True)
    log = open(os.path.join(directory, "events.jsonl"), "w", encoding="utf-8")

    def note(**what):
        what = {"t": time.time(), **what}
        log.write(json.dumps(what, ensure_ascii=False) + "\n")
        log.flush()
        print(json.dumps(what, ensure_ascii=False)[:300], flush=True)

    driver = base.Driver()
    stop = threading.Event()
    try:
        arguments = ("--display", "1280x800", "--window-program", os.environ["LX22_PROGRAM"])
        with driver.helper("lx22", extra_args=arguments) as helper:
            note(ready=True, ip=helper.ip)
            guest = helper.guest
            guest.ssh("cat > /tmp/recorder.py <<'END'\n%s\nEND" % RECORDER, check_rc=True)
            recorded = open(os.path.join(directory, "guest.txt"), "w", encoding="utf-8")
            recorder = subprocess.Popen(guest.arguments() + ["sudo python3 -u /tmp/recorder.py"], stdin=subprocess.DEVNULL,
                                        stdout=recorded, stderr=subprocess.STDOUT, env={**os.environ, "SHELL": "/bin/sh"})
            until = time.time() + 40
            while time.time() < until and guest.ssh("pgrep -x xfce4-session >/dev/null && pgrep -f xfce4-terminal >/dev/null").returncode:
                time.sleep(0.5)
            time.sleep(3)
            desktop = threading.Thread(target=hyprland, args=(open(os.path.join(directory, "hyprland.jsonl"), "w", encoding="utf-8"), stop))
            desktop.start()
            number = 0

            def ask(action, **more):
                """The command, and everything up to its answer."""
                nonlocal number
                number += 1
                command = {"cmd": "window", "id": number, "action": action, "cause": "app", **more}
                begun = time.time()
                helper.proc.stdin.write(json.dumps(command) + "\n")
                while True:
                    line = helper.read_object(15)
                    note(helper=line, ms=round((time.time() - begun) * 1000))
                    if line.get("cmd") == "window":
                        return line

            def picture(name):
                """The guest's screen as the helper sees it."""
                path = os.path.join(helper.state_dir, name)
                helper.proc.stdin.write(json.dumps({"cmd": "frame", "path": path}) + "\n")
                line = helper.read_object(15)
                while line.get("cmd") != "frame":
                    note(helper=line)
                    line = helper.read_object(15)
                note(helper=line)
                if os.path.exists(path):
                    shutil.copy(path, directory)

            picture("before.png")
            show = {"title": "lx22", "lang": "zh"}
            if ask("open", **show)["ok"]:
                until = time.time() + PATIENCE
                while time.time() < until:
                    try:
                        line = helper.read_object(1)
                    except AssertionError:
                        continue
                    note(helper=line)
                    if line.get("kind") == "close":
                        break
                else:
                    ask("close")
                time.sleep(2)
                ask("open", fullscreen=True, **show)
                time.sleep(3)
                ask("open", fullscreen=False, **show)
                time.sleep(2)
                ask("close")
            picture("after.png")
            typed = guest.ssh("cat /home/dev/typed.txt 2>/dev/null").stdout
            note(typed=typed)
            stop.set()
            desktop.join()
            recorder.kill()
            recorder.wait()
            with open(os.path.join(directory, "window.log"), "w", encoding="utf-8") as handle:
                handle.write(base.read_text(os.path.join(helper.state_dir, "logs/window.log")))
            with open(os.path.join(directory, "helper.log"), "w", encoding="utf-8") as handle:
                handle.write(base.read_text(helper.stderr_path))
    finally:
        stop.set()
        note(left_behind=len(driver.close()))


if __name__ == "__main__":
    main(sys.argv[1])
