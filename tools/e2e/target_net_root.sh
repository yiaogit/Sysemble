#!/bin/sh
# Named networks, taps, link conditions and probes with a real emulator.
#
#   sudo tools/e2e/target_net_root.sh <path to sysemble-guest>
#
# Needs root, a Linux kernel with bridge/tun/sch_netem/ifb/veth,
# qemu-system-x86_64, qemu-img and ip/tc.  Everything the script creates is
# under one new directory in /tmp; the target's state directory is there too.
# The network state is redirected there with SYSEMBLE_TARGET_NET_DIR, which is
# only a test hook.  A non-root invocation explains and exits 1.
set -u

PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
TOOL=${1:-}
CHECKS=0

say() { printf '%s\n' "$*"; }
fail() { say "target_net_root: FAILED: $*"; exit 1; }
missing() { say "target_net_root: cannot run: $*"; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); say "ok $CHECKS - $*"; }

[ -n "$TOOL" ] && [ -x "$TOOL" ] || missing "give the path of an executable sysemble-guest"
[ "$(id -u)" = 0 ] || missing "must run as root"
for program in qemu-system-x86_64 qemu-img ip tc python3; do
    command -v "$program" >/dev/null 2>&1 || missing "$program is not installed"
done
for module in bridge tun sch_netem ifb veth; do
    modprobe "$module" >/dev/null 2>&1 || missing "kernel module $module cannot be loaded"
done

W=$(mktemp -d /tmp/sysemble-net-root.XXXXXX) || fail "no scratch directory"
S=$W/state
NETID=1
BR=sxb-$NETID
NS=sxns-$NETID
P=sxp-$NETID
Q=sxq-$NETID
TAP=sxt-1-1
IFB=sxf-1-1
I=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
export SYSEMBLE_TARGET_NET_DIR=$W/net-state

