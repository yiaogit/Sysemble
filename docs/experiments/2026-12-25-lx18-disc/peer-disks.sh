#!/bin/bash
# peer-disks.sh: `disks` of a peer target's definition through the runtime, on
# a real machine: an empty disk, a stick and a read-only one (design 0031 §6.1).
main=<repo>; trial=$main/target/l3/trial
kept=$main/target/l3/e2e/t/l5-7/mp/repo/mp work=$main/target/l6/disks
export XDG_RUNTIME_DIR=/run/user/1000 SYSEMBLE_HOME=$work/home SYSEMBLE_VM_HELPER=$trial/engine/vm/linux/target/release/sysemble-vm
exec 9> /run/user/1000/sysemble-vm.lock; flock 9
rm -rf "$work"; mkdir -p "$work/home/images" "$work/repo/m"
ln -s "$main/engine/vm/image/build" "$work/home/images/sysemble-vm-0.5.0"
cp --reflink=auto "$kept/debian-ssh.raw" "$kept/id" "$kept/id.pub" "$work/repo/m/"; chmod 600 "$work/repo/m/id"
python3 - "$work/repo/m" <<'PY'
import sys
for name, word in (("stick.img", b"STICK--1"), ("fixed.img", b"STICK-RO")):
    with open(sys.argv[1] + "/" + name, "wb") as handle:
        handle.write(word); handle.truncate(16 << 20)
PY
cat > "$work/repo/m/peer.yaml" <<'YAML'
apiVersion: sysemble.dev/target/v1
image: m/debian-ssh.raw
arch: x86_64
backend: peer
cpus: 2
memory_mb: 1024
access:
  ssh:
    user: root
    key: m/id
disks:
  - image: m/fixed.img
    readonly: true
  - size_gb: 2
  - image: m/stick.img
    readonly: false
YAML
printf 'apiVersion: sysemble.dev/check/v1\ntarget: m/peer.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: "login:", timeout: 120}\n  - assert: {exec: "cat /sys/block/vdb/size", expect_stdout: "4194304"}\n' > "$work/repo/m/check.yaml"
export SYSEMBLE_CHECKER_IMAGE_DIR=$main/target/checker
s() { timeout "$1" "$trial/target/debug/sysemble" "${@:2}" 9>&-; }
out() { jq -r '.data.stdout // .error.message // .' ; }
"$trial/target/debug/sysemble-testhost" --home "$SYSEMBLE_HOME" --trust-client-actor > "$work/host.log" 2>&1 9>&- & host=$!
for _ in $(seq 100); do grep -q '^ready ' "$work/host.log" && break; sleep .1; done
look='udevadm settle; for b in /sys/block/[vs]d* /sys/block/sr*; do [ -e $b ] && echo "$(basename $b) $(cat $b/size) ro=$(cat $b/ro) $(head -c 8 /dev/$(basename $b) | tr -cd "A-Z0-9-") $(readlink -f $b | sed -n "s#.*/usb[0-9]*/[0-9]*-\\([0-9.]*\\)/.*#usb port \\1#p")"; done'
echo "up: $(s 300 env up --name d --repo "$work/repo" --memory-mb 2048 --wait=300 --json | jq -r '.data.result.state // .error.message')"
echo "target: $(s 200 target up d --name p --file m/peer.yaml --json | jq -c '.data.state // .error.message // .data')"
for _ in $(seq 40); do s 20 target exec d --name p --json -- true | jq -e '.ok' > /dev/null && break; sleep 1; done
echo "== first start"; s 60 target exec d --name p --json -- sh -c "$look" | out
echo "== writing"; s 60 target exec d --name p --json -- sh -c 'for d in vdb sda sdb; do printf WRITTEN- | dd of=/dev/$d conv=notrunc,fsync status=none 2>/dev/null && echo $d ok || echo $d refused; done' | out
echo "devices: $(tr '\0' '\n' < /proc/$(pgrep -f 'guest=sysemble-target-' | head -1)/cmdline | grep -E '^(virtio-blk|usb-storage|ide-cd|qemu-xhci)' | tr '\n' ' ')"
echo "== stopped and started again"; s 60 target down d --name p --keep --json | jq -c '.error.message // .ok'; s 200 target up d --name p --json | jq -c '.data.state // .error.message // .ok'
for _ in $(seq 40); do s 20 target exec d --name p --json -- true | jq -e '.ok' > /dev/null && break; sleep 1; done
s 60 target exec d --name p --json -- sh -c "$look" | out
echo "== the repository's files: $(head -c 8 "$work/repo/m/stick.img") $(head -c 8 "$work/repo/m/fixed.img")"
echo "down: $(s 60 target down d --name p --json | jq -c '.ok')"
echo "check.run: $(s 300 check run d --file m/check.yaml --wait=280 --json | jq -c '[.data.result.verdict, .data.result.reason, (.data.result.steps[]? | .result), .error.message]')"
echo "verify.run: $(s 60 verify d --file m/check.yaml --json | jq -c '.error.message // .data')"
s 120 env rm d --json > /dev/null; kill "$host"; wait "$host" 2>/dev/null
pgrep -af 'qemu-system|sysemble-vm' | cut -c1-80; echo "END"
