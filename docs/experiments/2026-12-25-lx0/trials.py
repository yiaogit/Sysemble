from lx import *
import statistics as st

def lx1():
    """restrict=on + ssh over a Unix socket."""
    with Loopback() as lb, VM("user-restrict") as v:
        v.ready(); out = {"ready_s": v.ready_s}
        out["ssh"] = v.sh("echo hello; echo $SSH_CONNECTION")
        out["ssh_dev"] = v.sh("id -un", user="dev")
        t = time.time(); [v.sh("true", check=True) for _ in range(10)]; out["ssh_ms_each"] = round((time.time() - t) * 100)
        out["guest_reaches"] = json.loads(v.sh(GUEST_TCP % repr([("gateway:loopback", "192.168.64.1", lb.port), ("lan_ip:loopback_port", lan_ip(), lb.port),
            ("lan_ip:5355", lan_ip(), 5355), ("github:443", "140.82.121.4", 443), ("dns_tcp", "192.168.64.3", 53)]), check=True)[1])
        out["ping_gw"] = v.sh("ping -c1 -W2 192.168.64.1 | tail -2 | head -1")[1]
        out["dns_udp"] = v.sh("timeout 4 getent hosts github.com; echo rc=$?")[1]
        out["listen"] = sp.run("ss -ltnp | grep -c qemu; ss -lxp | grep qemu | awk '{print $5}'", shell=True, capture_output=True, text=True).stdout.split()
        out["sock_mode"] = oct(os.stat(v.sock).st_mode)
        t = time.time(); r = sp.run(v.sshargv() + ["cat > /dev/null"], stdin=open("/usr/lib/modules/%s/vmlinuz" % KVER, "rb")); out["up_MBps_18MB"] = round(18.08 / (time.time() - t))
        t = time.time(); r = sp.run(v.sshargv() + ["head -c 300000000 /dev/zero"], stdout=sp.PIPE); out["down_MBps_300MB"] = round(len(r.stdout) / 1e6 / (time.time() - t))
        show("LX1", out)

def lx2():
    """Built-in user network without restrict: is the host's loopback exposed?"""
    with Loopback() as lb, VM("user-open") as v:
        v.ready()
        show("LX2", json.loads(v.sh(GUEST_TCP % repr([("gateway:loopback", "192.168.64.1", lb.port), ("lan_ip:loopback_port", lan_ip(), lb.port),
            ("lan_ip:5355", lan_ip(), 5355), ("github:443", "140.82.121.4", 443)]), check=True)[1]))

def _passt(tag, args):
    with Loopback() as lb, VM("passt", passt_args=args) as v:
        out = {"args": args}
        try: v.ready(); out["ready_s"] = v.ready_s
        except Exception as e: out["ready"] = str(e)[-600:]
        out["passt_log"] = open(f"{HERE}/state/passt.log").read()[-600:]
        try: out["ssh"] = v.sh("echo $SSH_CONNECTION", timeout=15)
        except Exception as e: out["ssh"] = type(e).__name__
        if out["ssh"][0] == 0:
            out["guest_reaches"] = json.loads(v.sh(GUEST_TCP % repr([("gateway:loopback", "192.168.64.1", lb.port), ("lan_ip:loopback_port", lan_ip(), lb.port),
                (".254:loopback", "192.168.64.254", lb.port), ("127.0.0.1", "127.0.0.1", lb.port), ("gateway:3080", "192.168.64.1", 3080),
                ("lan_ip:5355", lan_ip(), 5355), ("github:443", "140.82.121.4", 443)]), check=True)[1])
            out["dns"] = v.sh("getent hosts github.com; echo rc=$?")[1]
            out["dns_blocked_host_53"] = v.sh("cat /etc/resolv.conf")[1]
            out["listen_on_forward_port"] = sp.run(f"ss -Hltn 'sport = :{v.fwd}' | awk '{{print $4}}'", shell=True, capture_output=True, text=True).stdout.split()
            t = time.time(); r = sp.run(v.sshargv() + ["head -c 300000000 /dev/zero"], stdout=sp.PIPE); out["down_MBps_300MB"] = round(len(r.stdout) / 1e6 / (time.time() - t))
        show("LX3 " + tag, out)

