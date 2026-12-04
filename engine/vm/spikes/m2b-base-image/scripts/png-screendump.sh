#!/bin/sh
# Run inside a 0.4.1 workspace with /work writable and qemu present.
set -eu
cd /work
if [ ! -f cloud.qcow2 ]; then
  curl -fL --retry 2 -o cloud.qcow2 \
    https://cloud.debian.org/images/cloud/bookworm/20261130-2678/debian-12-genericcloud-amd64-20261130-2678.qcow2
fi
sha256sum cloud.qcow2
rm -f qmp.sock frame1.png frame2.png qmp1.out qmp2.out
qemu-system-x86_64 -machine pc -accel tcg,thread=multi -m 1024 -smp 2 \
  -drive file=/work/cloud.qcow2,if=virtio,format=qcow2 -display none -vga std \
  -qmp unix:/work/qmp.sock,server=on,wait=off > qmp.out 2> qmp.err & Q=$!
for i in $(seq 1 100); do [ -S /work/qmp.sock ] && break; sleep .2; done
sleep 12
printf '%s\n%s\n' '{"execute":"qmp_capabilities"}' '{"execute":"screendump","arguments":{"filename":"/work/frame1.png","format":"png"}}' | socat - UNIX-CONNECT:/work/qmp.sock > qmp1.out 2>&1
sleep 3
printf '%s\n%s\n' '{"execute":"qmp_capabilities"}' '{"execute":"screendump","arguments":{"filename":"/work/frame2.png","format":"png"}}' | socat - UNIX-CONNECT:/work/qmp.sock > qmp2.out 2>&1
kill -TERM "$Q" 2>/dev/null || true; sleep 2; kill -KILL "$Q" 2>/dev/null || true
python3 - <<'PY'
import struct,hashlib
for n in ('frame1.png','frame2.png'):
 b=open('/work/'+n,'rb').read(); print(n, len(b), b[:8].hex(), struct.unpack('>II',b[16:24]), hashlib.sha256(b).hexdigest())
print('same', open('/work/frame1.png','rb').read()==open('/work/frame2.png','rb').read())
PY
