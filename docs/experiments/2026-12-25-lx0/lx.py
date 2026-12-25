"""Small trials for design 0037 section 8. One 2 GiB guest at a time."""
import ctypes, glob, json, os, re, shutil, signal, socket, subprocess as sp, sys, time
HERE = os.path.dirname(os.path.abspath(__file__))
RUN = f"/run/user/{os.getuid()}/sysemble-lx0"
KVER = os.uname().release
KEY = f"{HERE}/state/key"
CTL = f"{HERE}/state/control"

def pdeathsig():
    ctypes.CDLL(None).prctl(1, signal.SIGKILL)

def build_initrd():
    root = f"{HERE}/state/initrd.d"
    img = f"{HERE}/state/initrd.img"
    if os.path.exists(img) and os.path.getmtime(img) > max(os.path.getmtime(f"{HERE}/{f}") for f in ("init", "init2", "lx.py")): return
    os.makedirs(f"{root}/usr/bin", exist_ok=True); os.makedirs(f"{root}/usr/lib", exist_ok=True)
    for d in ("bin", "sbin"): os.path.lexists(f"{root}/{d}") or os.symlink("usr/bin", f"{root}/{d}")
    for d in ("lib", "lib64"): os.path.lexists(f"{root}/{d}") or os.symlink("usr/lib", f"{root}/{d}")
    libs = set()
    for b in ("bash", "mount", "umount", "mkdir", "ln", "cp", "switch_root"):
        p = os.path.realpath(shutil.which(b)); shutil.copy(p, f"{root}/usr/bin/{b}")
        os.chmod(f"{root}/usr/bin/{b}", 0o755)
        libs |= set(re.findall(r"(/\S+) \(0x", sp.run(["ldd", p], capture_output=True, text=True).stdout))
    for l in libs: shutil.copy(os.path.realpath(l), f"{root}/usr/lib/{os.path.basename(l)}")
    for f in ("init", "init2"):
        shutil.copy(f"{HERE}/{f}", f"{root}/{f}"); os.chmod(f"{root}/{f}", 0o755)
    sp.run("find . -print0 | cpio --null -o -H newc -R 0:0 --quiet > ../initrd.img", shell=True, cwd=root, check=True)

def setup():
    os.makedirs(CTL, exist_ok=True); os.makedirs(RUN, mode=0o700, exist_ok=True)
    if not os.path.exists(KEY): sp.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "lx0", "-f", KEY], check=True)
    if not os.path.exists(f"{CTL}/hostkey"): sp.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "lx0-host", "-f", f"{CTL}/hostkey"], check=True)
    shutil.copy(f"{KEY}.pub", f"{CTL}/authorized_keys")
    pub = open(f"{CTL}/hostkey.pub").read().split()
    open(f"{HERE}/state/known_hosts", "w").write(f"192.168.64.200 {pub[0]} {pub[1]}\n")
    build_initrd()

class Qmp:
    def __init__(s, path):
        end = time.time() + 5
        while True:
            s.s = socket.socket(socket.AF_UNIX)
            try: s.s.connect(path); break
            except OSError:
                if time.time() > end: raise
                time.sleep(0.01)
        s.f = s.s.makefile("rb"); s.events = []
        json.loads(s.f.readline()); s("qmp_capabilities")
    def __call__(s, cmd, **a):
        s.s.sendall(json.dumps({"execute": cmd, **({"arguments": a} if a else {})}).encode() + b"\n")
        while True:
            m = json.loads(s.f.readline())
            if "event" in m: s.events.append(m); continue
            if "error" in m: raise RuntimeError(m["error"])
            return m["return"]
    def wait(s, name, timeout=20):
        s.s.settimeout(timeout)
        while True:
            for i, e in enumerate(s.events):
                if e["event"] == name: return s.events.pop(i)
            line = s.f.readline()
            if not line: raise EOFError(name)
            m = json.loads(line)
            if "event" in m: s.events.append(m)

