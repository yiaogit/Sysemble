"""LX15: one peer target as the Linux helper would start it. run.py DIR
DIR has disk.img; results go to DIR/result.json and DIR/*.png."""
import hashlib, json, os, re, shutil, signal, socket, struct, subprocess, sys, threading, time

here = os.path.dirname(os.path.abspath(__file__)); work = os.path.abspath(sys.argv[1]); os.chdir(work)
W, H = 1280, 800
result = {}
def note(name, value): result[name] = value; print(name, "=", json.dumps(value, ensure_ascii=False)[:400], flush=True)

def firmware():
    """The first of the distribution's own descriptions that fits."""
    d = "/usr/share/qemu/firmware"
    for f in sorted(os.listdir(d)):
        j = json.load(open(f"{d}/{f}"))
        if "uefi" not in j["interface-types"] or j["mapping"].get("device") != "flash": continue
        if any(x in j["features"] for x in ("requires-smm", "secure-boot")): continue
        if not any(t["architecture"] == "x86_64" and any(m.startswith("pc-q35") for m in t["machines"]) for t in j["targets"]): continue
        return f, j["mapping"]["executable"], j["mapping"]["nvram-template"]

class Machine:
    def __init__(self, name, extra=()):
        self.name = name; self.said = []; self.frames = []
        self.events = []; self.answers = {}; self.n = 0; self.cond = threading.Condition()
        for s in ("qmp", "serial", "tell"):
            if os.path.exists(s + ".sock"): os.unlink(s + ".sock")
        f, code, template = firmware(); self.firmware = f
        if not os.path.exists("efi-vars.fd"): shutil.copy(template["filename"], "efi-vars.fd"); os.chmod("efi-vars.fd", 0o600)
        self.started = time.monotonic()
        self.p = subprocess.Popen(["qemu-system-x86_64", "-nodefaults", "-no-user-config", "-display", "none",
            "-machine", "q35,accel=kvm,smm=off,vmport=off", "-cpu", "host", "-smp", "2", "-m", "2048",
            "-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
            "-blockdev", json.dumps({"driver": "file", "node-name": "code", "filename": code["filename"], "read-only": True}),
            "-blockdev", json.dumps({"driver": "raw", "node-name": "pflash0", "file": "code", "read-only": True}),
            "-blockdev", json.dumps({"driver": "file", "node-name": "vars", "filename": "efi-vars.fd"}),
            "-blockdev", json.dumps({"driver": "raw", "node-name": "pflash1", "file": "vars"}),
            "-machine", "pflash0=pflash0,pflash1=pflash1",
            "-blockdev", json.dumps({"driver": "file", "node-name": "f0", "filename": "disk.img", "discard": "unmap"}),
            "-blockdev", json.dumps({"driver": "raw", "node-name": "d0", "file": "f0", "discard": "unmap"}),
            "-device", "virtio-blk-pci,drive=d0,bootindex=1",
            "-device", f"bochs-display,xres={W},yres={H}",
            "-device", "qemu-xhci,id=usb", "-device", "usb-kbd,bus=usb.0", "-device", "usb-tablet,bus=usb.0",
            "-device", "virtio-serial-pci", "-chardev", "socket,id=s,path=serial.sock,server=on,wait=off,logfile=serial.log,logappend=off",
            "-device", "virtconsole,chardev=s", "-chardev", "socket,id=t,path=tell.sock,server=on,wait=off,logfile=tell.log,logappend=off", "-device", "virtconsole,chardev=t", "-device", "virtio-rng-pci",
            "-qmp", "unix:qmp.sock,server=on,wait=off", *extra], stderr=open("qemu.err", "ab"))
        running.append(self.p)
        self.q = self.dial("qmp.sock"); self.r = self.q.makefile("rb"); self.r.readline()
        threading.Thread(target=self.listen, daemon=True).start(); self.do("qmp_capabilities")
        self.s = self.dial("tell.sock"); threading.Thread(target=self.hear, daemon=True).start()
    def dial(self, path):
        for _ in range(500):
            try: s = socket.socket(socket.AF_UNIX); s.connect(path); return s
            except OSError: time.sleep(.01)
        raise SystemExit("no " + path + ": " + open("qemu.err").read())
    def listen(self):
        for line in self.r:
            m = json.loads(line)
            with self.cond:
                (self.events.append((round(time.monotonic() - self.started, 3), m)) if "event" in m else self.answers.__setitem__(m.get("id"), m)); self.cond.notify_all()
    def do(self, command, **arguments):
        with self.cond: self.n += 1; n = self.n
        self.q.sendall(json.dumps({"execute": command, "arguments": arguments, "id": n}).encode())
        with self.cond:
            if not self.cond.wait_for(lambda: n in self.answers, 15): return {"error": "no answer"}
            return self.answers.pop(n)
    def hear(self):
        text = b""
        while True:
            got = self.s.recv(65536)
            if not got: return
            text += got
            *lines, text = text.split(b"\n")
            for line in lines:
                at = line.find(b"@LX15 ")
                if at >= 0:
                    try: said = json.loads(line[at + 6:])
                    except ValueError: continue
                    with self.cond: self.said.append((round(time.monotonic() - self.started, 3), said)); self.cond.notify_all()
    def wait(self, what, timeout=60, since=0):
        with self.cond:
            f = lambda: next((s for s in self.said[since:] if what(s[1])), None)
            self.cond.wait_for(f, timeout); return f()
    def frame(self, path="now.ppm", form=None):
        t = time.monotonic(); a = self.do("screendump", filename=os.path.join(work, path), **({"format": form} if form else {}))
        ms = (time.monotonic() - t) * 1000
        if "error" in a: return None, a["error"], ms
        data = open(path, "rb").read()
        size = tuple(map(int, data.split(b"\n", 2)[1].split())) if form is None else struct.unpack(">II", data[16:24])
        return size, hashlib.sha256(data).hexdigest()[:12], ms
    def key(self, name, down): return self.do("input-send-event", events=[{"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": name}}}])
    def end(self): self.p.send_signal(signal.SIGKILL); self.p.wait()