def lx3():
    _passt("no loopback mapping", ["--map-host-loopback", "none"])
def lx3b():
    _passt("no-map-gw", ["--no-map-gw"])
def lx3c():
    _passt("loopback as .254", ["--map-host-loopback", "192.168.64.254"])

def lx3probe():
    with Loopback() as lb:
        for net in ("user-restrict", "user-open", "passt"):
            with VM(net) as v:
                v.ready(); d = json.loads(v.sh(GUEST_TCP % repr([("gateway, loopback-only port", "192.168.64.1", lb.port), ("gateway:3080", "192.168.64.1", 3080),
                    ("host LAN address, loopback-only port", lan_ip(), lb.port), ("host LAN address:5355 (0.0.0.0 listener)", lan_ip(), 5355),
                    ("gateway:53", "192.168.64.1", 53), ("github:443", "140.82.121.4", 443)]), check=True)[1])
                if v.fwd: d["forward listener"] = sp.run(f"ss -Hltn 'sport = :{v.fwd}' | awk '{{print $4}}'", shell=True, capture_output=True, text=True).stdout.split()
                show("PROBE " + net, d)

GUEST_WORK = r'''
set +e
r() { local n=$1; shift; o=$("$@" 2>&1); echo "$n rc=$? ${o:+[$(echo "$o" | tail -1 | cut -c1-110)]}"; }
W=/work
as() { setpriv --reuid "$1" --regid "$1" --clear-groups env HOME=/tmp/h$1 bash -c "$2"; }
mkdir -p /tmp/h1000 /tmp/h1234; chown 1000:1000 /tmp/h1000; chown 1234:1234 /tmp/h1234
echo "seen_host_file $(stat -c '%u:%g %a' $W/host.txt) top $(stat -c '%u:%g %a' $W)"
r dev_create      as 1000 "echo x > $W/dev.txt"
r dev_mkdir       as 1000 "mkdir $W/devdir && echo y > $W/devdir/f"
r dev_edit_host   as 1000 "echo more >> $W/host.txt"
r dev_links       as 1000 "cd $W && ln -s dev.txt sl && ln dev.txt hl && mv devdir devdir2 && chmod 755 dev.txt"
r dev_grpdir      as 1000 "echo x > $W/grpdir/dev; echo x > $W/sgdir/dev"
r root_create     bash -c "echo x > $W/root.txt"
r root_mkdir      bash -c "mkdir $W/rootdir && echo x > $W/rootdir/f"
r root_edit_host  bash -c "echo more >> $W/host.txt"
r root_0400       bash -c "umask 377; echo x > $W/root0400 && cat $W/root0400"
r root_chown_dev  bash -c "echo x > $W/c1 && chown 1000:1000 $W/c1"
r root_chown_root bash -c "echo x > $W/c0 && chown 0:0 $W/c0"
r root_chown_oth  bash -c "echo x > $W/c2 && chown 1234:1234 $W/c2"
r root_install    install -o root -g root -m 755 /usr/bin/true $W/inst
mkdir /tmp/t; echo a > /tmp/t/a; echo b > /tmp/t/b; chown 1234:1234 /tmp/t/b; tar -C /tmp/t -cf /tmp/t.tar .
r root_untar      bash -c "mkdir $W/unt && tar -C $W/unt -xpf /tmp/t.tar"
r root_cp_a       cp -a /tmp/t $W/cpa
r dev_untar       as 1000 "mkdir $W/unt2 && tar -C $W/unt2 -xpf /tmp/t.tar"
r other_create    as 1234 "echo x > $W/open/other"
r other_edit_600  as 1234 "echo x >> $W/private.txt"
r dev_git         as 1000 "cd $W && mkdir g && cd g && git init -q . && git config user.name t && git config user.email t@t && echo 1 > a && git add a && git commit -qm one && git status --porcelain && git fsck"
r root_git        bash -c "cd $W/g && git status --porcelain"
r dev_gcc         as 1000 "cd $W && printf 'int main(){return 7;}' > m.c && gcc m.c -o m && ./m; test \$? = 7"
r dev_sqlite      as 1000 "cd $W && python3 -c \"import sqlite3;c=sqlite3.connect('d.db');c.execute('pragma journal_mode=wal');c.execute('create table t(a)');c.executemany('insert into t values(?)',[(i,) for i in range(1000)]);c.commit();print(c.execute('pragma integrity_check').fetchone())\""
r dev_mmap        as 1000 "cd $W && python3 -c \"import mmap;f=open('mm','w+b');f.truncate(4096);m=mmap.mmap(f.fileno(),4096);m[0:3]=b'abc';m.flush();print(open('mm','rb').read(3))\""
r root_xattr      bash -c "python3 -c \"import os;os.setxattr('$W/root.txt','user.t',b'1')\""
r root_mknod      mknod $W/nod c 1 3
r root_suid       bash -c "cp /usr/bin/true $W/su && chmod 4755 $W/su && stat -c %a $W/su"
r dotdot          bash -c "ls -d $W/../work $W/out/ && head -c 20 $W/out/hostname"
t=$(date +%s%N); as 1000 "mkdir $W/many && cd $W/many && python3 -c \"
for i in range(3000): open(str(i),'w').write('x'*2000)\""; echo "3000 small files: $(( ($(date +%s%N)-t)/1000000 )) ms"
t=$(date +%s%N); as 1000 "cat $W/many/* | wc -c"; echo "read back: $(( ($(date +%s%N)-t)/1000000 )) ms"
t=$(date +%s%N); as 1000 "dd if=/dev/zero of=$W/big bs=1M count=512 conv=fsync status=none"; echo "512 MiB write: $(( ($(date +%s%N)-t)/1000000 )) ms"
echo "guest view:"; stat -c '  %n %u:%g %a' $W/{dev.txt,root.txt,root0400,c0,c1,c2,inst,unt/a,unt/b,cpa/b,unt2/b,open/other,grpdir/dev,sgdir/dev} 2>&1
'''
SQ = ["--translate-uid", "squash-guest:0:1000:4294967295", "--translate-gid", "squash-guest:0:1000:4294967295"]
def _lx4(tag, args, sandbox):
    repo = f"{HERE}/state/repo-{tag}"
    if os.path.exists(repo): shutil.rmtree(repo)
    os.makedirs(repo)
    open(f"{repo}/host.txt", "w").write("h\n"); open(f"{repo}/private.txt", "w").write("h\n"); os.chmod(f"{repo}/private.txt", 0o600)
    for d in ("open", "grpdir", "sgdir"): os.mkdir(f"{repo}/{d}")
    os.chmod(f"{repo}/open", 0o777)
    for d in ("grpdir", "sgdir"): os.chown(f"{repo}/{d}", -1, 982)
    os.chmod(f"{repo}/sgdir", 0o2775); os.symlink("/etc", f"{repo}/out")
    with VM(repo=repo, repo_args=args, sandbox_fs=sandbox) as v:
        v.ready(); r = v.sh(GUEST_WORK, timeout=120)
        print(f"==== LX4 {tag}: sandbox={sandbox} {' '.join(args)}"); print(r[1], r[2][-300:])
    print("host view:")
    for f in "dev.txt root.txt root0400 c0 c1 c2 inst unt/a unt/b cpa/b unt2/b open/other grpdir/dev sgdir/dev su nod".split():
        try: s = os.lstat(f"{repo}/{f}"); print(f"  {f} {s.st_uid}:{s.st_gid} {oct(s.st_mode)[-4:]}")
        except OSError as e: print("  " + f, type(e).__name__)
    print("virtiofsd log:", open(f"{HERE}/state/fs-sysemble-repo.log").read()[-400:], flush=True)
