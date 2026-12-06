#!/bin/bash
# M3-0: what M3 needs from the base image, checked in a workspace that cannot
# reach the network (like the sealed verifier), and the probe design of the
# M3 contract (N5) tried with two real guests. Runs INSIDE the workspace, as
# its login user:
#
#   CLOUD=/work/<path>/cloud.qcow2 bash m30.sh [env|net|all|round2]
#
# Everything it sees goes to raw/ next to this script, one file per
# observation, plus raw/log.txt with the time and exit code of every step.
# Nothing is installed; a missing program or module is written down, not
# fixed. Guests are reached over SSH with a key made here.
set -u
export PATH="$PATH:/usr/sbin:/sbin"

HERE=$(cd "$(dirname "$0")" && pwd)
RAW=$HERE/raw
W=${M30_SCRATCH:-/var/tmp/m30}
CLOUD=${CLOUD:-}
mkdir -p "$RAW" "$W"

BR=sx-m30
NS=sx-m30-probe
SUBNET_PREFIX=10.80.0
PROBE=$SUBNET_PREFIX.253     # second highest host of 10.80.0.0/24 (contract N5)
ADDR_A=$SUBNET_PREFIX.2
ADDR_B=$SUBNET_PREFIX.3
MAC_MGMT=52:54:00:12:34:56
MAC_A=52:54:00:80:00:02
MAC_B=52:54:00:80:00:03

log() { printf '%s %s\n' "$(date -u +%H:%M:%S.%3N)" "$*" | tee -a "$RAW/log.txt"; }
save() { # file command...: run, keep stdout and stderr, note the exit code
  local file=$1
  shift
  "$@" >"$RAW/$file" 2>&1
  local rc=$?
  printf '[exit %s]\n' "$rc" >>"$RAW/$file"
  log "$file: exit $rc"
  return $rc
}

# ------------------------------------------------------------- environment

env_checks() {
  log "=== environment"
  save e-uname.txt sh -c 'uname -a; cat /etc/os-release | head -n 3; id'
  save e-egress.txt sh -c 'timeout 8 python3 -c "import socket; socket.create_connection((\"1.1.1.1\", 443), 5)" && echo reachable || echo "not reachable"'
  save e-programs.txt sh -c 'for p in ip tc sudo modprobe mkfs.vfat mcopy mdir qemu-system-x86_64 qemu-img python3 ssh ssh-keygen; do printf "%-20s %s\n" "$p" "$(command -v $p || echo MISSING)"; done'
  save e-sudo.txt sudo -n true
  save e-modules.txt sh -c 'for m in bridge tun sch_netem ifb veth; do printf "%-10s " "$m"; if sudo -n modprobe "$m"; then echo loaded; else echo "modprobe failed"; fi; done; echo ---; lsmod | grep -E "^(bridge|tun|sch_netem|ifb|veth) "'
  save e-qemu-version.txt qemu-system-x86_64 --version
  save e-qemu-devices.txt sh -c 'qemu-system-x86_64 -device help | grep -E "virtio-balloon-pci|virtio-net-pci|virtio-blk-pci"; echo ---; qemu-system-x86_64 -netdev help'
  # One emulator start with every M3 option at once, stopped before the
  # guest runs a single instruction (-S), queried over QMP, then quit.
  rm -f "$W/try.qcow2" "$W/qmp-try.sock"
  qemu-img create -q -f qcow2 "$W/try.qcow2" 64M
  sudo -n ip tuntap add dev sx-m30-try mode tap user "$(id -un)"
  qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -m 256 -S -display none -nodefaults \
    -blockdev "driver=file,node-name=f0,filename=$W/try.qcow2" \
    -blockdev driver=qcow2,node-name=ov,file=f0 \
    -blockdev driver=raw,node-name=sel,file=ov \
    -device virtio-blk-pci,drive=sel \
    -device virtio-balloon-pci,id=balloon0 \
    -rtc base=2030-01-01T00:00:00 \
    -netdev user,id=mgmt,restrict=on,hostfwd=tcp:127.0.0.1:2399-:22 -device virtio-net-pci,netdev=mgmt \
    -netdev tap,id=lan,ifname=sx-m30-try,script=no,downscript=no -device virtio-net-pci,netdev=lan,mac=$MAC_A \
    -qmp "unix:$W/qmp-try.sock,server=on,wait=off" -daemonize -pidfile "$W/pid-try" 2>"$RAW/e-try-stderr.txt"
  log "try start: exit $?"
  save e-try-qmp.txt python3 "$HERE/qmp.py" "$W/qmp-try.sock" \
    '{"execute": "query-status"}' \
    '{"execute": "query-balloon"}' \
    '{"execute": "blockdev-add", "arguments": {"driver": "blkdebug", "node-name": "wfault", "image": "ov", "inject-error": [{"event": "pwritev", "iotype": "write", "errno": 5}]}}' \
    '{"execute": "blockdev-reopen", "arguments": {"options": [{"driver": "raw", "node-name": "sel", "file": "wfault"}]}}' \
    '{"execute": "blockdev-reopen", "arguments": {"options": [{"driver": "raw", "node-name": "sel", "file": "ov"}]}}' \
    '{"execute": "blockdev-del", "arguments": {"node-name": "wfault"}}' \
    '{"execute": "set_link", "arguments": {"name": "lan", "up": false}}' \
    '{"execute": "set_link", "arguments": {"name": "lan", "up": true}}' \
    '{"execute": "quit"}'
  sleep 1
  sudo -n ip link del sx-m30-try 2>/dev/null
  save e-netns.txt sh -c "sudo -n ip netns add sx-m30-try && sudo -n ip netns exec sx-m30-try ip -brief link && sudo -n ip netns del sx-m30-try"
}

