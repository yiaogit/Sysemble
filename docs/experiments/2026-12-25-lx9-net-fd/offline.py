"""passt on a host without any network but lo (run in a network namespace of its own)."""
import os, socket, subprocess as sp, time
print(sp.run("ip -br a; ip route", shell=True, capture_output=True, text=True).stdout.strip() or "(no route)")
a, b = socket.socketpair(); pid = "state/offline.pid"
if os.path.exists(pid): os.unlink(pid)
p = sp.Popen(["passt", "--foreground", "--ipv4-only", "--no-map-gw", "--address", "192.168.64.207", "--netmask", "24", "--gateway", "192.168.64.1", "--dns-forward", "192.168.64.1", "--udp-ports", "none",
              "--tcp-ports", "127.0.0.1/40022:22", "--fd", str(b.fileno()), "--pid", pid], pass_fds=[b.fileno()], stderr=sp.PIPE, text=True)
b.close(); time.sleep(0.5); print("running:", p.poll() is None, "ready:", os.path.exists(pid) and os.path.getsize(pid) > 0); 
if p.poll() is None: socket.create_connection(("127.0.0.1", 40022), 2).close(); print("the port accepts connections")
a.close(); print(p.wait(5), p.stderr.read())
