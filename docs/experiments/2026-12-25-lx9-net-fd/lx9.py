"""LX9: a closed runner started with --net-fd, the runtime's forwarder unchanged at the other end."""
from common import *
NET9 = "address=192.168.127.2/24\ngateway=192.168.127.1\ndns=192.168.127.1\n"; MAC = "02:33:00:00:00:02"
def runner(spec=None, **k): return Guest({"runner": True, "net_fd": 3, **(spec or {})}, "sysemble.runner=1", net=NET9, address="192.168.127.2", lx9=True, mac=MAC, **k)
def stats(v): return {k: int(n) for k, n in re.findall(r"(\w+): (\d+)", v.tell("stats", "stats"))}
def some(s, *names): return {n: s[n] for n in names}
LOSS = ("rto_retransmits", "fast_retransmits", "out_of_order", "zero_window_probes", "conns_reset", "conns_failed")

def basic(sv):
    head("address, SSH, what goes over the wire")
    trace = f"{ST}/frames.txt"
    with runner({"trace": trace}) as v:
        v.ready(); info("netdev", v.at["netdev"]); info("QEMU's descriptor 3 is", os.readlink(f"/proc/{v.qemu}/fd/3")); info("the helper still holds it", os.path.exists(f"/proc/{children(v.p.pid)[0][0]}/fd/3")); info("ready after (s)", v.ready_s)
        r = v.sh("id -un; echo $SSH_CONNECTION; ip -4 -br a show dev $(ls /sys/class/net | grep ^en); ip link show dev $(ls /sys/class/net | grep ^en) | grep -o 'mtu [0-9]*\\|ether [0-9a-f:]*'"); check("SSH through the forwarder", r[1].startswith("dev\n192.168.127.1 ") and MAC in r[1], r[1])
        r = v.sh("sudo -n journalctl -b -o cat -u systemd-networkd | grep -i dhcp"); check("DHCP from the forwarder", "192.168.127.2" in r[1], r[1])
        d = sv.reach(v, "192.168.127.1"); check("reaches nothing", all(x.startswith("no") for x in d.values()), d)
        v.sh("sudo -n nft flush ruleset"); d = sv.reach(v, "192.168.127.1"); check("reaches nothing without its own firewall either", all(x.startswith("no") for x in d.values()), d)
        v.sh("head -c 3000000 /dev/zero"); v.sh("cat > /dev/null", data=bytes(3000000)); s = stats(v); check("the forwarder gave the address", s["dhcp_offers"] >= 1 and s["dhcp_acks"] >= 1 and s["dhcp_naks"] == 0, s)
        off = v.sh("sudo -n ethtool -k $(ls /sys/class/net | grep ^en) 2>/dev/null | grep -E '^(tcp-seg|generic-seg|generic-rec|tx-check|rx-check)'")[1]; info("offloads in the guest", off.replace("\n", ", "))
    L = [l.split(None, 2) for l in open(trace)]; info("first frames", "\n      " + "      ".join(open(trace).readlines()[:16]))
    big = max(int(m[1]) for l in open(trace) for m in [re.search(r"len=(\d+)", l)] if m); info("largest TCP frame in either direction", big); info("frames", len(L))

def load(sv):
    head("load")
    with runner() as v:
        v.ready(); a = stats(v); t = transfer(v, 200); b = stats(v); check("200 MB each way", t["in_ok"] and t["out_ok"], t); info("losses", {n: b[n] - a[n] for n in LOSS}); info("send buffer (getsockopt)", v.first["send_buffer"])
        n = many(v, 8); check("8 sessions at once", n[0] == 8, n); n = many(v, 20); info("20 sessions at once: the forwarder takes 16 (ok, seconds, errors)", n); info("counters", stats(v))

def slow(sv):
    head("the forwarder stops for a while, then goes on")
    with runner() as v:
        v.ready(); v.sh("head -c 400M /dev/urandom > /var/tmp/blob; sync"); w = v.sh("sha256sum < /var/tmp/blob")[1].split(" ")[0]; a = stats(v); h = hashlib.sha256(); n = 0; stopped = False
        p = sp.Popen(v.ssh("cat /var/tmp/blob"), stdout=sp.PIPE, env={**os.environ, "SHELL": "/bin/sh"})
        while b := p.stdout.read1(1 << 20):
            h.update(b); n += len(b)
            if n > 50 << 20 and not stopped:
                stopped = True; c = cpu(v.qemu); os.kill(v.p.pid, signal.SIGSTOP); time.sleep(5); used = round(cpu(v.qemu) - c, 2); os.kill(v.p.pid, signal.SIGCONT)
        p.wait(); b = stats(v); check("guest to host: the transfer survives 5 s without the forwarder", h.hexdigest() == w, f"{n >> 20} MB"); info("QEMU's processor time in those 5 s", used); info("losses", {k: b[k] - a[k] for k in LOSS})
        blob = os.urandom(1 << 20) * 400; want = hashlib.sha256(blob).hexdigest(); a = stats(v); p = sp.Popen(v.ssh("sha256sum"), stdin=sp.PIPE, stdout=sp.PIPE, env={**os.environ, "SHELL": "/bin/sh"})
        def feed(): p.stdin.write(blob); p.stdin.close()
        t = threading.Thread(target=feed); t.start(); time.sleep(0.3); os.kill(v.p.pid, signal.SIGSTOP); time.sleep(5); os.kill(v.p.pid, signal.SIGCONT); t.join(); got = p.stdout.read().decode().split(" ")[0]; p.wait(); b = stats(v)
        check("host to guest: the same", got == want); info("losses", {k: b[k] - a[k] for k in LOSS})
        v.tell("stop"); time.sleep(0.2); a = stats(v); p = sp.Popen(v.ssh("echo late"), stdout=sp.PIPE, stderr=sp.PIPE, env={**os.environ, "SHELL": "/bin/sh"}); time.sleep(4); early = p.poll(); v.tell("cont"); o = p.communicate(timeout=30); check("a session started while the machine is paused works once it runs", early is None and o[0].strip() == b"late", (early, o))

