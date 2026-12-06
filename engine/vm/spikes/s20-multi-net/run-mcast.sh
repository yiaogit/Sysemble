#!/bin/sh
# S20 multicast setup used in the run (run inside the workspace, as dev).
set -eu
cd /work/spike
for n in mA mB; do
  case $n in mA) seed=A; port=2211;; mB) seed=B; port=2212;; esac
  qemu-img create -f qcow2 -b cloud.qcow2 -F qcow2 overlay-$n.qcow2 >/dev/null
  nohup qemu-system-x86_64 -machine q35 -cpu max -smp 1 -m 1024 \
    -drive file=overlay-$n.qcow2,if=virtio \
    -drive file=seed-$seed.img,format=raw,if=virtio,readonly=on \
    -netdev user,id=mgmt,hostfwd=tcp:127.0.0.1:$port-:22 \
    -device virtio-net-pci,netdev=mgmt,mac=52:54:00:10:00:0$([ "$seed" = A ] && echo a || echo b) \
    -netdev socket,id=n1,mcast=230.0.0.1:12345 \
    -device virtio-net-pci,netdev=n1,mac=52:54:00:20:00:0$([ "$seed" = A ] && echo a || echo b) \
    -display none -serial file:serial-$n.log \
    -monitor unix:monitor-$n.sock,server,nowait -pidfile qemu-$n.pid -daemonize
done