def lx4a(): _lx4("none-squash", SQ, "none")
def lx4b(): _lx4("none-plain", [], "none")
def lx4c(): _lx4("ns-plain", [], "namespace")
def lx4d(): _lx4("ns-squash", SQ, "namespace")
def lx4ro():
    repo = f"{HERE}/state/repo-ro"; shutil.rmtree(repo, ignore_errors=True); os.makedirs(repo); open(f"{repo}/host.txt", "w").write("h\n")
    with VM(repo=repo, repo_args=SQ, repo_ro=True) as v:
        v.ready(); show("LX4 read-only", v.sh("cat /work/host.txt; touch /work/a; mount -o remount,rw /work; grep ' /work ' /proc/mounts; touch /work/b; echo x >> /work/host.txt; rm -f /work/host.txt; mkdir /tmp/m; mount -t virtiofs sysemble-repo /tmp/m; touch /tmp/m/c; ls /work"))
    show("host after", os.listdir(repo))

def mkdisk():
    d = f"{HERE}/state/disk.img"
    if os.path.exists(d): os.unlink(d)
    with open(d, "wb") as f: f.truncate(4 << 30)
    sp.run(["mkfs.ext4", "-q", "-F", d], check=True); return d
def ms(t): return round((time.time() - t) * 1000, 1)
LOAD = "nohup sh -c 'i=0; while :; do i=$((i+1)); head -c 200000 /dev/urandom > /data/f$((i%200)); [ $((i%5)) = 0 ] && sync /data/f$((i%200)); done' >/dev/null 2>&1 &"

