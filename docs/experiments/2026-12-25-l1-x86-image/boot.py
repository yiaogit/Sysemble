"""Boot the built x86_64 image on QEMU/KVM and check what step L1 asks for.
Uses the helpers of the LX0 trials (lx.py) in the same directory."""
import datetime
from lx import *
REPO = os.path.realpath(f"{HERE}/../.."); IMG = f"{REPO}/engine/vm/image/build"; ST = f"{HERE}/state/l1"
BASE = "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target sysemble.mode=env"
SQ = ["--translate-uid", f"squash-guest:0:{os.getuid()}:4294967295", "--translate-gid", f"squash-guest:0:{os.getgid()}:4294967295"]
bad = []
def check(name, ok, got=""):
    print(("PASS  " if ok else "FAIL  ") + name + (f"  [{str(got)[:300]}]" if got != "" else ""), flush=True)
    if not ok: bad.append(name)

class Guest(VM):
    def __init__(s, net, extra="", repo=True, repo_ro=False, fresh=True):
        import fcntl
        s.t0 = time.time(); s.procs = {}; s.fwd = None
        os.makedirs(RUN, mode=0o700, exist_ok=True)
        for f in glob.glob(f"{RUN}/*"): os.unlink(f)
        s.ctl = f"{ST}/control"; s.repo = f"{ST}/work"
        for d in (s.ctl, s.repo): os.makedirs(d, exist_ok=True)
        for f in ("ready", "failed", "ip.txt", "host_ed25519.pub", "bootstrap.log"):
            if os.path.exists(f"{s.ctl}/{f}"): os.unlink(f"{s.ctl}/{f}")
        open(f"{s.ctl}/uid_gid", "w").write(f"{os.getuid()}:{os.getgid()}:dev\n")
        open(f"{s.ctl}/net", "w").write("address=192.168.64.200/24\ngateway=192.168.64.1\ndns=192.168.64.1\n")
        shutil.copy(f"{KEY}.pub", f"{s.ctl}/authorized_keys")
        disk = f"{ST}/vm-disk.img"
        if fresh:
            with open(f"{IMG}/disk.img", "rb") as a, open(disk, "wb") as b: fcntl.ioctl(b.fileno(), 0x40049409, a.fileno())
        s.fs("sysemble-control", s.ctl, SQ, "namespace")
        tags = ["sysemble-control"]
        if repo: s.fs("sysemble-repo", s.repo, SQ + (["--readonly"] if repo_ro else []), "namespace"); tags.append("sysemble-repo")
        with socket.socket() as p: p.bind(("127.0.0.1", 0)); s.fwd = p.getsockname()[1]
        a = ["qemu-system-x86_64", "-nodefaults", "-no-user-config", "-display", "none", "-no-reboot",
             "-machine", "q35,accel=kvm,memory-backend=mem", "-object", "memory-backend-memfd,id=mem,size=2G,share=on",
             "-cpu", "host", "-smp", "2", "-m", "2G",
             "-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
             "-qmp", f"unix:{RUN}/qmp.sock,server=on,wait=off", "-kernel", f"{IMG}/vmlinuz", "-initrd", f"{IMG}/initrd.img",
             "-device", "virtio-serial-pci", "-chardev", f"file,id=con,path={ST}/serial.log", "-device", "virtconsole,chardev=con",
             "-device", "virtio-rng-pci", "-drive", f"if=none,id=d0,file={disk},format=raw", "-device", "virtio-blk-pci,drive=d0"]
        for t in tags: a += ["-chardev", f"socket,id=c-{t},path={RUN}/{t}.sock", "-device", f"vhost-user-fs-pci,chardev=c-{t},tag={t}"]
        if net == "passt":
            s.spawn("passt", ["passt", "-f", "-q", "-1", "-s", f"{RUN}/passt.sock", "-4", "-a", "192.168.64.200", "-n", "24", "-g", "192.168.64.1",
                              "--dns-forward", "192.168.64.1", "--no-map-gw", "-u", "none", "-t", f"127.0.0.1/{s.fwd}:22"])
            s.waitsock(f"{RUN}/passt.sock"); a += ["-netdev", f"stream,id=n0,server=off,addr.type=unix,addr.path={RUN}/passt.sock"]
        else:
            a += ["-netdev", f"user,id=n0,restrict=on,ipv6=off,net=192.168.64.0/24,host=192.168.64.1,dns=192.168.64.3,dhcpstart=192.168.64.100,hostfwd=tcp:127.0.0.1:{s.fwd}-192.168.64.200:22"]
        a += ["-device", "virtio-net-pci,netdev=n0,mac=52:54:00:12:34:56,romfile=", "-append", (BASE + " " + extra).strip()]
        s.spawn("qemu", a); s.q = Qmp(f"{RUN}/qmp.sock")
    def ready(s, timeout=90):
        end = time.time() + timeout
        while not os.path.exists(f"{s.ctl}/ready"):
            if os.path.exists(f"{s.ctl}/failed"): raise RuntimeError("failed: " + open(f"{s.ctl}/failed").read())
            if s.procs["qemu"].poll() is not None: raise RuntimeError("qemu exited: " + open(f"{HERE}/state/qemu.log").read()[-1500:])
            if time.time() > end: raise TimeoutError("not ready; serial:\n" + open(f"{ST}/serial.log", errors="replace").read()[-3000:])
            time.sleep(0.02)
        s.ready_s = round(time.time() - s.t0, 2)
        k = open(f"{s.ctl}/host_ed25519.pub").read().split(); open(f"{HERE}/state/known_hosts", "w").write(f"192.168.64.200 {k[0]} {k[1]}\n"); return s
    def powerdown(s):
        t = time.time(); s.q("system_powerdown"); s.q.wait("SHUTDOWN", 60); a = round(time.time() - t, 2); s.procs["qemu"].wait(20); time.sleep(0.3)
        return a, {n: p.poll() for n, p in s.procs.items()}

