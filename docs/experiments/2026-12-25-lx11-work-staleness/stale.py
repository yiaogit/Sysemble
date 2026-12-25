#!/usr/bin/env python3
"""What a guest sees of a file in /work that the host has just changed. Uses the
driver of engine/vm/linux/tests/control_test.py and its variables; STALE_CACHE
names another cache policy for virtiofsd (through a wrapper), which the helper
itself does not offer."""
import fcntl, json, os, stat, statistics, subprocess, sys, threading, time
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ["STALE_TESTS"])
policy = os.environ.get("STALE_CACHE")
if policy:
    wrapper = os.path.join(HERE, "virtiofsd-" + policy)
    with open(wrapper, "w") as f: f.write("#!/bin/sh\nexec /usr/lib/virtiofsd --cache %s \"$@\"\n" % policy)
    os.chmod(wrapper, 0o755); os.environ["SYSEMBLE_VM_VIRTIOFSD"] = wrapper
import control_test as ct

# In the guest: opens and reads the file again and again, and writes down every change of what it gets.
READER = r'''
import os, sys, time
path, seconds, pause = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
last = None; end = time.time() + seconds; n = 0
while time.time() < end:
    try:
        with open(path) as f: got = f.read().strip() + " size=%d" % os.stat(path).st_size
    except OSError as e: got = type(e).__name__
    n += 1
    if got != last: print("%.4f %s" % (time.time(), got), flush=True); last = got
    if pause: time.sleep(pause)
print("%.4f END reads=%d" % (time.time(), n), flush=True)
'''
ONCE = r'''
import os, sys, time
path = sys.argv[1]
def look():
    try:
        with open(path) as f: return f.read().strip()
    except OSError as e: return type(e).__name__
first = look(); sys.stdout.write("READ %s\n" % first); sys.stdout.flush()
sys.stdin.readline()          # the host has changed it now
t = time.time(); seen = [(0.0, look())]
while time.time() - t < 3:
    got = look()
    if got != seen[-1][1]: seen.append((round(time.time() - t, 3), got))
    time.sleep(0.002)
print(seen, flush=True)
'''

def replace(path, text):
    temporary = path + ".tmp-host"
    with open(temporary, "w") as f: f.write(text)
    os.rename(temporary, path)
def overwrite(path, text):
    with open(path, "w") as f: f.write(text)
def main():
    lock = open("/run/user/%d/sysemble-vm.lock" % os.getuid(), "a"); fcntl.flock(lock, fcntl.LOCK_EX)
    driver = ct.Driver()
    try:
        with driver.helper("stale", net=ct.STATIC_ADDRESS) as machine:
            guest, repo = machine.guest, driver.repo
            print("== cache policy:", policy or "(default of virtiofsd: auto)", flush=True)
            for name, text in (("reader.py", READER), ("once.py", ONCE)):
                subprocess.run(guest.arguments() + ["cat > /home/dev/" + name], input=text.encode(), check=True, env={**os.environ, "SHELL": "/bin/sh"})
            print(guest.ssh("mount | grep /work").stdout.strip())
            off = [float(guest.ssh("date +%s.%N").stdout) - time.time() for _ in range(3)]; print("guest clock minus host clock (after ssh returned): %.3f s" % max(off))
            def once(what, before, change, prefix=""):
                results = []
                for i in range(5):
                    path = os.path.join(repo, "f-%s-%d" % (what, i)); before(path)
                    p = subprocess.Popen(guest.arguments() + [prefix + "python3 -u /home/dev/once.py /work/" + os.path.basename(path)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, "SHELL": "/bin/sh"})
                    first = p.stdout.readline().strip(); change(path); p.stdin.write("\n"); p.stdin.flush(); results.append((first, p.stdout.readline().strip())); p.wait()
                print("\n-- %s" % what)
                for first, seen in results: print("   ", first, "->", seen)
            old, new = "old-content", "new-content-longer"
            once("replaced-by-rename", lambda p: replace(p, old), lambda p: replace(p, new))
            once("same-length-by-rename", lambda p: replace(p, old), lambda p: replace(p, "NEW-CONTENT"))
            once("overwritten-in-place", lambda p: replace(p, old), lambda p: overwrite(p, new))
            once("same-length-in-place", lambda p: replace(p, old), lambda p: overwrite(p, "NEW-CONTENT"))
            once("created", lambda p: None, lambda p: replace(p, new))
            once("deleted", lambda p: replace(p, old), os.unlink)
            # An editor that saves again and again while the guest reads.
            path = os.path.join(repo, "busy"); replace(path, "v0")
            p = subprocess.Popen(guest.arguments() + ["python3 -u /home/dev/reader.py /work/busy 6 0.002"], stdout=subprocess.PIPE, text=True, env={**os.environ, "SHELL": "/bin/sh"})
            p.stdout.readline(); wrote = {}
            for i in range(1, 11): time.sleep(0.45); replace(path, "v%d" % i); wrote["v%d" % i] = time.time()
            seen = [l.split(None, 1) for l in p.stdout.read().splitlines()]
            print("\n-- saved ten times, every 0.45 s"); print("   ", [(w.strip(), round(float(t) - wrote.get(w.split()[0], float(t)), 3)) for t, w in seen])
            # What a policy costs: a tree of small files, first cold, then warm.
            tree = os.path.join(repo, "tree")
            for d in range(40):
                os.makedirs("%s/%d" % (tree, d))
                for f in range(50):
                    with open("%s/%d/%d.txt" % (tree, d, f), "w") as h: h.write("x" * 3000)
            for what in ("find /work/tree -type f -exec stat -c %s {} + | wc -l", "cat $(find /work/tree -type f) | wc -c", "grep -rl zzz /work/tree | wc -l"):
                ms = []
                for _ in range(4):
                    r = guest.ssh("s=$(date +%s%N); " + what + " >/dev/null; echo $(( ($(date +%s%N) - s) / 1000000 ))"); ms.append(int(r.stdout.split()[-1]))
                print("   %-62s ms: %s" % (what[:62], ms))
            with open(os.path.join(repo, "big"), "wb") as h: h.write(os.urandom(300 << 20))
            r = [guest.ssh("dd if=/work/big of=/dev/null bs=1M 2>&1 | tail -1").stdout.strip().split(", ")[-1] for _ in range(3)]; print("   300 MB read three times:", r)
            machine.close_stdin(); machine.wait_exit(20)
    finally:
        print("left:", driver.close() or "none")
main()