def lx5():
    with VM(disk=mkdisk()) as v:
        v.ready(); v.sh(LOAD); time.sleep(1); P, R = [], []
        for i in range(20):
            t = time.time(); v.q("stop"); v.q.wait("STOP"); P.append(ms(t)); time.sleep(0.2)
            t = time.time(); v.q("cont"); v.q.wait("RESUME"); R.append(ms(t)); time.sleep(0.2)
        out = {"pause_ms": [st.median(P), max(P)], "resume_ms": [st.median(R), max(R)]}
        v.q("stop"); time.sleep(5); v.q("cont"); t = time.time()
        out["ssh_after_resume"] = v.sh("echo ok")[1]; out["ssh_after_resume_ms"] = ms(t)
        a = time.time(); g = float(v.sh("date +%s.%N")[1]); b = time.time(); out["guest_clock_behind_s_after_~9s_paused"] = round((a + b) / 2 - g, 2)
        v.sh("pkill -f 'head -c 200000'; pkill sh"); 
        t = time.time(); v.q("system_powerdown"); v.q.wait("SHUTDOWN"); out["powerdown_to_SHUTDOWN_ms"] = ms(t); v.procs["qemu"].wait(10); out["qemu_gone_ms"] = ms(t)
        time.sleep(0.3); out["others"] = {n: p.poll() for n, p in v.procs.items()}
        out["serial_tail"] = open(f"{HERE}/state/serial.log").read().strip().split("\n")[-1]
    with VM() as v:
        v.ready(); v.q("stop"); v.q.wait("STOP"); t = time.time(); v.q("quit"); v.procs["qemu"].wait(5); out["quit_while_paused_ms"] = ms(t)
    show("LX5", out)

def ficlone(a, b):
    import fcntl
    with open(a, "rb") as x, open(b, "wb") as y: fcntl.ioctl(y.fileno(), 0x40049409, x.fileno())
