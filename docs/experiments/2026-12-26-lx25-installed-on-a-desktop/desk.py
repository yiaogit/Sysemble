#!/usr/bin/env python3
"""The installed package on a real desktop (Hyprland), one step at a time.
Somebody looks at each picture before the next step; it is the user's desktop
and he has agreed to it.

  desk.py STATE STEP [ARGUMENT...]

  begin             the app in the background with a home of its own, and one
                    workspace with a display; no window yet
  window            the app started again, as by its icon: its window comes
  see NAME          a picture of the app's window and of nothing else
  picture CLASS NAME   the same of another window of the trial
  click X Y         a click in the app's window, at a place of the picture
  key KEY [HELD...] a key to the app's window
  shut [CLASS]      close a window the way the desktop does
  ask               something that waits for the user's approval
  windows           the windows that came since `begin`
  layers            what the desktop's shell shows over them
  rules             the approval rules as saved, and what became of decisions
  end               everything the trial started goes away
"""

import json
import os
import signal
import subprocess
import sys
import time

APP, CLI = "/usr/lib/sysemble/bin/Sysemble", "/usr/bin/sysemble"
CLASS = "tech.sysemble.desktop"
STATE = os.path.realpath(sys.argv[1])
MARK = os.path.join(STATE, "trial.json")
LOCK = "/run/user/%d/sysemble-vm.lock" % os.getuid()