# --------------------------------------------------------------- guests

key() { [ -f "$W/key" ] || ssh-keygen -q -t ed25519 -N '' -f "$W/key"; }

# seed NAME MAC ADDRESS: user s22-style login with the key; the named NIC gets
# a static address, the management NIC DHCP (both matched by MAC).
seed() {
  local name=$1 mac=$2 addr=$3 dir=$W/seed-$1
  rm -rf "$dir" && mkdir -p "$dir"
  cat >"$dir/user-data" <<EOF
#cloud-config
hostname: m30-$name
users:
  - name: m30
    sudo: ALL=(ALL) NOPASSWD:ALL
    shell: /bin/bash
    ssh_authorized_keys:
      - $(cat "$W/key.pub")
EOF
  printf 'instance-id: m30-%s-%s\nlocal-hostname: m30-%s\n' "$name" "$(date +%s%N)" "$name" >"$dir/meta-data"
  cat >"$dir/network-config" <<EOF
version: 2
ethernets:
  mgmt:
    match: {macaddress: "$MAC_MGMT"}
    dhcp4: true
  lan:
    match: {macaddress: "$mac"}
    addresses: [$addr/24]
EOF
  rm -f "$W/seed-$name.img"
  truncate -s 8M "$W/seed-$name.img" &&
    mkfs.vfat -n CIDATA "$W/seed-$name.img" >/dev/null &&
    mcopy -i "$W/seed-$name.img" "$dir/user-data" "$dir/meta-data" "$dir/network-config" :: &&
    mdir -b -i "$W/seed-$name.img" :: | grep -q -i 'network-config' && return 0
  log "seed $name: the configuration disk could not be made"
  return 1
}

