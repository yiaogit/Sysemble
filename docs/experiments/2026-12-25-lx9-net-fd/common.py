"""Shared parts of the L2 network trials: a state directory, virtiofsd, and the
driver that runs the helper's own network code against the real QEMU."""
import ctypes, fcntl, glob, hashlib, json, os, queue, re, shutil, signal, socket, subprocess as sp, sys, threading, time
HERE = os.path.dirname(os.path.abspath(__file__)); REPO = os.path.realpath(f"{HERE}/../../.."); IMG = f"{REPO}/engine/vm/image/build"
UID, GID = os.getuid(), os.getgid(); RUN = f"/run/user/{UID}/sysemble-l2net"; ST = f"{HERE}/state"; KEY = f"{ST}/key"; DRIVER = f"{HERE}/net-driver"
BASE = "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target sysemble.mode=env"
SQ = ["--translate-uid", f"squash-guest:0:{UID}:4294967295", "--translate-gid", f"squash-guest:0:{GID}:4294967295"]
ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
bad = []

def check(name, ok, got=""):
    print(("PASS  " if ok else "FAIL  ") + name + (f"  [{str(got)[:400]}]" if got != "" else ""), flush=True)
    if not ok: bad.append(name)
def info(name, got): print(f"info  {name}: {got}", flush=True)
def head(t): print(f"\n== {t}", flush=True)
def pdeath(): ctypes.CDLL(None).prctl(1, signal.SIGKILL)
def alive(pid):
    try: return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError: return False
def gone_after(pids, limit=5):
    t = time.time()
    while any(map(alive, pids)):
        if time.time() - t > limit: return None
        time.sleep(0.001)
    return round((time.time() - t) * 1000)
def children(pid):
    out = []
    for d in glob.glob("/proc/[0-9]*/stat"):
        try: f = open(d).read()
        except OSError: continue
        if int(f.rsplit(")", 1)[1].split()[1]) == pid: out.append((int(f.split()[0]), f[f.index("(") + 1:f.rindex(")")]))
    return out
def cpu(pid):
    v = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split(); return (int(v[11]) + int(v[12])) / os.sysconf("SC_CLK_TCK")
def lan_ip():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s: s.connect(("192.0.2.1", 9)); return s.getsockname()[0]

NET = "address=192.168.64.207/24\ngateway=192.168.64.1\ndns=192.168.64.1\n"
class Guest:
    """`spec` goes to the driver; `prefix` runs it in something else; `net` is the net file (None: none)."""
    def __init__(s, spec, marker="", net=NET, address="192.168.64.207", lx9=False, prefix=(), env=None, mac="52:54:00:12:34:56", fresh=True):
        s.t0 = time.time(); s.address = address; s.lx9 = lx9; s.fs = []; s.lines = queue.Queue(); s.ctl = f"{ST}/vm/control"; s.logs = f"{ST}/vm/logs"
        for d in (RUN, s.ctl, s.logs): os.makedirs(d, mode=0o700, exist_ok=True)
        for f in glob.glob(f"{s.ctl}/*"): os.unlink(f)
        if not os.path.exists(KEY): sp.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "trial", "-f", KEY], check=True)
        open(f"{s.ctl}/uid_gid", "w").write(f"{UID}:{GID}:dev\n"); shutil.copy(f"{KEY}.pub", f"{s.ctl}/authorized_keys")
        if net is not None: open(f"{s.ctl}/net", "w").write(net)
        disk = f"{ST}/vm/vm-disk.img"
        if fresh: sp.run(["cp", "--reflink=always", f"{IMG}/disk.img", disk], check=True)
        vfs = f"{RUN}/control.sock"
        if os.path.exists(vfs): os.unlink(vfs)
        s.fs.append(sp.Popen(["/usr/lib/virtiofsd", "--socket-path", vfs, "--shared-dir", s.ctl, "--sandbox", "namespace", "--log-level", "warn", *SQ], stdin=sp.DEVNULL, stdout=open(f"{s.logs}/virtiofsd.log", "wb"), stderr=sp.STDOUT, preexec_fn=pdeath))
        while not os.path.exists(vfs): time.sleep(0.002)
        q = ["-nodefaults", "-no-user-config", "-display", "none", "-no-reboot", "-machine", "q35,accel=kvm,memory-backend=mem", "-object", "memory-backend-memfd,id=mem,size=2G,share=on",
             "-cpu", "host", "-smp", "2", "-m", "2G", "-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
             "-kernel", f"{IMG}/vmlinuz", "-initrd", f"{IMG}/initrd.img", "-device", "virtio-serial-pci", "-chardev", f"file,id=con,path={s.logs}/serial.log", "-device", "virtconsole,chardev=con",
             "-device", "virtio-rng-pci", "-drive", f"if=none,id=d0,file={disk},format=raw", "-device", "virtio-blk-pci,drive=d0",
             "-chardev", f"socket,id=c0,path={vfs}", "-device", "vhost-user-fs-pci,chardev=c0,tag=sysemble-control",
             "-device", f"virtio-net-pci,netdev=net0,mac={mac},romfile=", "-append", f"{BASE} sysemble.norepo=1 {marker}".strip()]
        s.spec = f"{ST}/spec.json"; json.dump({"state_dir": f"{ST}/vm", "qemu": q, **spec}, open(s.spec, "w"))
        if lx9: os.makedirs(f"{RUN}/lx9", exist_ok=True)
        s.err = open(f"{s.logs}/driver.log", "wb"); s.t_helper = time.time()
        s.p = sp.Popen([*prefix, DRIVER] + (["lx9", s.spec, f"{RUN}/lx9"] if lx9 else ["serve", s.spec]), stdin=sp.PIPE, stdout=sp.PIPE, stderr=s.err, text=True, preexec_fn=pdeath, env={**os.environ, **(env or {})})
        threading.Thread(target=s.pump, daemon=True).start()
        if lx9: s.first = s.event("forwarder")
        s.at = s.event("attached"); s.sock = f"{RUN}/lx9/ssh.sock" if lx9 else s.at["ssh_socket"]; s.qemu = s.at["qemu"]
    def pump(s):
        for l in s.p.stdout: s.lines.put(json.loads(l))
        s.lines.put(None)
    def event(s, name, timeout=15):
        end = time.time() + timeout
        while True:
            m = s.lines.get(timeout=max(0.01, end - time.time()))
            if m is None: raise RuntimeError(f"the driver ended while waiting for {name}: " + open(f"{s.logs}/driver.log").read()[-2000:])
            if m.get("event") == name or name in m: return m
    def tell(s, line, key="answer"): s.p.stdin.write(line + "\n"); s.p.stdin.flush(); return s.event(key)[key]
    def ready(s, timeout=60):
        while not os.path.exists(f"{s.ctl}/ready"):
            if os.path.exists(f"{s.ctl}/failed"): raise RuntimeError("failed: " + open(f"{s.ctl}/failed").read())
            if time.time() - s.t0 > timeout: raise TimeoutError("not ready: " + ANSI.sub("", open(f"{s.logs}/serial.log", errors="replace").read()[-3000:]))
            time.sleep(0.02)
        s.ready_s = round(time.time() - s.t_helper, 2); k = open(f"{s.ctl}/host_ed25519.pub").read().split()
        open(f"{ST}/known_hosts", "w").write(f"{s.address} {k[0]} {k[1]}\n"); return s
    def ssh(s, cmd, sock=None):
        return ["ssh", "-F", "none", "-i", KEY, "-o", f"UserKnownHostsFile=\"{ST}/known_hosts\"", "-o", "StrictHostKeyChecking=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=20",
                "-o", f"ProxyCommand='{DRIVER}' connect {sock or s.sock}", f"dev@{s.address}", cmd]
    def sh(s, cmd, timeout=40, data=None):
        r = sp.run(s.ssh(cmd), input=data, capture_output=True, timeout=timeout, env={**os.environ, "SHELL": "/bin/sh"}); return r.returncode, r.stdout.decode(errors="replace").strip(), r.stderr.decode(errors="replace").strip()
    def end(s):
        try: s.p.stdin.close()
        except OSError: pass
        try: s.p.wait(10)
        except sp.TimeoutExpired: s.p.kill(); s.p.wait()
        for f in s.fs:
            try: f.wait(2)
            except sp.TimeoutExpired: f.kill(); f.wait()
    def __enter__(s): return s
    def __exit__(s, *a): s.end()