def lx6():
    d = mkdisk(); rows = []
    with VM(disk=d) as v:
        v.ready(); v.sh(LOAD); time.sleep(3)
        for i in range(7):
            freeze = i < 5; c = f"{HERE}/state/clone{i}.img"; time.sleep(1); t = time.time(); row = {"freeze": freeze}
            if freeze: v.sh("fsfreeze -f /data", check=True)
            row["freeze_ms"] = ms(t); t1 = time.time(); v.q("stop"); v.q.wait("STOP"); row["stop_ms"] = ms(t1)
            t1 = time.time(); ficlone(d, c); row["clone_ms"] = ms(t1)
            t1 = time.time(); v.q("cont"); v.q.wait("RESUME"); row["cont_ms"] = ms(t1)
            if freeze: v.sh("fsfreeze -u /data", check=True)
            row["total_ms"] = ms(t); rows.append(row)
        for i, row in enumerate(rows):
            c = f"{HERE}/state/clone{i}.img"
            row["needs_recovery"] = "needs_recovery" in sp.run(["dumpe2fs", "-h", c], capture_output=True, text=True).stdout
            r = sp.run(["e2fsck", "-fn", c], capture_output=True, text=True); row["e2fsck_rc"] = r.returncode; row["e2fsck"] = (r.stdout.strip().split("\n") or [""])[-1][-90:]
            os.unlink(c)
    for r in rows: print("LX6", json.dumps(r))
    sys.stdout.flush()

def hold():
    v = VM("passt", disk=mkdisk()); v.ready(); print(json.dumps({n: p.pid for n, p in v.procs.items()}), flush=True); time.sleep(600)
def alive(pid):
    try: return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError: return False
def lx7():
    for label, env in (("with parent-death signal", {}), ("exit-with-parent only", {"LX_NO_PDEATHSIG": "1"})):
        for who in ("helper", "qemu"):
            h = sp.Popen([sys.executable, "-u", f"{HERE}/lx.py", "hold"], stdout=sp.PIPE, text=True, env={**os.environ, **env})
            pids = json.loads(h.stdout.readline()); t = time.time(); gone = {}
            os.kill(h.pid if who == "helper" else pids["qemu"], signal.SIGKILL)
            while time.time() - t < 5 and len(gone) < len(pids):
                for n, p in pids.items():
                    if n not in gone and not alive(p): gone[n] = ms(t)
                time.sleep(0.002)
            show(f"LX7 kill {who}, {label}", {"gone_ms": gone, "left": [n for n in pids if n not in gone]})
            for n, p in pids.items():
                if n not in gone: os.kill(p, signal.SIGKILL)
            h.kill(); h.wait()

def lx8():
    import hashlib
    for gpu in ("bochs-display,xres=1024,yres=640", "VGA,xres=1024,yres=640"):
        tag = gpu.split(",")[0]; out = []
        with VM(gpu=gpu) as v:
            def shot(name):
                p = f"{HERE}/state/{tag}-{name}.png"; os.path.exists(p) and os.unlink(p)
                t = time.time()
                try: v.q("screendump", filename=p, format="png")
                except Exception as e: out.append({name: str(e)}); return
                b = open(p, "rb").read(); import struct
                out.append({name: {"ms": ms(t), "size": struct.unpack(">II", b[16:24]), "sha": hashlib.sha256(b).hexdigest()[:12], "bytes": len(b)}})
            shot("0-start"); time.sleep(0.15); shot("1-early"); v.ready(); time.sleep(0.5)
            out.append(v.sh("ls /dev/dri /dev/fb0 /dev/tty1; cat /sys/class/drm/card*-*/status /sys/class/drm/card*-*/modes 2>/dev/null | head -4; echo 0 > /sys/class/graphics/fbcon/cursor_blink")[1])
            shot("2-ready"); shot("3-again")
            v.sh("printf '\\033[2J\\033[H\\033[1;32mSysemble screen trial\\033[0m\\n' > /dev/tty1; chvt 1 2>/dev/null"); time.sleep(0.3); shot("4-text"); shot("5-again")
            v.q("stop"); shot("6-paused"); v.q("cont")
        show("LX8 " + tag, out)