class VM:
    """net: 'user-restrict' | 'user-open' | 'passt' | None"""
    def __init__(s, net="user-restrict", repo=None, repo_args=(), repo_ro=False, disk=None, gpu=None,
                 passt_args=None, extra=(), sandbox_fs="namespace", cache=None):
        s.t0 = time.time(); s.procs = {}; s.sock = f"{RUN}/ssh.sock"; s.fwd = None
        for f in glob.glob(f"{RUN}/*"): os.unlink(f)
        for f in ("ready",): os.path.exists(f"{CTL}/{f}") and os.unlink(f"{CTL}/{f}")
        s.repo = repo or f"{HERE}/state/repo"; os.makedirs(s.repo, exist_ok=True)
        s.fs("hostusr", "/usr", ["--readonly", "--cache", "always"], "none")
        s.fs("sysemble-control", CTL, [], sandbox_fs)
        s.fs("sysemble-repo", s.repo, list(repo_args) + (["--readonly"] if repo_ro else []) + (["--cache", cache] if cache else []), sandbox_fs)
        a = ["qemu-system-x86_64", "-nodefaults", "-no-user-config", "-display", "none", "-no-reboot",
             "-machine", "q35,accel=kvm,memory-backend=mem", "-object", "memory-backend-memfd,id=mem,size=2G,share=on",
             "-cpu", "host", "-smp", "2", "-m", "2G",
             "-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
             *([] if os.environ.get("LX_NO_EWP") else ["-run-with", "exit-with-parent=on"]),
             "-qmp", f"unix:{RUN}/qmp.sock,server=on,wait=off",
             "-kernel", f"/usr/lib/modules/{KVER}/vmlinuz", "-initrd", f"{HERE}/state/initrd.img",
             "-device", "virtio-serial-pci", "-chardev", f"file,id=con,path={HERE}/state/serial.log", "-device", "virtconsole,chardev=con",
             "-chardev", f"file,id=dbg,path={HERE}/state/ttyS0.log", "-device", "isa-serial,chardev=dbg",
             "-device", "virtio-rng-pci"]
        for tag in ("hostusr", "sysemble-control", "sysemble-repo"):
            a += ["-chardev", f"socket,id=c-{tag},path={RUN}/{tag}.sock", "-device", f"vhost-user-fs-pci,chardev=c-{tag},tag={tag}"]
        dns = "192.168.64.1"
        if net and net.startswith("user"):
            r = "restrict=on," if net.startswith("user-restrict") else ""
            fw = f"unix:{s.sock}"
            if net.endswith("-tcp"):
                with socket.socket() as p: p.bind(("127.0.0.1", 0)); s.fwd = p.getsockname()[1]
                fw = f"tcp:127.0.0.1:{s.fwd}"
            a += ["-netdev", f"user,id=n0,{r}ipv6=off,net=192.168.64.0/24,host=192.168.64.1,dns=192.168.64.3,dhcpstart=192.168.64.100,hostfwd={fw}-192.168.64.200:22"]
            dns = "192.168.64.3"
        elif net == "passt":
            with socket.socket() as p: p.bind(("127.0.0.1", 0)); s.fwd = p.getsockname()[1]
            s.spawn("passt", ["passt", "-f", "-q", "-1", "-s", f"{RUN}/passt.sock", "-4", "-a", "192.168.64.200", "-n", "24", "-g", "192.168.64.1",
                              "--dns-forward", "192.168.64.1", "--no-dhcp", "-u", "none", "-t", f"127.0.0.1/{s.fwd}:22"] + list(passt_args if passt_args is not None else ["--map-host-loopback", "none"]))
            s.waitsock(f"{RUN}/passt.sock")
            a += ["-netdev", f"stream,id=n0,server=off,addr.type=unix,addr.path={RUN}/passt.sock"]
        if net: a += ["-device", "virtio-net-pci,netdev=n0,mac=52:54:00:12:34:56,romfile="]
        if disk: a += ["-drive", f"if=none,id=d0,file={disk},format=raw", "-device", "virtio-blk-pci,drive=d0"]
        if gpu: a += ["-device", gpu]
        a += ["-append", "console=ttyS0 console=hvc0 panic=-1 loglevel=4 rdinit=/init lx.dns=" + dns + (" lx.gpu=1" if gpu else "") + (" lx.repo=ro" if repo_ro else "")] + list(extra)
        s.spawn("qemu", a); s.q = Qmp(f"{RUN}/qmp.sock")
    def fs(s, tag, path, args, sandbox):
        s.spawn("fs-" + tag, ["/usr/lib/virtiofsd", "--socket-path", f"{RUN}/{tag}.sock", "--shared-dir", path, "--sandbox", sandbox, "--log-level", "warn"] + args)
        s.waitsock(f"{RUN}/{tag}.sock")
    def spawn(s, name, argv):
        s.procs[name] = sp.Popen(argv, stdin=sp.DEVNULL, stdout=open(f"{HERE}/state/{name}.log", "wb"), stderr=sp.STDOUT, preexec_fn=None if os.environ.get("LX_NO_PDEATHSIG") else pdeathsig)
    def waitsock(s, p):
        end = time.time() + 5
        while not os.path.exists(p):
            for n, x in s.procs.items():
                if x.poll() is not None: raise RuntimeError(f"{n} exited {x.returncode}: " + open(f"{HERE}/state/{n}.log").read()[-800:])
            if time.time() > end: raise TimeoutError(p)
            time.sleep(0.005)
    def ready(s, timeout=40):
        end = time.time() + timeout
        while not os.path.exists(f"{CTL}/ready"):
            if s.procs["qemu"].poll() is not None: raise RuntimeError("qemu exited: " + open(f"{HERE}/state/qemu.log").read()[-1500:])
            if time.time() > end: raise TimeoutError("ready; serial:\n" + open(f"{HERE}/state/ttyS0.log", errors="replace").read()[-2500:])
            time.sleep(0.01)
        s.ready_s = round(time.time() - s.t0, 2); return s
    def sshargv(s, user="root"):
        px = f"python3 '{HERE}/connect.py' {s.sock}" if not s.fwd else f"python3 '{HERE}/tcp.py' {s.fwd}"
        return ["ssh", "-F", "none", "-i", KEY, "-o", f"UserKnownHostsFile=\"{HERE}/state/known_hosts\"", "-o", "StrictHostKeyChecking=yes", "-o", "BatchMode=yes",
                "-o", "ConnectTimeout=8", "-o", f"ProxyCommand={px}", f"{user}@192.168.64.200"]
    def sh(s, cmd, user="root", timeout=60, check=False):
        r = sp.run(s.sshargv(user) + [cmd], capture_output=True, text=True, timeout=timeout, env={**os.environ, "SHELL": "/bin/sh"})
        if check and r.returncode: raise RuntimeError(f"{cmd}: {r.returncode} {r.stderr}")
        return (r.returncode, r.stdout.strip(), r.stderr.strip())
    def kill(s):
        try: s.q("quit")
        except Exception: pass
        end = time.time() + 2
        for n, p in s.procs.items():
            try: p.wait(max(0.05, end - time.time()))
            except sp.TimeoutExpired: p.kill(); p.wait()
    def __enter__(s): return s
    def __exit__(s, *a): s.kill()