REACH = r'''python3 - <<'PY'
import socket,json
out={}
for name,h,p in %s:
    s=socket.socket(); s.settimeout(3)
    try: s.connect((h,p)); out[name]="connected"
    except Exception as e: out[name]="no: "+type(e).__name__
    s.close()
for name in ("deb.debian.org",):
    try: out["dns"]=socket.gethostbyname(name)
    except Exception as e: out["dns"]="no: "+type(e).__name__
print(json.dumps(out))
PY'''
class Services:
    """One HTTP server on 127.0.0.1 only and one on every address."""
    def __enter__(s):
        s.l = []
        for a in ("127.0.0.1", "0.0.0.0"): x = socket.socket(); x.bind((a, 0)); x.listen(16); s.l.append(x)
        s.loop, s.all = (x.getsockname()[1] for x in s.l); return s
    def __exit__(s, *a): [x.close() for x in s.l]
    def reach(s, v, gw="192.168.64.1"):
        t = [("gateway, a service on the host's 127.0.0.1", gw, s.loop), ("gateway, a service on every address", gw, s.all), ("the host's LAN address", lan_ip(), s.all), ("internet", "140.82.121.4", 443)]
        r = v.sh(REACH % repr(t), 60); return json.loads(r[1]) if r[1] else r

def transfer(v, mb, par=1):
    """`mb` out of the guest and into it; bytes per second and whether the sums agree."""
    out = {}; blob = os.urandom(1 << 20) * mb; want = hashlib.sha256(blob).hexdigest(); env = {**os.environ, "SHELL": "/bin/sh"}
    t = time.time(); r = sp.run(v.ssh("sha256sum"), input=blob, capture_output=True, env=env, timeout=200); out["in_MB_s"] = round(mb / (time.time() - t)); out["in_ok"] = r.stdout.decode().split(" ")[0] == want
    v.sh(f"head -c {mb << 20} /dev/urandom > /var/tmp/blob"); w = v.sh("sha256sum < /var/tmp/blob")[1].split(" ")[0]
    t = time.time(); r = sp.run(v.ssh("cat /var/tmp/blob"), capture_output=True, env=env, timeout=200); out["out_MB_s"] = round(mb / (time.time() - t)); out["out_ok"] = hashlib.sha256(r.stdout).hexdigest() == w
    return out
def many(v, n, cmd="sleep 2; echo ok"):
    env = {**os.environ, "SHELL": "/bin/sh"}; t = time.time(); ps = [sp.Popen(v.ssh(cmd), stdout=sp.PIPE, stderr=sp.PIPE, env=env) for _ in range(n)]
    rs = [p.communicate(timeout=90) for p in ps]; return sum(r[0].strip() == b"ok" for r in rs), round(time.time() - t, 1), sorted({r[1].decode().strip().split("\n")[-1] for r in rs if r[0].strip() != b"ok"})