start() { # NAME PORT TAP MAC
  local name=$1 port=$2 tap=$3 mac=$4
  rm -f "$W/ov-$name.qcow2"
  qemu-img create -q -f qcow2 -b "$CLOUD" -F qcow2 "$W/ov-$name.qcow2"
  qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -cpu max -smp 1 -m 1024 \
    -blockdev "driver=file,node-name=f0,filename=$W/ov-$name.qcow2" \
    -blockdev driver=qcow2,node-name=ov,file=f0 \
    -blockdev driver=raw,node-name=sel,file=ov \
    -device virtio-blk-pci,drive=sel,bootindex=0 \
    -drive "file=$W/seed-$name.img,format=raw,if=virtio,readonly=on" \
    -device virtio-balloon-pci,id=balloon0 \
    -netdev "user,id=mgmt,restrict=on,hostfwd=tcp:127.0.0.1:$port-:22" -device "virtio-net-pci,netdev=mgmt,mac=$MAC_MGMT" \
    -netdev "tap,id=lan,ifname=$tap,script=no,downscript=no" -device "virtio-net-pci,netdev=lan,mac=$mac" \
    -display none -serial "file:$RAW/${TAG:-}serial-$name.log" \
    -qmp "unix:$W/qmp-$name.sock,server=on,wait=off" \
    -pidfile "$W/pid-$name" -daemonize 2>>"$RAW/${TAG:-}start-$name.txt"
  local rc=$?
  log "start $name port=$port tap=$tap: exit $rc"
  return $rc
}

g() { # port command...
  local port=$1
  shift
  timeout 60 ssh -i "$W/key" -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o ConnectTimeout=10 -o LogLevel=ERROR m30@127.0.0.1 "$@"
}

wait_ssh() { # port name
  local port=$1 name=$2 t0 failed
  t0=$(date +%s)
  while [ $(($(date +%s) - t0)) -lt 400 ]; do
    if g "$port" true 2>/dev/null; then
      log "ssh on $port after $(($(date +%s) - t0)) s"
      return 0
    fi
    failed=$(grep -c 'Failed to start.*ssh' "$RAW/${TAG:-}serial-$name.log" 2>/dev/null)
    if [ "${failed:-0}" -ge 3 ]; then
      log "ssh on $port: the guest's ssh service failed to start $failed times"
      return 1
    fi
    sleep 3
  done
  log "ssh on $port: not reachable after 400 s"
  return 1
}

stop_all() {
  local pid
  for pid in $(pgrep -u "$(id -u)" -f '^qemu-system-x86_64 '); do kill "$pid" 2>/dev/null; done
  for _ in $(seq 1 50); do pgrep -u "$(id -u)" -f '^qemu-system-x86_64 ' >/dev/null || break; sleep 0.2; done
  for pid in $(pgrep -u "$(id -u)" -f '^qemu-system-x86_64 '); do kill -9 "$pid" 2>/dev/null; done
  rm -f "$W"/qmp-*.sock
}

net_down() {
  sudo -n ip netns del "$NS" 2>/dev/null
  for l in sx-m30-a sx-m30-b sx-m30-p0 ifb-m30a "$BR"; do sudo -n ip link del "$l" 2>/dev/null; done
}

# A python3 one-liner that tries TCP connections and prints one line each.
CONNECT='import socket, sys
host = sys.argv[1]
for port in sys.argv[2:]:
    try:
        socket.create_connection((host, int(port)), 3).close(); print(port, "open")
    except Exception as error:
        print(port, type(error).__name__, error)'

net_up() { # PREFIX: bridge, two taps, the probe namespace, guests A and B
  local pre=$1
  stop_all
  net_down
  key
  seed a "$MAC_A" "$ADDR_A" || return 1
  seed b "$MAC_B" "$ADDR_B" || return 1
  local me
  me=$(id -un)
  # The bridge has no address: like the verifier, the virtual machine's own
  # stack is not on the segment. The probe lives in its own namespace.
  save "$pre-setup.txt" sh -c "
    sudo -n ip link add $BR type bridge && sudo -n ip link set $BR up &&
    for t in sx-m30-a sx-m30-b; do sudo -n ip tuntap add dev \$t mode tap user $me && sudo -n ip link set \$t master $BR && sudo -n ip link set \$t up; done &&
    sudo -n ip netns add $NS &&
    sudo -n ip link add sx-m30-p0 type veth peer name sx-m30-p1 &&
    sudo -n ip link set sx-m30-p1 netns $NS &&
    sudo -n ip link set sx-m30-p0 master $BR && sudo -n ip link set sx-m30-p0 up &&
    sudo -n ip netns exec $NS ip addr add $PROBE/24 dev sx-m30-p1 &&
    sudo -n ip netns exec $NS ip link set sx-m30-p1 up &&
    sudo -n ip netns exec $NS ip link set lo up &&
    ip -brief link; echo ---; ip -brief addr; echo ---; sudo -n ip netns exec $NS ip -brief addr; echo ---; sudo -n ip netns exec $NS ss -tlnp; echo ---; sysctl net.ipv4.ip_forward"
  start a 2311 sx-m30-a "$MAC_A" || return 1
  start b 2312 sx-m30-b "$MAC_B" || return 1
  wait_ssh 2311 a || return 1
  wait_ssh 2312 b || return 1
}

