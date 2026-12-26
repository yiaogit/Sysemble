#!/usr/bin/env python3
"""The hands, where nobody lends theirs: Hyprland itself sends the keys and
moves the pointer, to the one window of the trial and to no other.

  hands.py OUT STEP...      steps: keys, pointer, clipboard, fullscreen, close

The clipboard is the user's: what was in it goes back afterwards, and it is
left alone when that is not text.
"""

import json
import os
import subprocess
import sys
import time

CLASS = "tech.sysemble.desktop"
OUT = sys.argv[1]


def run(*command, **more):
    return subprocess.run(command, capture_output=True, text=True, timeout=10, **more)


def dispatch(what, **fields):
    inside = ", ".join('%s = %s' % (key, json.dumps(value)) for key, value in fields.items())
    answer = run("hyprctl", "dispatch", "hl.dsp.%s({ %s })" % (what, inside)).stdout.strip()
    if answer != "ok":
        print("!", what, fields, answer)


def client():
    found = [c for c in json.loads(run("hyprctl", "-j", "clients").stdout) if c["class"] == CLASS]
    if not found:
        sys.exit("the window is not there")
    return found[0]


WINDOW = "address:" + client()["address"]


def state(key, down):
    dispatch("send_key_state", mods="", key=key, state="down" if down else "up", window=WINDOW)
    time.sleep(0.02)


def press(key, *held):
    for each in held:
        state(each, True)
    state(key, True)
    state(key, False)
    for each in reversed(held):
        state(each, False)


NAMES = {" ": "space", "-": "minus", ".": "period", "/": "slash", "'": "apostrophe", "\n": "Return", "~": ("grave",), "!": ("1",),
         "@": ("2",), "#": ("3",), ">": ("period",), ":": ("semicolon",), '"': ("apostrophe",), "|": ("backslash",), "_": ("minus",)}


def write(text):
    for sign in text:
        name = NAMES.get(sign, (sign.lower(),) if sign.isupper() else sign)
        press(name[0], "Shift_L") if isinstance(name, tuple) else press(name)


def heard(since):
    lines = open(os.path.join(OUT, "guest.txt")).read().splitlines()[since:]
    return [line.split() for line in lines]


def count():
    return len(open(os.path.join(OUT, "guest.txt")).read().splitlines())


def picture(name):
    c = client()
    run("grim", "-g", "%d,%d %dx%d" % (*c["at"], *c["size"]), os.path.join(OUT, name))


def keys():
    write("echo 'hello ABC 123 !@#' > ~/typed.txt\n")
    since = count()
    for key in ("Up", "Down", "Left", "Right", "Home", "End", "Prior", "Next", "Insert", "Delete", "F1", "Tab", "Escape", "KP_Enter", "Menu"):
        press(key)
    press("c", "Control_L")
    for key in ("Alt_R", "Control_R", "Super_L"):
        press(key)
    time.sleep(0.3)
    print("codes down:", [line[3] for line in heard(since) if line[2] == "1" and line[4] == "1"])
    print("codes left down:", {line[3] for line in heard(1) if line[2] == "1" and line[4] == "1"}
          - {line[3] for line in heard(1) if line[2] == "1" and line[4] == "0"})
    picture("keys.png")


def pointer():
    """Hyprland tells a window where the pointer is only when something happens
    there: each spot is clicked."""
    before = json.loads(run("hyprctl", "-j", "cursorpos").stdout)
    (x0, y0), (wide, high) = client()["at"], client()["size"]
    try:
        for x, y in ((0.86, 0.32), (0.78, 0.54), (0.86, 0.71), (0.08, 0.24)):
            since, x, y = count(), round(x0 + x * wide), round(y0 + y * high)
            dispatch("cursor.move", x=x, y=y)
            time.sleep(0.15)
            dispatch("send_shortcut", mods="", key="mouse:272", window=WINDOW)
            time.sleep(0.5)
            at = {line[3]: int(line[4]) for line in heard(since) if line[2] == "3"}
            print("a click at", (x, y), "is in the guest at", [round(at.get(axis, -1) * size / 32768) for axis, size in (("0", 1280), ("1", 800))])
        picture("pointer.png")
    finally:
        dispatch("cursor.move", x=before["x"], y=before["y"])


def clipboard():
    kinds = run("wl-paste", "--list-types").stdout.split()
    if any(not kind.startswith("text/") and kind not in ("TEXT", "STRING", "UTF8_STRING", "SAVE_TARGETS", "TARGETS", "TIMESTAMP", "MULTIPLE") for kind in kinds):
        sys.exit("something other than text is in the clipboard: left alone")
    kept = subprocess.run(["wl-paste", "-n"], capture_output=True, timeout=10).stdout if kinds else None
    text = "# typed: ~`!@#$%^&*()_+-={}[]|\\:;\"'<>,.?/ The quick brown fox 0123456789"
    try:
        subprocess.run(["wl-copy", "--", text], timeout=10, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.3)
        since = count()
        press("v", "Control_L", "Alt_L")
        time.sleep(4)
        print("keys heard:", sum(1 for line in heard(since) if line[2] == "1" and line[4] == "1"), "for", len(text), "characters")
        picture("clipboard.png")
        press("Return")
    finally:
        # What was there before goes back.
        if kept is None:
            subprocess.run(["wl-copy", "--clear"], timeout=10, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        else:
            subprocess.run(["wl-copy"], input=kept, timeout=10, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def fullscreen():
    for name in ("in", "out"):
        press("f", "Control_L", "Alt_L")
        time.sleep(1.2)
        c = client()
        print("full screen", name, c["fullscreen"], c["size"], c["at"])
        if name == "in":
            picture("fullscreen.png")


def close():
    dispatch("window.close", window=WINDOW)


for step in sys.argv[2:]:
    print("--", step)
    {"keys": keys, "pointer": pointer, "clipboard": clipboard, "fullscreen": fullscreen, "close": close}[step]()