def gone(sv):
    head("the forwarder goes away; then QEMU")
    with runner() as v:
        v.ready(); s = sp.Popen(v.ssh("sleep 100"), env={**os.environ, "SHELL": "/bin/sh"}, stderr=sp.DEVNULL); time.sleep(1); v.tell("drop-forwarder", "event"); c = cpu(v.qemu); time.sleep(5); used = round(cpu(v.qemu) - c, 2)
        try: e = s.wait(5)
        except sp.TimeoutExpired: e = None; s.kill()
        check("the open ssh ends", e == 255, e); check("QEMU runs on without spinning", alive(v.qemu) and used < 0.5, f"{used} s of processor time in 5 s"); info("info network", v.tell("human info network"))
        v.tell("system_powerdown"); m = v.event("qemu-ended", 30); check("power-off still works", "status: 0" in m["status"], m); info("QEMU's log", open(f"{v.logs}/qemu.log").read().strip())
    with runner() as v:
        v.ready(); a = stats(v); os.kill(v.qemu, 9); m = v.event("qemu-ended"); v.event("helper-ended"); time.sleep(1); b = stats(v); info("QEMU killed; frames the forwarder sent since", b["frames_out"] - a["frames_out"])
        t = time.time(); r = sp.run(v.ssh("true"), capture_output=True, text=True, timeout=90, env={**os.environ, "SHELL": "/bin/sh"}); info("a new ssh then", (r.returncode, r.stderr.strip().split("\n")[-1], f"{time.time() - t:.1f} s"))
        r = sp.run(v.ssh("true"), capture_output=True, text=True, timeout=90, env={**os.environ, "SHELL": "/bin/sh"}); info("and one more", (r.returncode, r.stderr.strip().split("\n")[-1]))
    v = runner().ready(); h = children(v.p.pid); g = [p for p, _ in h] + [p for x, _ in h for p, _ in children(x)]; v.p.kill(); v.p.wait(); t = gone_after(g); check("kill -9 of the runtime: helper and QEMU have gone", t is not None, f"{t} ms, {len(g)} processes"); v.end()

def fit(size):
    """Frames of 1514 bytes that wait between a connected pair, with this SO_SNDBUF and with this net.unix.max_dgram_qlen."""
    code = f"import socket;a,b=socket.socketpair(socket.AF_UNIX,socket.SOCK_DGRAM);a.setblocking(False);a.setsockopt(1,7,{size});n=0\ntry:\n  while True: a.send(bytes(1514)); n+=1\nexcept BlockingIOError: print(n)"
    return {q: int(sp.run(["unshare", "-rn", "sh", "-c", f'echo {q} > /proc/sys/net/unix/max_dgram_qlen && exec python3 -c "$0"', code], capture_output=True, text=True).stdout) for q in (10, 512)}
def small(sv):
    head("smaller send buffers: 212992 is what a host with the usual net.core.wmem_max allows")
    for size in (212992, 16384):
        info(f"SO_SNDBUF {size}: frames that fit, by max_dgram_qlen", fit(size))
        with runner({"send_buffer": size}) as v:
            v.ready(); a = stats(v); t = transfer(v, 100); b = stats(v); check(f"getsockopt says {v.first['send_buffer']}: ready after {v.ready_s} s, 100 MB each way", t["in_ok"] and t["out_ok"], t); info("losses", {n: b[n] - a[n] for n in LOSS})

if __name__ == "__main__":
    os.makedirs(ST, exist_ok=True)
    with Services() as sv:
        for name in sys.argv[1:] or ("basic", "load", "slow", "gone", "small"): globals()[name](sv)
    print("\nSUMMARY", "all checks passed" if not bad else f"{len(bad)} failed: {bad}"); sys.exit(1 if bad else 0)