note("firmware", firmware())
import atexit; running = []; atexit.register(lambda: [q.kill() for q in running])
m = Machine("first")
# 1. The picture from the first moment until the guest is up.
last = None; seen = []
while time.monotonic() - m.started < 40:
    size, digest, ms = m.frame()
    if (size, digest) != last:
        seen.append((round(time.monotonic() - m.started, 2), size, digest)); last = (size, digest)
        if len(seen) <= 4: m.frame(f"boot-{len(seen)}.png", "png")
    if m.wait(lambda s: "listening" in s, .02): break
note("pictures", seen[:6] + seen[-2:]); note("sizes", sorted({str(s[1]) for s in seen}))
note("ready", m.wait(lambda s: "ready" in s, 1)); note("devices", [s for _, s in m.said if "device" in s])
time.sleep(1); note("frame", m.frame("ready.png", "png")); times = sorted(m.frame("t.png", "png")[2] for _ in range(20)); note("png ms median,max", [round(times[10], 1), round(times[-1], 1)])
times = sorted(m.frame("t.ppm")[2] for _ in range(20)); note("ppm ms median,max", [round(times[10], 1), round(times[-1], 1)])
note("same picture, same bytes", len({m.frame("t.png", "png")[1] for _ in range(5)}))

# 2. Every character, by the codes the runtime sends.
qcode = {int(k): v for k, v in json.load(open(here + "/mac-to-qcode.json")).items()}
entries = json.load(open(os.environ.get("KEYMAP", here + "/us-ascii.json")))["entries"]
def typed(since): return "".join(s["typed"] for _, s in m.said[since:] if "typed" in s)
def type_all(hold, step, gap):
    since = len(m.said); t = time.monotonic()
    for e in entries:
        if e["shift"]: m.key("shift", True); time.sleep(step)
        m.key(qcode[e["mac_key_code"]], True); time.sleep(hold); m.key(qcode[e["mac_key_code"]], False)
        if e["shift"]: time.sleep(step); m.key("shift", False)
        time.sleep(gap)
    took = time.monotonic() - t; time.sleep(.7)
    want = "".join(e["char"].replace("\n", "\r") for e in entries); got = typed(since)
    return {"right": got == want, "wanted": len(want), "got": len(got), "seconds": round(took, 1), **({} if got == want else {"text": got})}
note("typed, as the runtime paces it", type_all(.05, .03, .05))
named = {}
for code, name in qcode.items():
    if code <= 50: continue
    since = len(m.said); m.key(name, True); time.sleep(.03); m.key(name, False); time.sleep(.08)
    named[name] = [e[1] for _, s in m.said[since:] if "ev" in s for e in s["ev"] if e[0] == 1 and e[2] == 1]
note("named keys", named)
for mod in ("ctrl", "alt", "meta_l"):
    since = len(m.said); m.key(mod, True); time.sleep(.03); m.key(mod, False); time.sleep(.08)
    named[mod] = [e[1] for _, s in m.said[since:] if "ev" in s for e in s["ev"] if e[0] == 1 and e[2] == 1]
