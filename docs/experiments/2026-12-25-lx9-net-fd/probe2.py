"""passt without a parent-death signal: does the closed socket alone end it when its parent is killed?"""
import os, re, signal, socket, subprocess as sp, sys, time
HERE = os.path.dirname(os.path.abspath(__file__))
code = r'''
import os, socket, subprocess as sp, time
a, b = socket.socketpair()
with socket.socket() as p: p.bind(("127.0.0.1", 0)); port = p.getsockname()[1]
p = sp.Popen(["passt", "-f", "-q", "-4", "--no-map-gw", "-a", "192.168.64.200", "-n", "24", "-g", "192.168.64.1", "-t", f"127.0.0.1/{port}:22", "--fd", str(b.fileno())], pass_fds=[b.fileno()])
b.close(); time.sleep(0.3); print(p.pid, flush=True); time.sleep(60)
'''
h = sp.Popen([sys.executable, "-c", code], stdout=sp.PIPE, text=True); pid = int(h.stdout.readline())
assert os.path.exists(f"/proc/{pid}"); t = time.time(); h.kill(); h.wait()
while os.path.exists(f"/proc/{pid}") and time.time() - t < 3: time.sleep(0.001)
print("passt without a parent-death signal, parent killed:", f"gone after {round((time.time() - t) * 1000)} ms" if not os.path.exists(f"/proc/{pid}") else "STILL THERE")
