#!/usr/bin/env python3
import json, socket, subprocess, time, sys, os
HOME="/tmp/s28-base/m2/home"; CLI="/Users/yiao/Documents/linux软件设计框架/sysemble/target/debug/sysemble"
env=dict(os.environ, SYSEMBLE_HOME=HOME)
def run(args):
    return subprocess.run(args, env=env, capture_output=True, text=True)
def wait_serial(timeout=120):
    t0=time.perf_counter(); end=time.time()+timeout
    while time.time()<end:
        try:
            s=socket.socket(socket.AF_UNIX); s.settimeout(0.3); s.connect('/tmp/s28-serial.sock')
            buf=b''
            while time.time()<end:
                try: x=s.recv(65536)
                except socket.timeout: continue
                if not x: break
                buf+=x
                if b'login: ' in buf:
                    return time.perf_counter()-t0, True
        except OSError:
            time.sleep(0.1)
    return time.perf_counter()-t0, False
def one(pointer, idx):
    cmd="""set -e
kill $(cat /work/s28/qemu.pid) 2>/dev/null || true; sleep 0.5
rm -f /work/s28/manual.qcow2 /work/s28/serial.sock /work/s28/qemu.pid
qemu-img create -q -f qcow2 -b /work/m2/cloud.qcow2 -F qcow2 /work/s28/manual.qcow2
qemu-system-x86_64 -machine pc -accel tcg,thread=multi -m 1024 -smp 1 \
 -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2322-:22 -device virtio-net-pci,netdev=net0 \
 -display none -vga std \
 -drive file=/work/s28/manual.qcow2,if=none,id=main,format=qcow2 -device virtio-blk-pci,drive=main,bootindex=0 \
 -drive file=/work/m2/seed.img,if=none,id=disk1,format=raw,readonly=on -device virtio-blk-pci,drive=disk1 \
 -device virtio-balloon-pci %s \
 -serial unix:/work/s28/serial.sock,server=on,wait=off \
 -daemonize -pidfile /work/s28/qemu.pid
""" % ('-device virtio-tablet-pci' if pointer else '')
    t0=time.perf_counter()
    p=run([CLI,'env','exec','m2e2e','--json','--','sh','-c',cmd])
    if p.returncode!=0: raise RuntimeError(p.stderr)
    # SSH forwarding for the serial socket is already open.
    dt,ok=wait_serial()
    run([CLI,'env','exec','m2e2e','--json','--','sh','-c','kill $(cat /work/s28/qemu.pid) 2>/dev/null || true'])
    return {"pointer":pointer,"run":idx,"seconds":dt,"login":ok}
out=[]
for ptr in [False,True]:
    for i in range(1,4):
        r=one(ptr,i); out.append(r); print(r, flush=True)
        time.sleep(0.5)
json.dump(out, open('/Users/yiao/Documents/linux软件设计框架/sysemble/engine/vm/spikes/s28-target-live/raw/boot.json','w'), indent=2)