net_tests() {
  log "=== network and probe"
  [ -n "$CLOUD" ] || { log "CLOUD not set"; return 1; }
  net_up n || return 1
  save n-guest-a.txt g 2311 'ip -brief addr; ip route; cat /sys/class/net/*/address'
  save n-guest-b.txt g 2312 'ip -brief addr; ip route'
  save n-ping-ab.txt g 2311 "ping -c 20 -i 0.2 $ADDR_B"
  # Something listening on A for the probe to find.
  g 2311 "nohup python3 -m http.server 8080 >/dev/null 2>&1 &"
  sleep 2
  save n-probe-to-a.txt sudo -n ip netns exec "$NS" python3 -c "$CONNECT" "$ADDR_A" 22 8080 5999
  # From a guest to the probe: nothing listens there, so every port must fail.
  save n-a-to-probe.txt g 2311 "python3 -c '$CONNECT' $PROBE 22 80 443 2222 8080 \$(seq 1 1024 | shuf -n 20 | tr '\n' ' ')"
  save n-a-to-probe-ping.txt g 2311 "ping -c 3 -W 2 $PROBE"
  # From a guest to the virtual machine it runs in: over the segment there is
  # no address; over the management NIC restrict=on blocks everything.
  local wsip
  wsip=$(ip -4 -o addr show scope global | awk '{print $4}' | cut -d/ -f1 | grep -v "^$SUBNET_PREFIX" | head -n 1)
  save n-workspace-ip.txt sh -c "echo workspace address: ${wsip:-none}; ip -4 -o addr show"
  save n-a-to-vm.txt g 2311 "python3 -c '$CONNECT' 10.0.2.2 22 2311; python3 -c '$CONNECT' ${wsip:-192.0.2.1} 22; ping -c 2 -W 2 10.0.2.2; ping -c 2 -W 2 ${wsip:-192.0.2.1}; python3 -c '$CONNECT' 1.1.1.1 443"
  # Link conditions, both directions (S20 measured one direction only).
  save n-rtt-base.txt g 2312 "ping -c 20 -i 0.2 $ADDR_A | tail -n 2"
  save n-delay-to.txt sh -c "sudo -n tc qdisc add dev sx-m30-a root netem delay 100ms && tc qdisc show dev sx-m30-a"
  save n-rtt-to.txt g 2312 "ping -c 20 -i 0.2 $ADDR_A | tail -n 2"
  save n-delay-from.txt sh -c "sudo -n ip link add ifb-m30a type ifb && sudo -n ip link set ifb-m30a up &&
    sudo -n tc qdisc add dev sx-m30-a handle ffff: ingress &&
    sudo -n tc filter add dev sx-m30-a parent ffff: matchall action mirred egress redirect dev ifb-m30a &&
    sudo -n tc qdisc add dev ifb-m30a root netem delay 100ms && tc qdisc show dev sx-m30-a; tc qdisc show dev ifb-m30a"
  save n-rtt-both.txt g 2312 "ping -c 20 -i 0.2 $ADDR_A | tail -n 2"
  save n-clear.txt sh -c "sudo -n tc qdisc del dev sx-m30-a root; sudo -n tc qdisc del dev sx-m30-a ingress; sudo -n ip link del ifb-m30a; tc qdisc show dev sx-m30-a"
  save n-rtt-after.txt g 2312 "ping -c 20 -i 0.2 $ADDR_A | tail -n 2"
  stop_all
  net_down
  save n-teardown.txt sh -c "ip -brief link | grep sx-m30 || echo 'no sx-m30 links left'; ip netns list"
}