GUEST_TCP = r'''python3 - <<'PY'
import socket,json
out={}
for name,h,p in %s:
    s=socket.socket(); s.settimeout(3)
    try: s.connect((h,p)); out[name]="CONNECTED"
    except Exception as e: out[name]="no connect: "+type(e).__name__; continue
    try: s.sendall(b"GET / HTTP/1.0\r\n\r\n"); d=s.recv(400); out[name]+=" + "+str(len(d))+" bytes back"
    except Exception as e: out[name]+=", then "+type(e).__name__
    s.close()
print(json.dumps(out))
PY'''
def lan_ip():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try: s.connect(("192.0.2.1", 9)); return s.getsockname()[0]
    finally: s.close()
class Loopback:
    """An HTTP server that listens on 127.0.0.1 only."""
    def __enter__(s):
        d = f"{HERE}/state/www"; os.makedirs(d, exist_ok=True); open(f"{d}/index.html", "w").write("LOOPBACK-ONLY-SERVICE\n")
        with socket.socket() as p: p.bind(("127.0.0.1", 0)); s.port = p.getsockname()[1]
        s.p = sp.Popen([sys.executable, "-m", "http.server", "-b", "127.0.0.1", "-d", d, str(s.port)], stdout=sp.DEVNULL, stderr=sp.DEVNULL, preexec_fn=pdeathsig)
        time.sleep(0.5); return s
    def __exit__(s, *a): s.p.kill(); s.p.wait()
def show(name, obj): print(name, json.dumps(obj, ensure_ascii=False, indent=1), flush=True)

def boot():
    with VM() as v:
        v.ready(); show("boot", {"ready_s": v.ready_s, "uname": v.sh("uname -rm; id; mount | grep virtiofs; echo $SSH_CONNECTION")})

if __name__ == "__main__":
    setup()
    sys.path.insert(0, HERE)
    if len(sys.argv) == 1 or sys.argv[1] == "boot": boot()
    else:
        import trials
        for n in sys.argv[1:]: getattr(trials, n)()