def reach(v, lb): return json.loads(v.sh(GUEST_TCP % repr([("gw", "192.168.64.1", lb.port), ("lan", lan_ip(), 5355), ("net", "140.82.121.4", 443)]), "dev", check=True)[1])

def main():
    man = json.load(open(f"{IMG}/sysemble-vm.json")); print("image", man["version"], man["arch"], man["kernel"]["release"], man["packages"], "packages")
    check("manifest arch is amd64", man["arch"] == "amd64")
    os.makedirs(f"{ST}/work", exist_ok=True)
    shutil.copy(f"{REPO}/target/guest/x86_64/sysemble-guest", f"{ST}/work/sysemble-guest")
    with Loopback() as lb:
        with Guest("passt") as v:
            v.ready(); print(f"ready after {v.ready_s} s (first boot)")
            r = v.sh("id -un; uname -m; . /etc/os-release; echo $VERSION_CODENAME; pwd; echo $SSH_CONNECTION", "dev"); check("ssh as dev", r[0] == 0 and r[1].startswith("dev\nx86_64\ntrixie"), r)
            check("ssh source is the gateway", " 192.168.64.200 22" in r[1] and "192.168.64.1 " in r[1])
            check("reported address", open(f"{v.ctl}/ip.txt").read().strip() == "192.168.64.200")
            r = v.sh("/work/sysemble-guest --version", "dev"); check("sysemble-guest --version runs in the guest", r[0] == 0 and r[1].startswith("sysemble-guest "), r)
            r = v.sh("sudo -n id -u; sudo -n touch /work/by-root; touch /work/by-dev; stat -c %U /work/by-root /work/by-dev", "dev"); check("sudo and /work", r[1].split() == ["0", "dev", "dev"], r)
            st = [os.stat(f"{ST}/work/{f}").st_uid for f in ("by-root", "by-dev")]; check("files in /work belong to the host user", st == [os.getuid()] * 2, st)
            r = v.sh("systemctl --failed --no-legend --plain; systemctl is-system-running; systemd-analyze | head -1", "dev"); check("no failed units", "failed" not in r[1].split("\n")[0], r[1])
            r = v.sh("sudo -n nft list ruleset | wc -l", "dev"); check("no firewall in a normal workspace", r[1] == "0", r)
            d = reach(v, lb); check("network: internet yes, host loopback no", d["net"].startswith("CONNECTED") and d["gw"].startswith("no"), d)
            r = v.sh("getent hosts deb.debian.org | head -1; curl -sS -m 20 -o /dev/null -w '%{http_code}' http://deb.debian.org/debian/dists/trixie/InRelease", "dev", 40); check("DNS and HTTP", r[1].endswith("200"), r)
            r = v.sh("cat /proc/meminfo | sed -n '1p;3p'; df -h / | tail -1; ls /sys/class/net; cat /sys/class/drm/*/status 2>/dev/null | wc -l", "dev"); print("info ", r[1].replace("\n", " | "))
            v.sh("echo kept > ~/kept && sync", "dev")
            t, left = v.powerdown(); check("clean power-off within 10 s", t < 10, f"{t} s"); check("every process exited", all(x is not None for x in left.values()), left)
        key1 = open(f"{ST}/control/host_ed25519.pub").read()
        with Guest("passt", fresh=False) as v:
            v.ready(); print(f"ready after {v.ready_s} s (second boot)"); r = v.sh("cat ~/kept", "dev"); check("second boot of the same disk", r[1] == "kept", r)
            check("host key is kept", open(f"{ST}/control/host_ed25519.pub").read() == key1)
        with Guest("restrict", "sysemble.egress=off") as v:
            v.ready(); d = reach(v, lb); check("egress=off reaches nothing", all(x.startswith("no") for x in d.values()), d)
            r = v.sh("sudo -n nft list ruleset | grep -c 192.168.64.1", "dev"); check("egress=off guest rules are loaded", r[0] == 0 and int(r[1]) > 0, r)
            v.sh("sudo -n nft flush ruleset", "dev"); d = reach(v, lb); check("still nothing after the guest drops its own rules", all(x.startswith("no") for x in d.values()), d)
        with Guest("restrict", "sysemble.repo=ro sysemble.egress=off", repo_ro=True) as v:
            v.ready(); r = v.sh("cat /work/sysemble-guest | wc -c; sudo -n mount -o remount,rw /work; sudo -n touch /work/x; echo rc=$?; sudo -n rm -f /work/by-dev; ls /work/by-dev", "dev")
            check("read-only repository: readable, and not writable even for root", int(r[1].split()[0]) > 1000000 and "rc=1" in r[1] and r[1].endswith("/work/by-dev"), r)
        with Guest("restrict", "sysemble.runner=1") as v:
            v.ready(); r = v.sh("mountpoint -q /work; echo $?", "dev"); check("runner: the repository is not mounted", r[1] == "32", r)
            r = v.sh("sudo -n nft list ruleset", "dev"); check("runner rules are loaded", "drop" in r[1] and "192.168.64.1" in r[1], len(r[1].split("\n")))
            d = reach(v, lb); check("runner reaches nothing", all(x.startswith("no") for x in d.values()), d)
        with Guest("restrict", "sysemble.runner=1 sysemble.norepo=1", repo=False) as v:
            v.ready(); check("runner without a repository", v.sh("ls -A /work 2>/dev/null | wc -l", "dev")[1] == "0", v.ready_s)
    print("SUMMARY", "all checks passed" if not bad else f"{len(bad)} failed: {bad}")
if __name__ == "__main__":
    os.makedirs(ST, exist_ok=True); main(); sys.exit(1 if bad else 0)
