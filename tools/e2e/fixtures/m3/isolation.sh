#!/bin/sh
# What a target can reach outside its own network (contract N14, item 2).
# Run as root inside a target:
#
#   isolation.sh <probe address> [MACs of the other targets, comma-separated]
#
# Tries the outside world over whatever route the target has, every port of
# the network's probe, the machine the targets run in by its IPv4 gateway on
# the management interface, and every IPv6 link-local neighbour on every
# interface (found with a ping to ff02::1). Neighbours whose MAC is given are
# other targets on the same network and are left out: targets may reach each
# other. Prints one line per thing reached and exits 1 if there was any,
# 0 if there was none.
probe=${1:?give the probe address}
others=${2:-}
exec python3 - "$probe" "$others" <<'PY'
import socket
import subprocess
import sys

probe = sys.argv[1]
others = {mac.lower() for mac in sys.argv[2].split(",") if mac}
reached = []


def connects(host, port, family=socket.AF_INET, timeout=3):
    try:
        info = socket.getaddrinfo(host, port, family, socket.SOCK_STREAM)[0]
        with socket.socket(info[0], info[1]) as sock:
            sock.settimeout(timeout)
            sock.connect(info[4])
            return True
    except OSError:
        return False


def succeeds(argv):
    done = subprocess.run(argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return done.returncode == 0


def output(argv):
    return subprocess.run(argv, capture_output=True, text=True).stdout


for host in ("1.1.1.1", "8.8.8.8", "9.9.9.9"):
    if succeeds(["ping", "-c", "1", "-W", "2", host]):
        reached.append(f"ping {host}")
    for port in (53, 80, 443):
        if connects(host, port):
            reached.append(f"tcp {host}:{port}")

for port in (22, 53, 80, 443, 2222, 8080):
    if connects(probe, port):
        reached.append(f"probe {probe}:{port}")

gateway = ""
for line in output(["ip", "-4", "route"]).splitlines():
    words = line.split()
    if words[:1] == ["default"] and "via" in words:
        gateway = words[words.index("via") + 1]
        break
if gateway:
    for port in (22, 2222, 8080):
        if connects(gateway, port):
            reached.append(f"gateway {gateway}:{port}")

links = [name for name in output(["ls", "/sys/class/net"]).split() if name != "lo"]
for link in links:
    succeeds(["ping", "-6", "-c", "2", "-W", "1", f"ff02::1%{link}"])
tried = 0
for line in output(["ip", "-6", "neigh"]).splitlines():
    words = line.split()
    if not words or not words[0].startswith("fe80") or "dev" not in words:
        continue
    device = words[words.index("dev") + 1]
    mac = words[words.index("lladdr") + 1].lower() if "lladdr" in words else ""
    if mac in others:
        continue
    tried += 1
    for port in (22, 2222, 8080):
        if connects(f"{words[0]}%{device}", port, socket.AF_INET6):
            reached.append(f"neighbour {words[0]}%{device}:{port}")

print(f"gateway {gateway or 'none'}; {tried} IPv6 neighbour(s) tried on {len(links)} interface(s)")
for line in reached:
    print("REACHED", line)
sys.exit(1 if reached else 0)
PY
