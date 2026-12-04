#!/bin/sh
set -e
cd /work
rm -f serial-config2.log qemu2.err
T0=$(python3 -c 'import time; print(time.time())')
qemu-system-x86_64 -machine pc -accel tcg,thread=multi -m 1024 -smp 2 \
  -drive file=/work/cloudrun.qcow2,if=virtio,format=qcow2 \
  -drive file=/work/cidata.img,if=virtio,format=raw,readonly=on \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 \
  -display none -vga std -serial file:/work/serial-config2.log -monitor none \
  > qemu2.out 2> qemu2.err & Q=$!
for i in $(seq 1 300); do if grep -q 'login: ' serial-config2.log 2>/dev/null; then break; fi; sleep 1; done
T1=$(python3 -c 'import time; print(time.time())')
python3 - <<PY
print('login_elapsed', float('$T1')-float('$T0'))
PY
grep -a 'login: ' serial-config2.log | tail -1
export SSH_ASKPASS=/work/askpass.sh SSH_ASKPASS_REQUIRE=force
setsid -w ssh -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o NumberOfPasswordPrompts=1 -o PreferredAuthentications=password m2btest@127.0.0.1 'id -un; echo rc=$?' </dev/null > ssh2.out 2> ssh2.err
cat ssh2.out; cat ssh2.err
printf 'upload-content-42\n' > upload2.txt
setsid -w scp -P 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o NumberOfPasswordPrompts=1 -o PreferredAuthentications=password upload2.txt m2btest@127.0.0.1:/tmp/upload2.txt </dev/null > scp.out 2> scp.err || true
cat scp.out; cat scp.err
setsid -w scp -P 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o NumberOfPasswordPrompts=1 -o PreferredAuthentications=password m2btest@127.0.0.1:/tmp/upload2.txt download2.txt </dev/null >> scp.out 2>> scp.err || true
cat scp.out; cat scp.err
sha256sum upload2.txt download2.txt 2>&1 || true
kill -TERM $Q 2>/dev/null || true; sleep 2; kill -KILL $Q 2>/dev/null || true
