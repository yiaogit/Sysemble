#!/bin/bash
# boot.sh: Ubuntu 24.04 in a machine that can run machines of its own, a
# throwaway one. SSH on 127.0.0.1:2424. It ends when `stop` appears or the
# guest shuts down. It waits for the lock that lets one machine run at a time.
here=$(cd "$(dirname "$0")" && pwd); cd "$here" || exit 1
image=$here/../images/ubuntu-24.04/ubuntu-24.04-server-cloudimg-amd64.img
[ -f key ] || ssh-keygen -q -t ed25519 -N '' -C ubuntu-test -f key
mkdir -p seed
sed "s#@KEY@#$(cat key.pub)#" user-data.in > seed/user-data
printf 'instance-id: ubuntu-1\nlocal-hostname: ubuntu\n' > seed/meta-data
: > seed/vendor-data
[ -f ubuntu.qcow2 ] || qemu-img create -q -f qcow2 -F qcow2 -b "$image" ubuntu.qcow2 60G
exec 9> /run/user/1000/sysemble-vm.lock; flock 9; echo "lock $(date -u +%T)"
python3 -m http.server --bind 127.0.0.1 --directory seed 2480 > seed.log 2>&1 9>&- & web=$!
qemu-system-x86_64 -name sysemble-ubuntu -machine q35,accel=kvm -cpu host -smp 8 -m 8G \
  -drive file=ubuntu.qcow2,if=virtio,format=qcow2,discard=unmap \
  -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2424-:22 \
  -smbios 'type=1,serial=ds=nocloud;s=http://10.0.2.2:2480/' \
  -device virtio-rng-pci -display none -serial file:serial.log -monitor none 9>&- &
vm=$!; echo "$vm" > vm.pid; echo "$web" > web.pid
wait "$vm"; echo "END vm rc=$? $(date -u +%T)"; kill "$web"
