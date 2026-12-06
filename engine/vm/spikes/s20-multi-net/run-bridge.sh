#!/bin/sh
# S20 bridge+tap setup used in the run (run inside the workspace, as the dev user).
# Requires: qemu-system-x86_64, ip, sudo for netdev setup, an existing /work/spike.
set -eu
cd /work/spike
sudo ip link show sx-n1 >/dev/null 2>&1 || sudo ip link add sx-n1 type bridge
sudo ip addr add 10.20.0.254/24 dev sx-n1 2>/dev/null || true
sudo ip link set sx-n1 up
for n in A B; do
  sudo ip link show sx$n >/dev/null 2>&1 || sudo ip tuntap add mode tap user dev name sx$n
  sudo ip link set sx$n master sx-n1
  sudo ip link set sx$n up
  qemu-img create -f qcow2 -b cloud.qcow2 -F qcow2 overlay-$n.qcow2 >/dev/null
  case $n in A) port=2201; hw=a;; B) port=2202; hw=b;; esac
  nohup qemu-system-x86_64 -machine q35 -cpu max -smp 1 -m 1024 \
    -drive file=overlay-$n.qcow2,if=virtio \
    -drive file=seed-$n.img,format=raw,if=virtio,readonly=on \
    -netdev user,id=mgmt,hostfwd=tcp:127.0.0.1:$port-:22 \
    -device virtio-net-pci,netdev=mgmt,mac=52:54:00:10:00:0$hw \
    -netdev tap,id=n1,ifname=sx$n,script=no,downscript=no \
    -device virtio-net-pci,netdev=n1,mac=52:54:00:20:00:0$hw \
    -display none -serial file:serial-$n.log \
    -monitor unix:monitor-$n.sock,server,nowait -pidfile qemu-$n.pid -daemonize
done