def session():
    """The environment of the desktop, with a home of its own for the app."""
    runtime = "/run/user/%d" % os.getuid()
    said = dict(os.environ, XDG_RUNTIME_DIR=runtime, DBUS_SESSION_BUS_ADDRESS="unix:path=%s/bus" % runtime)
    shown = subprocess.run(["systemctl", "--user", "show-environment"], env=said, capture_output=True, text=True).stdout
    for line in shown.splitlines():
        name, _, value = line.partition("=")
        if name in ("WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "HYPRLAND_INSTANCE_SIGNATURE", "LANG", "PATH", "XCURSOR_THEME", "XCURSOR_SIZE"):
            said[name] = value
    said.update(SYSEMBLE_HOME=STATE, SYSEMBLE_USER_HOME=os.path.join(STATE, "home"),
                XDG_DATA_HOME=os.path.join(STATE, "data"), XDG_CACHE_HOME=os.path.join(STATE, "cache"))
    return said


ENV = session()


def run(*command, timeout=300):
    return subprocess.run(command, env=ENV, capture_output=True, text=True, timeout=timeout, cwd="/")


def hypr(what):
    return json.loads(run("hyprctl", "-j", what).stdout)


def dispatch(what, **fields):
    inside = ", ".join("%s = %s" % (key, json.dumps(value)) for key, value in fields.items())
    answer = run("hyprctl", "dispatch", "hl.dsp.%s({ %s })" % (what, inside)).stdout.strip()
    if answer != "ok":
        print("!", what, fields, answer)


def mark(**more):
    known = json.load(open(MARK)) if os.path.exists(MARK) else {}
    known.update(more)
    with open(MARK, "w") as file:
        json.dump(known, file)
    return known


def clients():
    # With the process: an address is used again once its window is gone.
    before = mark().get("before", [])
    return [c for c in hypr("clients") if [c["address"], c["pid"]] not in before]


def client(name=CLASS, title=None):
    found = [c for c in clients() if c["class"] == name and (title is None or c["title"] == title)]
    if not found:
        sys.exit("no window of %s: %s" % (name, [(c["class"], c["title"]) for c in clients()]))
    return found[0]


def app_window():
    return client(CLASS, "Sysemble")


def shoot(c, name):
    if hypr("activeworkspace")["id"] != c["workspace"]["id"]:
        sys.exit("the user is on another workspace: no picture")
    path = os.path.join(STATE, name + ".png")
    run("grim", "-s", "1", "-g", "%d,%d %dx%d" % (*c["at"], *c["size"]), path)
    print(path, c["class"], repr(c["title"]), "at", c["at"], "size", c["size"], "xwayland" if c["xwayland"] else "wayland")


def begin():
    os.makedirs(os.path.join(STATE, "repo"))
    for name in ("home/.claude", "data", "cache"):
        os.makedirs(os.path.join(STATE, name))
    with open(os.path.join(STATE, "repo/word"), "w") as file:
        file.write("from the host\n")
    lock = subprocess.Popen(["flock", "-n", LOCK, "sleep", "3600"], start_new_session=True)
    time.sleep(0.3)
    if lock.poll() is not None:
        sys.exit("another virtual machine is running")
    app = subprocess.Popen([APP, "--background"], env=ENV, stdin=subprocess.DEVNULL, stdout=open(os.path.join(STATE, "app.out"), "w"),
                           stderr=subprocess.STDOUT, start_new_session=True, cwd="/")
    mark(before=[[c["address"], c["pid"]] for c in hypr("clients")], lock=lock.pid, app=app.pid)
    begun = time.monotonic()
    image = os.path.join(STATE, "images/sysemble-vm-0.5.0/installed.json")
    while not os.path.exists(image) and time.monotonic() - begun < 300 and app.poll() is None:
        time.sleep(0.2)
    print("the image is in place after %.0f s: %s" % (time.monotonic() - begun, os.path.exists(image)))
    begun = time.monotonic()
    up = run(CLI, "env", "up", "--name", "dev", "--repo", os.path.join(STATE, "repo"), "--network", "off", "--display", "--memory-mb", "4096", "--wait=280", "--json")
    print("a workspace is up after %.0f s: %s" % (time.monotonic() - begun, up.returncode), up.stdout[:300] if up.returncode else "")


def click(x, y):
    """Where the pointer was, it goes back to."""
    c, before = app_window(), hypr("cursorpos")
    try:
        dispatch("cursor.move", x=c["at"][0] + int(x), y=c["at"][1] + int(y))
        time.sleep(0.15)
        dispatch("send_shortcut", mods="", key="mouse:272", window="address:" + c["address"])
        time.sleep(0.4)
    finally:
        dispatch("cursor.move", x=before["x"], y=before["y"])


def key(name, *held):
    window = "address:" + app_window()["address"]
    for each, state in [(h, "down") for h in held] + [(name, "down"), (name, "up")] + [(h, "up") for h in reversed(held)]:
        dispatch("send_key_state", mods="", key=each, state=state, window=window)
        time.sleep(0.03)


def ask():
    said = run(CLI, "env", "forward", "dev", "--action", "add", "--guest-port", "8000", "--json")
    print(said.returncode, (said.stdout + said.stderr)[:400])


def rules():
    try:
        print(json.load(open(os.path.join(STATE, "policy.json")))["gates"])
    except OSError:
        print("not saved yet")
    print("".join(line for line in open(os.path.join(STATE, "run/app.log")) if " gate.set" in line or "terminal" in line or "notice" in line))


def left():
    found = {}
    for entry in filter(str.isdigit, os.listdir("/proc")):
        try:
            words = open("/proc/%s/cmdline" % entry, "rb").read().decode(errors="replace")
        except OSError:
            continue
        if int(entry) != os.getpid() and "desk.py" not in words and (STATE in words or words.startswith(APP)):
            found[int(entry)] = words.replace("\0", " ")[:120]
    return found


def end():
    known = mark()
    try:
        os.kill(known["app"], signal.SIGTERM)
    except (OSError, KeyError) as error:
        print("the app was gone already:", error)
    begun = time.monotonic()
    while left() and time.monotonic() - begun < 60:
        time.sleep(0.2)
    print("gone after %.1f s; left: %s" % (time.monotonic() - begun, left()))
    try:
        os.killpg(known["lock"], signal.SIGTERM)
    except (OSError, KeyError):
        pass
    print("windows left:", [(c["class"], c["title"]) for c in clients()])


STEPS = {
    "begin": begin,
    "window": lambda: (print("second start:", run(APP).returncode), time.sleep(3), shoot(app_window(), "window")),
    "see": lambda name: shoot(app_window(), name),
    "picture": lambda name, file: shoot(client(name), file),
    "click": click,
    "key": key,
    "shut": lambda name=None: dispatch("window.close", window="address:" + (client(name) if name else app_window())["address"]),
    "ask": ask,
    "windows": lambda: [print(c["class"], repr(c["title"]), c["at"], c["size"], c["address"], c["pid"]) for c in clients()],
    "layers": lambda: print(json.dumps({m: [(l["namespace"], l["x"], l["y"], l["w"], l["h"]) for level in v["levels"].values() for l in level] for m, v in hypr("layers").items()})),
    "rules": rules,
    "end": end,
}
if __name__ == "__main__":
    STEPS[sys.argv[2]](*sys.argv[3:])
