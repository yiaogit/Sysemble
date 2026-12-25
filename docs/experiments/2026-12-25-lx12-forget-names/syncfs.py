#!/usr/bin/env python3
"""Whether a remount of /work in the guest has the host write out its file
system. Uses the driver of engine/vm/linux/tests/control_test.py
and its variables; STALE_CACHE holds other arguments for virtiofsd (through a
wrapper), which the helper itself does not offer."""
import fcntl, json, os, statistics, subprocess, sys, threading, time
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ["STALE_TESTS"])
policy = os.environ.get("STALE_CACHE")
if policy:
    wrapper = os.path.join(HERE, "virtiofsd-wrapped")
    with open(wrapper, "w") as f: f.write("#!/bin/sh\nexec /usr/lib/virtiofsd %s \"$@\"\n" % policy)
    os.chmod(wrapper, 0o755); os.environ["SYSEMBLE_VM_VIRTIOFSD"] = wrapper
import control_test as ct

# In the guest, as root. Commands come as JSON lines and are answered with one.
AGENT = r'''
import json, mmap, os, sqlite3, subprocess, sys, time
def look(path):
    try:
        with open(path) as f: return f.read()
    except OSError as e: return type(e).__name__
def recreate(path):
    try:
        with open(path, "w") as f: f.write("again")
        return "written"
    except OSError as e: return type(e).__name__
def forget(how):
    t = time.monotonic()
    if how == "remount": subprocess.run(["mount", "-o", "remount", "/work"], check=True)
    if how == "drop":
        with open("/proc/sys/vm/drop_caches", "w") as f: f.write("2\n")
    return (time.monotonic() - t) * 1000
def walk(top):
    t = time.monotonic(); n = 0
    for d, _, files in os.walk(top):
        for name in files: os.stat(os.path.join(d, name)); n += 1
    return n, (time.monotonic() - t) * 1000
def shell(command):
    t = time.monotonic(); r = subprocess.run(["su", "dev", "-s", "/bin/sh", "-c", command], capture_output=True, text=True)
    return (time.monotonic() - t) * 1000, r.returncode, (r.stdout + r.stderr)[-300:]
def root(command):
    t = time.monotonic(); r = subprocess.run(command, shell=True, capture_output=True, text=True)
    return (time.monotonic() - t) * 1000, r.returncode, (r.stdout + r.stderr)[-300:]
def wal(path):
    t = time.monotonic(); c = sqlite3.connect(path); mode = c.execute("pragma journal_mode=wal").fetchone()[0]
    c.execute("create table if not exists t (a, b)")
    for i in range(1000):
        with c: c.execute("insert into t values (?, ?)", (i, "x" * 100))
    n = c.execute("select count(*) from t").fetchone()[0]; c.close(); return mode, n, (time.monotonic() - t) * 1000
def shared(path):
    with open(path, "wb") as f: f.write(b"a" * 65536)
    with open(path, "r+b") as f:
        with mmap.mmap(f.fileno(), 65536) as m: m[100:105] = b"hello"; m.flush()
    with open(path, "rb") as f: return f.read(105)[100:].decode()
for line in sys.stdin:
    name, args = json.loads(line)
    try: answer = {"look": look, "recreate": recreate, "forget": forget, "walk": walk, "shell": shell, "root": root, "wal": wal, "shared": shared}[name](*args)
    except Exception as e: answer = "%s: %s" % (type(e).__name__, e)
    print(json.dumps(answer), flush=True)
'''
SH = {**os.environ, "SHELL": "/bin/sh"}
def replace(path, text):
    with open(path + ".tmp-host", "w") as f: f.write(text)
    os.rename(path + ".tmp-host", path)
def show(what, ms):
    ms = sorted(ms); print("   %-58s median %7.1f  min %7.1f  max %7.1f ms (%d)" % (what, statistics.median(ms), ms[0], ms[-1], len(ms)), flush=True)
def main():
    lock = open("/run/user/%d/sysemble-vm.lock" % os.getuid(), "a"); fcntl.flock(lock, fcntl.LOCK_EX)
    driver = ct.Driver()
    busy = os.path.join(HERE, "busy-host"); os.makedirs(busy, exist_ok=True)
    try:
        with driver.helper("syncfs", net=ct.STATIC_ADDRESS) as machine:
            guest, repo = machine.guest, driver.repo
            subprocess.run(guest.arguments() + ["cat > /home/dev/agent.py"], input=AGENT.encode(), check=True, env=SH)
            agent = subprocess.Popen(guest.arguments() + ["sudo -n python3 -u /home/dev/agent.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=SH)
            def ask(name, *args):
                agent.stdin.write(json.dumps([name, args]) + "\n"); agent.stdin.flush(); return json.loads(agent.stdout.readline())
            # What reaches the host's file system: seen from outside, by the
            # time that a call of the guest takes while there is much to write.
            # A new file each time: Btrfs writes one out at once that was cut
            # to nothing and filled again.
            made = iter(range(100))
            def dirty(gb):
                with open("%s/big-%d" % (busy, next(made)), "wb") as f:
                    block = os.urandom(1 << 20)
                    for _ in range(int(gb * 1024)): f.write(block)
                return sum(int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith(("Dirty", "Writeback:"))) // 1024
            for what in ("sync -f /work/.", "mount -o remount /work", "mount -o remount /work", "sync -f /work/.", "mount -o remount /work", "host"):
                subprocess.run(["sync", "-f", busy]); before = dirty(1.5); t = time.time()
                if what == "host": subprocess.run(["sync", "-f", busy]); ms = (time.time() - t) * 1000; answer = "`sync -f` on the host itself"
                else:
                    r = ask("root", what); ms, answer = r[0], what + " in the guest, " + str(r[1:])
                after = sum(int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith(("Dirty", "Writeback:"))) // 1024
                print("   %-60s %7.1f ms   waiting to be written: %5d MiB before, %5d MiB after" % (answer, ms, before, after), flush=True)
            agent.stdin.close(); agent.wait(10); machine.close_stdin(); machine.wait_exit(20)
    finally:
        print("left:", driver.close() or "none")
        subprocess.run(["rm", "-rf", busy])
main()
