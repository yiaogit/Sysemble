#!/usr/bin/env python3
import socket, time, sys
SER, PW = sys.argv[1], open(sys.argv[2]).read().strip()
s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(.2); s.connect(SER)
buf=b''
def read_until(needle, timeout=90):
    end=time.time()+timeout; out=b''
    while time.time()<end:
        try: x=s.recv(65536)
        except socket.timeout: continue
        if not x: break
        out+=x
        if needle in out: return out
    raise TimeoutError(repr(out[-300:]))
read_until(b'login: ', 120); s.sendall(b'm2e2e\n'); read_until(b'Password: ', 10); s.sendall(PW.encode()+b'\n'); read_until(b'$ ', 10)
cmds=[
 'id; sudo -n true; echo sudo_rc=$?; ls -l /dev/input/event*; echo ---; lsmod | grep -i hid || echo no-hid; echo ---; ls /sys/bus/usb/devices',
 'for e in /sys/class/input/event*/; do echo $(basename $e):$(cat $e/device/name); done',
 'grep -i virtio /proc/interrupts || true',
 'sudo -n sh -c "cat /dev/input/event2 >/tmp/e2probe" & echo reader=$!',
]
for c in cmds:
    s.sendall((c+'\n').encode()); out=b''; end=time.time()+3
    while time.time()<end:
        try:
            x=s.recv(65536)
            if x: out+=x
        except socket.timeout: pass
    print('---',c); print(out.decode('utf-8','replace'))
