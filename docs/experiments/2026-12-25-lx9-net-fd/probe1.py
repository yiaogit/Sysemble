"""What passt and QEMU's user network do with the helper's arguments, without a guest."""
import ctypes, json, os, signal, socket, subprocess as sp, sys, time
HERE = os.path.dirname(os.path.abspath(__file__)); S = f"{HERE}/state/probe"; os.makedirs(S, exist_ok=True)
def pdeath(): ctypes.CDLL(None).prctl(1, signal.SIGKILL)
def free():
    with socket.socket() as p: p.bind(("127.0.0.1", 0)); return p.getsockname()[1]
def passt(port, fd, extra=()):
    pid = f"{S}/passt.pid"
    if os.path.exists(pid): os.unlink(pid)
    log = open(f"{S}/passt.log", "wb"); t = time.time()
    p = sp.Popen(["passt", "--foreground", "--quiet", "--fd", str(fd), "--pid", pid, "-4", "-a", "192.168.64.200", "-n", "24", "-g", "192.168.64.1",
                  "--no-map-gw", "--dns-forward", "192.168.64.1", "-u", "none", "-t", f"127.0.0.1/{port}:22", *extra], pass_fds=[fd], stdin=sp.DEVNULL, stdout=log, stderr=log, preexec_fn=pdeath)
    while p.poll() is None and not (os.path.exists(pid) and os.path.getsize(pid)): time.sleep(0.001)
    return p, round((time.time() - t) * 1000, 1)
def status(pid):
    k = [l for l in open(f"/proc/{pid}/status") if l.split(":")[0] in ("Uid", "CapEff", "NoNewPrivs", "Seccomp")]
    return " ".join(" ".join(l.split()) for l in k)
def log(): return open(f"{S}/passt.log").read().strip()
def head(t): print(f"\n== {t}", flush=True)

head("passt starts, holds the port, and leaves when the other end closes")
a, b = socket.socketpair(); port = free(); p, ms = passt(port, b.fileno()); b.close()
print("ready by its pid file after", ms, "ms; exit", p.poll(), "; log:", repr(log()))
print(status(p.pid)); print("user ns differs:", os.readlink("/proc/self/ns/user"), sp.run(["readlink", f"/proc/{p.pid}/ns/user"], capture_output=True, text=True))
c = socket.create_connection(("127.0.0.1", port), 2); print("connect to the port: accepted"); c.close()
t = time.time(); a.close(); print("exit status", p.wait(5), "after", round((time.time() - t) * 1000, 1), "ms")

head("the port is taken")
a, b = socket.socketpair(); thief = socket.socket(); thief.bind(("127.0.0.1", 0)); thief.listen()
p, ms = passt(thief.getsockname()[1], b.fileno()); print("exit", p.poll(), "after", ms, "ms; log:", repr(log())); a.close(); b.close(); thief.close()

head("port 0")
a, b = socket.socketpair(); p, ms = passt(0, b.fileno()); print("exit", p.poll(), "log:", repr(log())); a.close(); b.close(); p.kill(); p.wait()

head("does the parent-death signal survive passt's sandbox?")
code = f'''
import os, socket, sys; sys.argv=["x"]; sys.path.insert(0, {HERE!r})
import importlib.util
src = open({__file__!r}).read().split('head("passt starts')[0].replace("__file__", repr({__file__!r}))
exec(src)
a, b = socket.socketpair(); keep = os.dup(a.fileno()); os.set_inheritable(keep, True)
s = sp.Popen(["sleep", "60"], pass_fds=[keep]) if HOLD else None
p, ms = passt(free(), b.fileno()); b.close()
print(p.pid, s.pid if s else 0, flush=True); time.sleep(60)
'''
for hold in (False, True):
    h = sp.Popen([sys.executable, "-c", code.replace("HOLD", str(hold))], stdout=sp.PIPE, text=True)
    pid, sleeper = map(int, h.stdout.readline().split()); time.sleep(0.2)
    t = time.time(); h.kill(); h.wait(); gone = None
    while time.time() - t < 2:
        try: os.kill(pid, 0)
        except ProcessLookupError: gone = round((time.time() - t) * 1000, 1); break
        time.sleep(0.001)
    print("another process still holds QEMU's end:" if hold else "nobody holds QEMU's end:", f"passt gone after {gone} ms" if gone else "passt still there after 2 s")
    if sleeper: os.kill(sleeper, 9)
    if not gone:
        time.sleep(0.3)
        try: os.kill(pid, 0); print("  and after closing it: still there"); os.kill(pid, 9)
        except ProcessLookupError: print("  and gone once the other holder ended")

head("QEMU's user network with port 0")
a, b = socket.socketpair()
q = sp.Popen(["qemu-system-x86_64", "-M", "none", "-nodefaults", "-no-user-config", "-display", "none", "-chardev", f"socket,id=m,fd={b.fileno()}", "-mon", "chardev=m,mode=control",
              "-netdev", "user,id=net0,restrict=on,ipv6=off,net=192.168.64.0/24,host=192.168.64.1,dns=192.168.64.2,dhcpstart=192.168.64.200,hostfwd=tcp:127.0.0.1:0-192.168.64.200:22"], pass_fds=[b.fileno()], preexec_fn=pdeath)
b.close(); f = a.makefile("rwb", 0); print(f.readline()[:80])
def cmd(c, **k):
    f.write(json.dumps({"execute": c, "arguments": k}).encode() + b"\n")
    while True:
        m = json.loads(f.readline())
        if "return" in m or "error" in m: return m
cmd("qmp_capabilities"); r = cmd("human-monitor-command", **{"command-line": "info usernet"}); print(repr(r["return"]))
print(sp.run(["ss", "-Hltnp", "src", "127.0.0.1"], capture_output=True, text=True).stdout.count(f"pid={q.pid},"), "listening socket(s) of this QEMU")
cmd("quit"); print("exit", q.wait(5))
