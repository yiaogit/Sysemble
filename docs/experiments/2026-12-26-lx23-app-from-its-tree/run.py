#!/usr/bin/env python3
"""The app of the Linux package from its tree, on a virtual screen: started by
the command line, started twice, its window closed and brought back, a notice
and a click on it, ended. No machine is started; the user's home is an empty
directory, the session bus and the notification service are the trial's own.

  run.py TREE OUT        TREE as package-linux.sh makes it; `/`: the package
                         that is installed
"""

import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

failed = []


def check(good, what, detail=""):
    print("%s: %s%s" % ("PASS" if good else "FAIL", what, " - %s" % (detail,) if detail != "" else ""), flush=True)
    if not good:
        failed.append(what)
    return good


def until(condition, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        got = condition()
        if got:
            return got
        time.sleep(0.1)
    return condition()


def stand_in_image(state):
    """Enough of a base image for a request to get as far as the approval."""
    image = os.path.join(state, "images/sysemble-vm-0.5.0")
    os.makedirs(image)
    for name in ("vmlinuz", "initrd.img", "disk.img"):
        with open(os.path.join(image, name), "w") as file:
            file.write("x")
    with open(os.path.join(image, "sysemble-vm.json"), "w") as file:
        json.dump({"schema": 1, "name": "sysemble-vm", "version": "0.5.0", "ref": "sysemble-vm:0.5.0", "arch": "x86_64",
                   "disk": {"path": "disk.img", "sha256": "0" * 64, "size_bytes": 1},
                   "dev": {"modes": ["env"], "ssh": {"port": 22, "user": "dev"}}}, file)


def main(tree, out):
    os.makedirs(out, exist_ok=True)
    tree = os.path.realpath(tree)
    # A copy somewhere else, with a space in its name: the place does not count.
    base = tempfile.mkdtemp(prefix="lx23-")
    place = tree
    if tree != "/":
        place = os.path.join(base, "a place")
        shutil.copytree(os.path.join(tree, "usr"), os.path.join(place, "usr"), symlinks=True)
    app, cli = os.path.join(place, "usr/lib/sysemble/bin/Sysemble"), os.path.join(place, "usr/bin/sysemble")
    home = os.path.join(base, "home")
    os.makedirs(os.path.join(home, ".claude"))
    os.makedirs(os.path.join(base, "run"), mode=0o700)
    number = next(n for n in range(60, 99) if not os.path.exists("/tmp/.X11-unix/X%d" % n))
    screen = subprocess.Popen(["Xvfb", ":%d" % number, "-screen", "0", "1400x1000x24", "-nolisten", "tcp"], stderr=subprocess.DEVNULL)
    until(lambda: os.path.exists("/tmp/.X11-unix/X%d" % number))
    state = os.path.join(base, "state")
    stand_in_image(state)
    # A file that nobody vouches for: every gate is on.
    with open(os.path.join(state, "policy.json"), "w") as file:
        file.write("{}")
    bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    address = bus.stdout.readline().strip()
    environment = {"HOME": home, "PATH": os.environ["PATH"], "DISPLAY": ":%d" % number, "XDG_RUNTIME_DIR": os.path.join(base, "run"),
                   "LANG": "C.UTF-8", "SYSEMBLE_HOME": state, "SYSEMBLE_CONNECT_TIMEOUT": "40", "DBUS_SESSION_BUS_ADDRESS": address,
                   # What a caller may have and the app must not get.
                   "SYSEMBLE_TEST_HELPER": "/bin/false", "LIBGL_ALWAYS_SOFTWARE": "1"}
    manager = subprocess.Popen(["openbox"], env=environment, stderr=subprocess.DEVNULL)
    said = os.path.join(base, "said")
    here = os.path.dirname(os.path.abspath(__file__))
    service = subprocess.Popen([os.environ.get("PYTHON_DBUS", "/usr/bin/python3"), os.path.join(here, "notices.py"), said], env=environment)
    check(until(lambda: os.path.exists(said)), "the notification service of the trial is there")

    def run(*command):
        return subprocess.run(command, env=environment, capture_output=True, text=True, timeout=60)

    def processes():
        found = []
        for entry in filter(str.isdigit, os.listdir("/proc")):
            try:
                if os.readlink("/proc/%s/exe" % entry) == app:
                    found.append(int(entry))
            except OSError:
                pass
        return sorted(found)

    def windows():
        return run("xdotool", "search", "--onlyvisible", "--name", "^Sysemble$").stdout.split()

    try:
        begun = time.monotonic()
        answer = run(cli, "env", "list", "--json")
        check(answer.returncode == 0 and json.loads(answer.stdout)["data"]["envs"] == [], "the command line starts the app and gets its answer",
              "%.1f s %s" % (time.monotonic() - begun, (answer.stdout + answer.stderr)[:300]))
        first = processes()
        if not check(len(first) == 1, "one app runs", first):
            return
        about = open("/proc/%d/environ" % first[0], "rb").read().decode().split("\0")
        check(not any(entry.startswith(("SYSEMBLE_TEST_HELPER", "LIBGL")) for entry in about), "it has nothing of the caller's that it should not have",
              sorted(entry.split("=")[0] for entry in about if entry))
        check(os.getsid(first[0]) == first[0], "it has a session of its own")
        time.sleep(2)
        check(windows() == [], "and no window: it was started in the background", windows())
        doctor = run(cli, "doctor", "--json")
        parts = json.dumps(json.loads(doctor.stdout), ensure_ascii=False)
        check(os.path.join(place, "usr/lib/sysemble/Helpers/sysemble-vm") in parts, "the helper is the tree's", re.findall(r'[^"]*sysemble-vm[^"]*', parts)[:3])
        skill = os.path.join(home, ".claude/skills/sysemble/SKILL.md")
        check(until(lambda: os.path.exists(skill), 10), "the entry skill is where the user's agent looks")
        check(not os.path.lexists(os.path.join(home, ".local/bin/sysemble")), "no link in the home: the package has one")

        second = subprocess.run([app], env=environment, capture_output=True, text=True, timeout=60)
        shown = until(windows, 20)
        check(second.returncode == 0 and shown and processes() == first, "started once more, the first one shows its window", (second.returncode, shown, processes()))
        time.sleep(6)
        subprocess.run(["import", "-window", "root", os.path.join(out, "window.png")], env=environment)
        klass = run("xprop", "-id", shown[0], "WM_CLASS").stdout if shown else ""
        check("tech.sysemble.desktop" in klass, "the window is named as the desktop entry says", klass.strip())
        run("xdotool", "key", "alt+F4")
        check(until(lambda: not windows(), 10), "the window is closed")
        time.sleep(1)
        check(processes() == first and run(cli, "env", "list").returncode == 0, "and the app goes on")

        # The network of a workspace waits for the user, with every gate on.
        asked = run(cli, "env", "up", "--name", "dev", "--repo-mode", "none", "--network", "on", "--json")
        check("SYSEMBLE_APPROVAL_REQUIRED" in asked.stdout, "a request waits for the user", asked.stdout[:200])
        notes = until(lambda: open(said).read().splitlines(), 10)
        note = json.loads(notes[0]) if notes else {}
        check(len(notes) == 1 and note["entry"] == "tech.sysemble.desktop" and "dev" in note["body"] and note["actions"] == ["default", ""],
              "the desktop is told, once", notes)
        check(windows() == [], "and no window comes by itself")
        open(said + ".click", "w").close()
        check(until(windows, 20), "a click on the notice brings the window")
        time.sleep(6)
        subprocess.run(["import", "-window", "root", os.path.join(out, "clicked.png")], env=environment)
        run(cli, "env", "up", "--name", "two", "--repo-mode", "none", "--network", "on", "--json")
        time.sleep(5)
        check(len(open(said).read().splitlines()) == 1, "with the window in front there is no notice: the page says it", open(said).read())
        run("xdotool", "key", "alt+F4")
        check(until(lambda: not windows(), 10), "closed again")
        subprocess.run([app], env=environment, capture_output=True, timeout=60)
        check(until(windows, 20), "it comes back when the app is started again")
        # Its menu is the way to end the app: Sysemble, and there the last line.
        time.sleep(3)
        run("xdotool", "mousemove", "--window", windows()[0], "35", "12", "click", "1")
        time.sleep(1)
        subprocess.run(["import", "-window", "root", os.path.join(out, "menu.png")], env=environment)
        run("xdotool", "key", "Up", "Return")
        check(until(lambda: not processes(), 20), "it ends from the menu of a window that came back")
        check(run(cli, "env", "list").returncode == 0, "the command line starts it again")
        first = processes()
        os.kill(first[0], signal.SIGTERM)
        check(until(lambda: not processes(), 20), "it ends when it is told to")
        left = [name for name in os.listdir(os.path.join(base, "state/run"))] if os.path.isdir(os.path.join(base, "state/run")) else []
        check(not any(name.endswith(".sock") for name in left), "and leaves no socket", left)
    finally:
        for pid in processes():
            os.kill(pid, signal.SIGKILL)
        service.kill()
        bus.kill()
        manager.kill()
        screen.kill()
        shutil.rmtree(base, ignore_errors=True)


if __name__ == "__main__":
    main(*sys.argv[1:3])
    print("FAILED: " + ", ".join(failed) if failed else "all passed")
    sys.exit(bool(failed))