cleanup() {
    if [ -d "$S" ]; then
        "$TOOL" target down --state-dir "$S" --instance "$I" >/dev/null 2>&1
    fi
    "$TOOL" net down --id "$NETID" >/dev/null 2>&1
    for link in "$TAP" "$IFB" "$P" "$Q" "$BR"; do
        ip link del "$link" >/dev/null 2>&1
    done
    ip netns del "$NS" >/dev/null 2>&1
    rm -rf "$W"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

field() { # field <json> <python expression>
    printf '%s' "$1" | python3 -c "import json,sys; d=json.load(sys.stdin); print($2)"
}
tool() { "$TOOL" target "$@"; }
net() { "$TOOL" net "$@"; }

say "# 1. net up: a bridge with no address, the probe namespace, and the probe end"
out=$(net up --id "$NETID" --subnet 10.80.0.0/24 --attach) || fail "net up: $out"
[ "$(field "$out" 'd["probe"]')" = 10.80.0.253 ] || fail "the probe address is not 10.80.0.253: $out"
[ "$(field "$out" 'd["workspace"]')" = 10.80.0.254 ] || fail "the workspace address is not 10.80.0.254: $out"
ip -brief addr show "$BR" | grep -q '10\.80\.0\.254/24' || fail "the bridge does not have the workspace address"
ip -brief addr show "$BR" | grep -q 'inet6' && fail "the bridge has an IPv6 address"
ip -brief addr show "$P" | grep -q 'inet6' && fail "the probe link has an IPv6 address"
ip netns exec "$NS" ip -brief addr show "$Q" | grep -q '10\.80\.0\.253/24' || fail "the probe namespace has no address"
ip netns exec "$NS" ip -brief addr show "$Q" | grep -q 'inet6' && fail "the probe namespace has an IPv6 address"
ip netns exec "$NS" ip link show lo | grep -q 'state UNKNOWN\|state UP' || fail "lo is not up in the probe namespace"
ok "net up created the bridge, namespace, veth pair and addresses"

say "# 2. a target with one tap on the bridge"
cat > "$W/launch.json" <<JSON
{"version":2,"instance":"$I","arch":"x86_64","firmware":"bios","cpus":1,"memory_mb":256,"display":false,
 "main":{"path":"$W/main.raw","media":"disk"},"disks":[],
 "nics":[{"net":"lan","tap":"$TAP","bridge":"$BR","mac":"52:54:00:12:34:56"}],
 "clock_offset_ms":0}
JSON
truncate -s 64M "$W/main.raw" || fail "cannot create the main disk"
out=$(tool up --state-dir "$S" --instance "$I" --launch "$W/launch.json") || fail "target up: $out"
[ "$(field "$out" 'd["state"]')" = running ] || fail "the target did not start: $out"
ip link show "$TAP" >/dev/null 2>&1 || fail "the tap was not created"
ip link show "$TAP" | grep -q "master $BR" || fail "the tap is not on the bridge"
ok "the target is running on its tap"

say "# 3. link conditions: to, from and both, each read back from qdisc"
for direction in to from both; do
    out=$(tool link --state-dir "$S" --instance "$I" --nic 1 --set "{\"delay_ms\":100,\"jitter_ms\":0,\"loss_pct\":0,\"direction\":\"$direction\"}") \
        || fail "link $direction: $out"
    qdisc=$(printf '%s' "$out" | python3 -c 'import json,sys; print("\n".join(json.load(sys.stdin)["qdisc"]))')
    printf '%s\n' "$qdisc" | grep -q 'netem' || fail "link $direction: no netem in qdisc: $out"
    printf '%s\n' "$qdisc" | grep -q 'delay 100ms' || fail "link $direction: no delay in qdisc: $out"
    if [ "$direction" = from ] || [ "$direction" = both ]; then
        ip link show "$IFB" >/dev/null 2>&1 || fail "link $direction: no ifb"
        tc qdisc show dev "$IFB" | grep -q 'netem' || fail "link $direction: no netem on ifb"
    fi
    if [ "$direction" = from ]; then
        tc qdisc show dev "$TAP" | grep -q 'ingress' || fail "link from: no ingress on the tap"
    fi
    out=$(tool link --state-dir "$S" --instance "$I" --nic 1 --clear) || fail "link clear: $out"
    printf '%s' "$out" | python3 -c 'import json,sys; assert not any("netem" in x for x in json.load(sys.stdin)["qdisc"])' \
        || fail "link clear left a netem qdisc: $out"
done
ok "to, from and both landed and cleared; the ifb and ingress are where expected"

say "# 4. unplug and plug, then the probe's refused answer"
out=$(tool link --state-dir "$S" --instance "$I" --nic 1 --unplug) || fail "unplug: $out"
[ "$(field "$out" 'd["unplugged"]')" = True ] || fail "unplug was not recorded: $out"
out=$(tool link --state-dir "$S" --instance "$I" --nic 1 --plug) || fail "plug: $out"
[ "$(field "$out" 'd["unplugged"]')" = False ] || fail "plug was not recorded: $out"
out=$(net probe --id "$NETID" --address 10.80.0.254 --port 9 --timeout-ms 500) || fail "probe through the bridge: $out"
[ "$(field "$out" 'd["outcome"]')" = refused ] || fail "the probe through the bridge did not get refused: $out"
out=$(net probe --id "$NETID" --address 10.80.0.77 --port 9 --timeout-ms 1000) || fail "probe to an unused address: $out"
unused=$(field "$out" 'd["outcome"]')
case "$unused" in timeout|unreachable) ;; *) fail "the unused address gave $unused, not timeout or unreachable: $out" ;; esac
ok "unplug/plug are recorded; .254 is refused through the bridge and .77 is $unused"

say "# 5. the tap and ifb go when the target goes, and net down takes the rest"
out=$(tool down --state-dir "$S" --instance "$I") || fail "target down: $out"
if ip link show "$TAP" >/dev/null 2>&1; then fail "the tap survived down"; fi
if ip link show "$IFB" >/dev/null 2>&1; then fail "the ifb survived down"; fi
[ ! -e "$S/links.json" ] || fail "links.json survived down"
net down --id "$NETID" >/dev/null || fail "net down"
if ip link show "$BR" >/dev/null 2>&1; then fail "the bridge survived net down"; fi
if ip netns list | grep -q "^$NS"; then fail "the namespace survived net down"; fi
ok "the tap, ifb, bridge and namespace are gone"

say "target_net_root: all $CHECKS checks passed"
exit 0
