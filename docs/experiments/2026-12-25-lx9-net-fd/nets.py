"""The two networks with the real image, through the helper's own network code."""
from common import *

def isolated(sv):
    head("a workspace with --egress off, passt not installed")
    with Guest({"egress_off": True}, "sysemble.egress=off", env={"SYSEMBLE_VM_PASST": "/nowhere"}) as v:
        v.ready(); info("netdev", v.at["netdev"]); info("prepare / attached (ms)", (v.at["prepare_ms"], v.at["attached_ms"])); info("ready after (s)", v.ready_s)
        info("info usernet", v.tell("human info usernet").replace("\\r\\n", "\n      "))
        st = os.stat(v.sock); check("the socket file is 0600", st.st_mode & 0o777 == 0o600, v.sock)
        r = v.sh("id -un; echo $SSH_CONNECTION; ip -4 -br a show dev $(ls /sys/class/net | grep ^en)"); check("SSH through the socket", r[1].startswith("dev\n192.168.64.1 "), r[1])
        r = v.sh("sudo -n journalctl -b -o cat -u systemd-networkd | grep -i dhcp"); check("DHCP came first, with the guest's address", "192.168.64.207" in r[1], r[1])
        d = sv.reach(v); check("reaches nothing", all(x.startswith("no") for x in d.values()), d)
        v.sh("sudo -n nft flush ruleset"); d = sv.reach(v); check("reaches nothing without its own firewall either", all(x.startswith("no") for x in d.values()), d)
        t = transfer(v, 200); check("200 MB each way", t["in_ok"] and t["out_ok"], t)
        n = many(v, 8); check("8 sessions at once", n[0] == 8, n); n = many(v, 30); info("30 sessions at once (ok, seconds, errors)", n)
        idle(v); r = sp.run([DRIVER, "serve", v.spec], capture_output=True, text=True, stdin=sp.DEVNULL, env={**os.environ, "SYSEMBLE_VM_PASST": "/nowhere"}); check("a second helper for the same state directory is refused", r.returncode == 4 and "another helper" in r.stderr, (r.returncode, r.stderr.strip()))
        check("the first one still works", v.sh("echo ok")[1] == "ok")
        leftovers(v, v.qemu)
        v.tell("stop"); t = time.time(); r = sp.Popen(v.ssh("echo late"), stdout=sp.PIPE, env={**os.environ, "SHELL": "/bin/sh"}); time.sleep(3); early = r.poll(); v.tell("cont"); o = r.communicate(timeout=20)[0]
        check("a session started while paused waits and then works", early is None and o.strip() == b"late", (early, o))
        t = time.time(); v.tell("system_powerdown"); m = v.event("qemu-ended", 30); check("power-off: QEMU ends, no failure reported", m["failure"] is None and "status: 0" in m["status"], (m, round(time.time() - t, 2)))
        v.event("closed"); check("the socket file is gone", not os.path.exists(v.sock))
    r = sp.run([DRIVER, "connect", v.sock], capture_output=True, text=True, stdin=sp.DEVNULL); check("connect afterwards: exit 3, one line", r.returncode == 3 and r.stderr.count("\n") == 1 and r.stdout == "", r.stderr.strip())

def idle(v):
    env = {**os.environ, "SHELL": "/bin/sh"}; a = sp.Popen(v.ssh("sleep 6"), stdin=sp.PIPE, env=env); b = sp.Popen([DRIVER, "connect", v.sock], stdin=sp.DEVNULL, stdout=sp.DEVNULL); c = socket.socket(socket.AF_UNIX); c.connect(v.sock)
    time.sleep(1); t = cpu(v.p.pid); time.sleep(4); used = round(cpu(v.p.pid) - t, 2); check("open but idle connections cost the helper nothing", used < 0.1, f"{used} s of processor time in 4 s"); a.stdin.close(); a.wait(); b.wait(); c.close()
def sockets(pid): return sum(os.readlink(f"/proc/{pid}/fd/{f}").startswith("socket:") for f in os.listdir(f"/proc/{pid}/fd"))
def leftovers(v, other):
    """Does a session that has ended leave anything open on the host's side?"""
    info("sshd on the sessions it dropped", v.sh("sudo -n journalctl -b -o cat -u ssh | grep -i 'maxstartups\\|drop' | tail -2")[1])
    for wait in (0, 5, 15): time.sleep(wait); info(f"after {wait} s more: sockets of the helper", sockets(v.p.pid)); info("  TCP connections to the port", sp.run(["ss", "-Htan", f"( dport = :{port(v)} or sport = :{port(v)} )"], capture_output=True, text=True).stdout.count("\n"))
def port(v):
    m = re.search(r"127\.0\.0\.1 (\d+) ", v.tell("human info usernet")); return m[1] if m else next(re.search(r"127.0.0.1/(\d+):22", open(f"/proc/{p}/cmdline").read())[1] for p, n in children(v.p.pid) if n.startswith("passt"))
