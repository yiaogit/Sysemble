#!/usr/bin/env python3
"""Ways to have a guest forget the names it remembers of /work, and what they
cost on a Linux host. Uses the driver of engine/vm/linux/tests/control_test.py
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
    try: answer = {"look": look, "recreate": recreate, "forget": forget, "walk": walk, "shell": shell, "wal": wal, "shared": shared}[name](*args)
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
        with driver.helper("remount", net=ct.STATIC_ADDRESS) as machine:
            guest, repo = machine.guest, driver.repo
            print("== virtiofsd:", policy or "(as the helper starts it)", flush=True)
            print("load of the host:", os.getloadavg(), " repo on:", subprocess.run(["stat", "-f", "-c", "%T", repo], capture_output=True, text=True).stdout.strip())
            subprocess.run(guest.arguments() + ["cat > /home/dev/agent.py"], input=AGENT.encode(), check=True, env=SH)
            print(guest.ssh("uname -r; which git gcc cc make rustc node sqlite3").stdout.split())
            agent = subprocess.Popen(guest.arguments() + ["sudo -n python3 -u /home/dev/agent.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=SH)
            def ask(name, *args):
                agent.stdin.write(json.dumps([name, args]) + "\n"); agent.stdin.flush(); return json.loads(agent.stdout.readline())
            ways = ["none"] if policy and "never" in policy else ["none", "remount", "drop"]
            print("\n-- 1. seen at once, 15 times each")
            for way in ways:
                new = gone = again = 0; others = set()
                for i in range(15):
                    p = "%s/r-%s-%d" % (repo, way, i); g = "/work/" + os.path.basename(p); replace(p, "old")
                    ask("look", g); replace(p, "new"); ask("forget", way); got = ask("look", g); new += got == "new"; others.add(got)
                    os.unlink(p); ask("forget", way); got = ask("look", g); gone += got == "FileNotFoundError"
                    replace(p, "old"); time.sleep(0.01); ask("look", g); os.unlink(p); ask("forget", way); ask("recreate", g)
                    again += os.path.exists(p) and open(p).read() == "again"
                print("   %-8s replaced: %d   deleted: %d   deleted and made again by the guest, there on the host: %d   (read: %s)" % (way, new, gone, again, sorted(others)), flush=True)
            tree = os.path.join(repo, "tree")
            for d in range(200):
                os.makedirs("%s/%d" % (tree, d))
                for f in range(100):
                    with open("%s/%d/%d.txt" % (tree, d, f), "w") as h: h.write("x" * 2000)
            print("\n-- 2. what a call takes in the guest, the host as it is")
            time.sleep(2)
            for way in ways: show("forget by %s, little cached" % way, [ask("forget", way) for _ in range(30)])
            cold = {way: [] for way in ways}; took = {way: [] for way in ways}; warm = []
            for _ in range(6):
                for way in ways:
                    ask("walk", "/work/tree"); warm.append(ask("walk", "/work/tree")[1]); took[way].append(ask("forget", way)); cold[way].append(ask("walk", "/work/tree")[1])
            for way in ways: show("forget by %s, 20000 names cached" % way, took[way]); show("   then 20000 files looked at after it", cold[way])
            show("20000 files looked at again, warm", warm)
            print("\n-- 3. ordinary work in /work, right after each way (user dev)")
            subprocess.run("git init -q . && git add -A && git -c user.name=a -c user.email=a@a commit -qm x", shell=True, cwd=tree, check=True)
            jobs = {"git status, 20000 files": "cd /work/tree && git status --short | wc -l", "read 20000 files": "cat $(find /work/tree -name '*.txt') | wc -c", "grep -r": "grep -rl zzz /work/tree --include='*.txt' | wc -l", "/bin/true through su": "true", "python3 imports from the root disk": "python3 -c 'import json, email.mime.text, asyncio, http.server, unittest'"}
            for what, command in jobs.items():
                ask("shell", command); ask("shell", command)
                got = {way: [] for way in ways}
                for _ in range(6):
                    for way in ways: ask("forget", way); r = ask("shell", command); got[way].append(r[0]); last = r[1:]
                for way in ways: show("%s, after %s" % (what, way), got[way])
                print("      answered:", last)
            print("   SQLite, WAL, 1000 transactions in /work:", ask("wal", "/work/db.sqlite"))
            print("   shared writable mapping in /work:", ask("shared", "/work/mapped"), "| on the host:", open(repo + "/mapped", "rb").read(105)[100:])
            if len(ways) > 1:
                print("\n-- 4. the host writes to the same file system as fast as it can")
                stop = threading.Event(); wrote = [0]
                def writer(k):
                    block = os.urandom(1 << 20) * 8; n = 0
                    while not stop.is_set():
                        with open("%s/%d" % (busy, k), "wb") as f:
                            for _ in range(128):
                                if stop.is_set(): break
                                f.write(block); wrote[0] += len(block)
                threads = [threading.Thread(target=writer, args=(k,)) for k in range(2)]
                for t in threads: t.start()
                time.sleep(3); began, start = time.time(), wrote[0]; took = {way: [] for way in ways}
                for _ in range(10):
                    for way in ways: took[way].append(ask("forget", way)); time.sleep(0.3)
                dirty = [l for l in open("/proc/meminfo") if l.startswith(("Dirty", "Writeback:"))]
                print("   host wrote %.1f GB/s; %s" % ((wrote[0] - start) / (time.time() - began) / 1e9, " ".join("".join(dirty).split())))
                stop.set(); [t.join() for t in threads]
                for way in ways: show("forget by %s" % way, took[way])
                subprocess.run(["sync", "-f", busy])
                print("\n-- 5. one unpacked source tree on the host (many small files), then one call")
                for way in ways:
                    ms = []
                    for i in range(3):
                        d = "%s/small-%s-%d" % (busy, way, i); os.makedirs(d)
                        for f in range(20000):
                            with open("%s/%d" % (d, f), "w") as h: h.write("y" * 3000)
                        ms.append(ask("forget", way))
                    show("forget by %s" % way, ms)
            agent.stdin.close(); agent.wait(10); machine.close_stdin(); machine.wait_exit(20)
    finally:
        print("left:", driver.close() or "none")
        subprocess.run(["rm", "-rf", busy])
main()