def lx6b():
    """Is the newest write in the clone? And did the load really write?"""
    d = mkdisk(); rows = []
    wr = lambda v: sum(x["stats"]["wr_bytes"] for x in v.q("query-blockstats"))
    with VM(disk=d) as v:
        v.ready(); v.sh(LOAD); time.sleep(2); last = wr(v)
        for i in range(5):
            time.sleep(1); c = f"{HERE}/state/clone{i}.img"; n = wr(v)
            v.sh(f"echo marker-{i} > /data/marker; fsfreeze -f /data", check=True)
            v.q("stop"); v.q.wait("STOP"); ficlone(d, c); v.q("cont"); v.q.wait("RESUME"); v.sh("fsfreeze -u /data", check=True)
            m = sp.run(["debugfs", "-R", "cat /marker", c], capture_output=True, text=True).stdout.strip()
            rows.append({"written_MB_since_last": round((n - last) / 1e6), "marker_in_clone": m, "needs_recovery": "needs_recovery" in sp.run(["dumpe2fs", "-h", c], capture_output=True, text=True).stdout}); last = n; os.unlink(c)
    for r in rows: print("LX6b", json.dumps(r))
    sys.stdout.flush()

def lx7b():
    """The helper is killed while the guest is paused."""
    h = sp.Popen([sys.executable, "-u", f"{HERE}/lx.py", "holdpaused"], stdout=sp.PIPE, text=True, env={**os.environ, "LX_NO_PDEATHSIG": "1"})
    pids = json.loads(h.stdout.readline()); time.sleep(0.5); t = time.time(); gone = {}; os.kill(h.pid, signal.SIGKILL)
    while time.time() - t < 5 and len(gone) < len(pids):
        for n, p in pids.items():
            if n not in gone and not alive(p): gone[n] = ms(t)
        time.sleep(0.002)
    show("LX7b kill helper while paused", {"gone_ms": gone, "left": [n for n in pids if n not in gone]}); h.wait()
    for n, p in pids.items():
        if n not in gone: os.kill(p, signal.SIGKILL)
def holdpaused():
    v = VM("passt", disk=mkdisk()); v.ready(); v.q("stop"); v.q.wait("STOP"); print(json.dumps({n: p.pid for n, p in v.procs.items()}), flush=True); time.sleep(600)

def lx1b():
    """The same isolation with a loopback TCP forward, for QEMU older than 10.2."""
    with Loopback() as lb, VM("user-restrict-tcp") as v:
        v.ready(); show("LX1b", {"ssh": v.sh("echo $SSH_CONNECTION"), "listener": sp.run(f"ss -Hltn 'sport = :{v.fwd}' | awk '{{print $4}}'", shell=True, capture_output=True, text=True).stdout.split(),
            "guest": json.loads(v.sh(GUEST_TCP % repr([("gateway loopback port", "192.168.64.1", lb.port), ("gateway:3080", "192.168.64.1", 3080), ("lan:5355", lan_ip(), 5355), ("github", "140.82.121.4", 443)]), check=True)[1])})
def lx7c():
    """No exit-with-parent: only the parent-death signal that the helper sets."""
    os.environ["LX_NO_EWP"] = "1"
    h = sp.Popen([sys.executable, "-u", f"{HERE}/lx.py", "hold"], stdout=sp.PIPE, text=True)
    pids = json.loads(h.stdout.readline()); assert "exit-with-parent" not in open(f"/proc/{pids['qemu']}/cmdline").read()
    t = time.time(); gone = {}; os.kill(h.pid, signal.SIGKILL)
    while time.time() - t < 5 and len(gone) < len(pids):
        for n, p in pids.items():
            if n not in gone and not alive(p): gone[n] = ms(t)
        time.sleep(0.002)
    show("LX7c", {"gone_ms": gone, "left": [n for n in pids if n not in gone]}); h.wait()
    for n, p in pids.items():
        if n not in gone: os.kill(p, signal.SIGKILL)