def dhcp_only(sv):
    head("without a net file: DHCP alone")
    for spec, marker in (({"egress_off": True}, "sysemble.egress=off"), ({}, "")):
        with Guest(spec, marker, net=None, address="192.168.64.200") as v:
            v.ready(); ip = open(f"{v.ctl}/ip.txt").read().strip(); r = v.sh("resolvectl dns 2>/dev/null; cat /etc/resolv.conf | grep -v '^#'; ip route | head -1; ip link show dev $(ls /sys/class/net | grep ^en) | grep -o 'mtu [0-9]*'")
            info("the net file the helper left", os.path.exists(f"{v.ctl}/net"))
            check(f"{v.at['netdev'].split(',')[0]}: the guest gets the default address", ip == "192.168.64.200", (ip, r[1]))
            if not spec: d = sv.reach(v); check("names are resolved with the DHCP answer alone", not d["dns"].startswith("no"), d)

def bad_file(sv):
    head("a net file the guest refuses")
    v = Guest({"egress_off": True}, "sysemble.egress=off", net="address=192.168.64.207\n")
    try: v.ready(); check("the guest refuses it", False)
    except RuntimeError as e: check("the guest says what is wrong", "invalid net file" in str(e), str(e).strip())
    info("the helper's log", open(f"{v.logs}/driver.log").read().strip()); v.end()

def outward(sv):
    head("a workspace that may go out")
    r = sp.run([DRIVER, "serve", f"{ST}/spec-out.json"], capture_output=True, text=True, stdin=sp.DEVNULL, env={**os.environ, "SYSEMBLE_VM_PASST": "/nowhere"}) if os.path.exists(f"{ST}/spec-out.json") else None
    with Guest({}) as v:
        shutil.copy(v.spec, f"{ST}/spec-out.json"); v.ready(); kids = dict((n, p) for p, n in children(v.p.pid)); info("children", kids); passt = next(p for n, p in kids.items() if n.startswith("passt"))
        info("netdev", v.at["netdev"]); info("prepare / attached (ms)", (v.at["prepare_ms"], v.at["attached_ms"])); info("ready after (s)", v.ready_s)
        info("passt", open(f"/proc/{passt}/cmdline").read().replace("\0", " "))
        r = v.sh("id -un; echo $SSH_CONNECTION; ip -4 -br a show dev $(ls /sys/class/net | grep ^en)"); check("SSH through the socket", r[1].startswith("dev\n192.168.64.1 "), r[1])
        r = v.sh("sudo -n journalctl -b -o cat -u systemd-networkd | grep -i dhcp"); check("DHCP came first, with the guest's address", "192.168.64.207" in r[1], r[1])
        d = sv.reach(v); check("internet and names yes, the host's own 127.0.0.1 no", d["internet"] == "connected" and not d["dns"].startswith("no") and all(d[k].startswith("no") for k in d if k.startswith("gateway")), d)
        t = transfer(v, 200); check("200 MB each way", t["in_ok"] and t["out_ok"], t); n = many(v, 8); check("8 sessions at once", n[0] == 8, n); n = many(v, 30); info("30 sessions at once (ok, seconds, errors)", n); leftovers(v, passt)
        t = time.time(); v.tell("system_powerdown"); m = v.event("qemu-ended", 30); check("power-off: QEMU ends, no failure reported", m["failure"] is None and "status: 0" in m["status"], (m, round(time.time() - t, 2))); g = gone_after([passt]); check("passt has gone", g is not None, g)
    r = sp.run([DRIVER, "serve", f"{ST}/spec-out.json"], capture_output=True, text=True, stdin=sp.DEVNULL, env={**os.environ, "SYSEMBLE_VM_PASST": "/nowhere"}); check("without passt it is refused before anything starts", r.returncode == 3 and "--egress off" in r.stderr, r.stderr.strip())
    with Guest({}) as v:
        v.ready(); passt = next(p for p, n in children(v.p.pid) if n.startswith("passt")); t = time.time(); os.kill(passt, 9); m = v.event("network-failed"); check("passt is killed: reported", "signal: 9" in m["reason"], (m["reason"], round((time.time() - t) * 1000)))

def killed(sv):
    head("kill -9 of the helper")
    for spec, marker, paused in (({}, "", False), ({}, "", True), ({"egress_off": True}, "sysemble.egress=off", True)):
        v = Guest(spec, marker).ready(); s = sp.Popen(v.ssh("sleep 100"), env={**os.environ, "SHELL": "/bin/sh"}, stderr=sp.DEVNULL); time.sleep(1); kids = children(v.p.pid)
        if paused: v.tell("stop")
        v.p.kill(); v.p.wait(); g = gone_after([p for p, _ in kids]); check(f"everything has gone ({[n for _, n in kids]}, paused={paused})", g is not None, f"{g} ms")
        try: e = s.wait(5)
        except sp.TimeoutExpired: e = None; s.kill()
        check("the open ssh ends", e == 255, e); left = os.path.exists(v.sock); info("the socket file is left behind", left)
        r = sp.run([DRIVER, "connect", v.sock], capture_output=True, text=True, stdin=sp.DEVNULL); check("connect to it: exit 3, one line", r.returncode == 3 and r.stderr.count("\n") == 1, r.stderr.strip()); v.end()
    with Guest({"egress_off": True}, "sysemble.egress=off") as v: v.ready(); check("the next start replaces the file", v.sh("echo ok")[1] == "ok")

if __name__ == "__main__":
    os.makedirs(ST, exist_ok=True)
    with Services() as sv:
        for name in sys.argv[1:] or ("isolated", "dhcp_only", "bad_file", "outward", "killed"): globals()[name](sv)
    print("\nSUMMARY", "all checks passed" if not bad else f"{len(bad)} failed: {bad}"); sys.exit(1 if bad else 0)
