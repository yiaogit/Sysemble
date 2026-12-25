"""LX15c: the boot menu, and ten floods each followed by thirty paced keys.
kbd2.py DIR; for each kind of keyboard a fresh start."""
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
    space = variant(kind); m = space["Machine"](kind)
    try:
        # The boot menu counts down one second; a key stops it and moves on.
        while time.monotonic() - m.started < 1.4: time.sleep(.01)
        press(m, "down"); time.sleep(.2); one = m.frame()[1]; press(m, "down"); time.sleep(.2); two = m.frame()[1]
        m.frame(f"menu-{kind.split()[0]}.png", "png")
        time.sleep(2.5); r["the menu waits"] = not any("listening" in s for _, s in m.said); r["the menu moves"] = one != two
        for k in ("up", "up", "up", "ret"): press(m, k)
        up = m.wait(lambda s: "listening" in s, 40); r["starts from the menu after s"] = up and round(up[0], 1)
        if not up: continue
        time.sleep(1); right = []; alone = []
        for n in range(10):
            for c in letters * 3: m.key(c, True); m.key(c, False)
            time.sleep(.6); since = len(m.said); time.sleep(.8); alone.append(len(typed(m, since)))
            since = len(m.said)
            for c in letters: press(m, c, .05, .03)
            time.sleep(.3); right.append(sum(a in typed(m, since) for a in letters))
        r["of 30 paced keys after a flood"] = right; r["typed by itself after a flood"] = alone
        if right[-1] < 30:
            release_all(m); time.sleep(.3); since = len(m.said)
            for c in letters: press(m, c, .05, .03)
            time.sleep(.3); r["after releasing every key"] = sum(a in typed(m, since) for a in letters)
    finally:
        m.end(); print(kind, json.dumps(r, ensure_ascii=False), flush=True)
json.dump(out, open("kbd2.json", "w"), indent=1)