# ------------------------------------------------------------- round 2

# The bridge side gets IPv6 link-local addresses by itself (round 1). Show
# that a guest can reach the virtual machine over them, turn IPv6 off on the
# bridge side, show that it no longer can. Then the balloon without its driver.
round2() {
  log "=== round 2: IPv6 on the bridge side, balloon without its driver"
  [ -n "$CLOUD" ] || { log "CLOUD not set"; return 1; }
  TAG=r2-
  net_up r2 || return 1
  local lan ll
  lan=$(g 2311 "ip -o link | grep -i '$MAC_A' | awk -F': ' '{print \$2}'")
  ll=$(ip -6 -o addr show dev "$BR" scope link | awk '{print $4}' | cut -d/ -f1 | head -n 1)
  save r2-v6-before-vm.txt sh -c "echo guest lan interface: $lan; echo bridge link-local: ${ll:-none}; ip -6 -brief addr; echo ---; sudo -n ss -tlnp | head -n 20"
  save r2-v6-before-guest.txt g 2311 "ping -6 -c 3 -W 2 ff02::1%$lan; echo ---; ip -6 neigh; echo ---; python3 -c '$CONNECT' ${ll:-fe80::1}%$lan 22 2311"
  save r2-v6-off.txt sh -c "for i in $BR sx-m30-a sx-m30-b sx-m30-p0; do sudo -n sysctl -w net.ipv6.conf.\$i.disable_ipv6=1; done; ip -6 -brief addr"
  sleep 2
  save r2-v6-after-guest.txt g 2311 "sudo ip -6 neigh flush dev $lan; ping -6 -c 3 -W 2 ff02::1%$lan; echo ---; ip -6 neigh; echo ---; python3 -c '$CONNECT' ${ll:-fe80::1}%$lan 22 2311"
  save r2-v4-still.txt g 2311 "ping -c 3 -W 2 $ADDR_B; python3 -c '$CONNECT' $ADDR_B 22"
  save r2-probe-still.txt sudo -n ip netns exec "$NS" python3 -c "$CONNECT" "$ADDR_A" 22 5999
  # The balloon without its driver: A has 1024 MiB.
  save r2-rmmod.txt g 2311 'command -v rmmod; sudo rmmod virtio_balloon; echo rc=$?; lsmod | grep -c virtio_balloon; free -m'
  save r2-balloon-ask.txt python3 "$HERE/qmp.py" "$W/qmp-a.sock" '{"execute": "query-balloon"}' '{"execute": "balloon", "arguments": {"value": 536870912}}'
  sleep 30
  save r2-balloon-30s.txt python3 "$HERE/qmp.py" "$W/qmp-a.sock" '{"execute": "query-balloon"}'
  save r2-modprobe.txt g 2311 'sudo modprobe virtio_balloon; echo rc=$?; lsmod | grep virtio_balloon'
  sleep 20
  save r2-balloon-reloaded.txt python3 "$HERE/qmp.py" "$W/qmp-a.sock" '{"execute": "query-balloon"}'
  save r2-guest-free.txt g 2311 'free -m'
  stop_all
  net_down
  save r2-teardown.txt sh -c "ip -brief link | grep sx-m30 || echo 'no sx-m30 links left'; ip netns list"
}

main() {
  log "=== m30.sh ${1:-all} on $(hostname), $(qemu-system-x86_64 --version | head -n 1)"
  case "${1:-all}" in
    env) env_checks ;;
    net) net_tests ;;
    all) env_checks; net_tests ;;
    round2) round2 ;;
    *) echo "usage: CLOUD=... m30.sh [env|net|all|round2]" >&2; exit 2 ;;
  esac
  stop_all
  net_down
  log "=== done"
}

main "$@"
