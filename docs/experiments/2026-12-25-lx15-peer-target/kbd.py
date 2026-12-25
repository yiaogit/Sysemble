"""LX15b: keys typed while the guest does not listen yet, and what helps.
kbd.py DIR; for each kind of keyboard a fresh start."""
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
source = open(here + "/run.py").read().split('note("firmware", firmware())\n')
W, H = 1280, 800
def variant(kind):
    head = source[0]
    if kind == "ps2": head = head.replace('"-device", "usb-kbd,bus=usb.0", ', "")
    if kind == "usb only": head = head.replace("vmport=off", "vmport=off,i8042=off")
    if kind == "virtio": head = head.replace('"-device", "usb-kbd,bus=usb.0", ', '"-device", "virtio-keyboard-pci", ').replace("vmport=off", "vmport=off,i8042=off")
    space = {"__file__": here + "/run.py", "sys": sys}
    exec(compile(head.replace("def __init__", "def __init__", 1), "run-head", "exec"), space)
    space["running"] = []
    return space
qcode = {int(k): v for k, v in json.load(open(here + "/mac-to-qcode.json")).items()}
letters = "abcdefghijklmnopqrstuvwxyz0123"
out = {}
def press(m, k, hold=.05, gap=.05): m.key(k, True); time.sleep(hold); m.key(k, False); time.sleep(gap)
def typed(m, since): return "".join(s["typed"] for _, s in m.said[since:] if "typed" in s)
def alive(m, tries=5):
    for n in range(tries):
        since = len(m.said); press(m, "q"); time.sleep(.1)
        if "q" in typed(m, since): return n + 1
    return 0
def release_all(m):
    for i, k in enumerate(sorted(set(qcode.values()))): m.key(k, False); time.sleep(.02)
os.chdir(sys.argv[1])
for kind in ("usb only", "ps2", "virtio"):
    r = out[kind] = {}
    try:
        space = variant(kind); m = space["Machine"](kind)
    except SystemExit as e: r["start"] = str(e)[-300:]; print(kind, r); continue
    try:
        # Thirty keys at the runtime's pace, from the first moment on.
        while time.monotonic() - m.started < 2.3: time.sleep(.01)
        for c in letters:
            press(m, c)
        up = m.wait(lambda s: "listening" in s, 60); r["up"] = up and up[0]; time.sleep(1)
        r["devices"] = [s["device"] for _, s in m.said if "device" in s and "eyboard" in s["device"]]
        r["typed while it booted, arrives"] = typed(m, 0)[:60]
        r["then a q arrives at try (0: never)"] = alive(m)
        if not r["then a q arrives at try (0: never)"]:
            release_all(m); r["after releasing every key"] = alive(m)
        # A flood when it listens.
        for c in letters * 3: m.key(c, True); m.key(c, False)
        time.sleep(1); r["after a flood"] = alive(m)
        if not r["after a flood"]: release_all(m); r["then after releasing every key"] = alive(m)
        since = len(m.said); time.sleep(2); r["a key goes on by itself"] = typed(m, since)[:40]
        # Paced as the runtime does.
        since = len(m.said)
        for c in letters: press(m, c)
        time.sleep(.5); r["paced afterwards is right"] = typed(m, since) == letters
    finally:
        m.end()
    print(kind, json.dumps(r, ensure_ascii=False), flush=True)
json.dump(out, open("kbd.json", "w"), indent=1)