note("modifiers", {k: named[k] for k in ("ctrl", "alt", "meta_l") if k in named})

# 3. The pointer: where a pixel lands.
def at(x, y): return [{"type": "abs", "data": {"axis": a, "value": v}} for a, v in (("x", ((2 * x + 1) * 32768) // (2 * W)), ("y", ((2 * y + 1) * 32768) // (2 * H)))]
m.do("input-send-event", events=at(5, 5)); t0 = time.monotonic(); n0 = len(m.said); first = m.wait(lambda s: "ev" in s and any(e[0] == 3 for e in s["ev"]), 5, n0); note("first move arrives after ms", round((time.monotonic() - t0) * 1000)); wrong = []; since = len(m.said); points = [(0, 0), (W - 1, H - 1), (640, 400), (1, 1), (13, 799), (1279, 0), (333, 777)] + [(x * 97 % W, x * 61 % H) for x in range(60)]
def last_abs():
    where = {}
    for _, s in m.said:
        for e in s.get("ev", []):
            if e[0] == 3 and e[1] in (0, 1): where[e[1]] = e[2]
    return where
rng = next(s["abs"] for _, s in m.said if "device" in s and s["abs"])
for x, y in points:
    m.do("input-send-event", events=at(x, y)); time.sleep(.03); w = last_abs()
    got = [w.get(a, -1) * n // (rng[str(a)][1] - rng[str(a)][0] + 1) for a, n in ((0, W), (1, H))]
    if got != [x, y]: wrong.append([[x, y], got])
note("pointer", {"range": rng, "points": len(points), "wrong": wrong[:5], "n wrong": len(wrong)})
def press(b, down): return m.do("input-send-event", events=[{"type": "btn", "data": {"button": b, "down": down}}])
got = {}
for b in ("left", "right", "middle", "wheel-up", "wheel-down"):
    since = len(m.said); press(b, True); time.sleep(.02); press(b, False); time.sleep(.08)
    got[b] = [e for _, s in m.said[since:] if "ev" in s for e in s["ev"]]
note("buttons", got)

# How fast is too fast, and how the keyboard is afterwards.
for hold, step, gap in ((.02, .02, .02), (.01, .01, .01), (.005, .005, .005), (.002, 0, .002), (0, 0, 0)):
    note(f"typed {hold}/{step}/{gap}", type_all(hold, step, gap))
    t = time.monotonic(); n = 0
    while time.monotonic() - t < 20:
        since = len(m.said); m.key("a", True); time.sleep(.05); m.key("a", False); time.sleep(.15); n += 1
        if typed(since) == "a": break
    note(f"after {hold}: an a arrives at try", [n, round(time.monotonic() - t, 1)])
# 4. Paused.
m.do("stop"); before = m.frame("p1.png", "png"); note("paused frame", before[:2]); note("paused key", m.key("a", True)); note("status", m.do("query-status").get("return"))
since = len(m.said); m.do("cont"); time.sleep(.5); note("after it went on", typed(since)); m.key("a", False)

# 5. The power is cut, and it starts again with its variables.
sha = lambda p: hashlib.sha256(open(p, "rb").read()).hexdigest()[:12]
note("variables", {"template": sha(firmware()[2]["filename"]), "after the first start": sha("efi-vars.fd"), "bytes": os.path.getsize("efi-vars.fd")})
t = time.monotonic(); m.end(); note("cut ms", round((time.monotonic() - t) * 1000))
m = Machine("second"); up = m.wait(lambda s: "listening" in s, 60); note("second start", {"up": up, "variables": sha("efi-vars.fd")})
# 6. The guest restarts itself, then powers off.
def words(text):
    for c in text: m.key({"\r": "ret"}.get(c, c), True); time.sleep(.02); m.key({"\r": "ret"}.get(c, c), False); time.sleep(.02)
since = len(m.said); words("reboot\r"); again = m.wait(lambda s: "listening" in s, 90, since); note("restarted by itself", {"up": again, "alive": m.p.poll() is None, "events": [e for e in m.events if e[1]["event"] in ("RESET", "SHUTDOWN")]})
words("poweroff\r")
try: m.p.wait(60)
except subprocess.TimeoutExpired: pass
note("powered off", {"exit": m.p.poll(), "events": [e for e in m.events if e[1]["event"] in ("SHUTDOWN", "STOP", "POWERDOWN")]})
if m.p.poll() is None: m.end()
note("qemu said", open("qemu.err").read()[-600:])
json.dump(result, open("result.json", "w"), ensure_ascii=False, indent=1)
