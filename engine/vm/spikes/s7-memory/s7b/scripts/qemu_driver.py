#!/usr/bin/env python3
import argparse, json, os, socket, subprocess, sys, time

ap = argparse.ArgumentParser()
ap.add_argument('--memory', type=int, required=True)
ap.add_argument('--tag', required=True)
ap.add_argument('--base', default='/work/qemu/base.qcow2')
ap.add_argument('--seed', default='/var/tmp/s7-seed.iso')
ap.add_argument('--timeout', type=float, default=240)
ap.add_argument('--timing-only', action='store_true')
ap.add_argument('--capture', action='store_true')
ap.add_argument('--screenshots', default='/var/tmp/s7-shots')
args = ap.parse_args()
os.makedirs(args.screenshots, exist_ok=True)
overlay = f'/var/tmp/s7-{args.tag}-overlay.qcow2'
subprocess.run(['qemu-img','create','-f','qcow2','-b',args.base,'-F','qcow2',overlay], check=True, stdout=subprocess.DEVNULL)
mon = f'/var/tmp/s7-{args.tag}-mon.sock'
ser = f'/var/tmp/s7-{args.tag}-ser.sock'
for p in (mon, ser):
    try: os.unlink(p)
    except FileNotFoundError: pass
args_qemu = [
    'qemu-system-x86_64','-machine','pc','-accel','tcg,thread=multi',
    '-m',str(args.memory),'-smp','2','-no-reboot',
    '-drive',f'file={overlay},if=virtio,format=qcow2',
    '-drive',f'file={args.seed},if=virtio,format=raw,readonly=on',
    '-display','none','-vga','std','-boot','menu=on',
    '-monitor',f'unix:{mon},server=on,wait=off',
    '-serial',f'unix:{ser},server=on,wait=off',
]
started = time.monotonic()
qemu = subprocess.Popen(args_qemu, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
def connect(path, timeout=30):
    end = time.monotonic()+timeout
    while time.monotonic() < end:
        try:
            s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(path); s.settimeout(1); return s
        except OSError:
            time.sleep(0.05)
    raise RuntimeError(f'cannot connect {path}')
try:
    ms = connect(mon)
    ss = connect(ser)
    # grab the boot menu after BIOS, then boot
    time.sleep(0.8)
    def shot(name):
        path=f'{args.screenshots}/{args.tag}-{name}.ppm'
        ms.sendall(f'screendump {path}\n'.encode()); time.sleep(0.3)
        try: ms.recv(65536)
        except Exception: pass
        return path
    # Boot straight through; this frame records the firmware boot screen.
    def send_text(text):
        keymap={' ':'spc','-':'minus','|':'shift-backslash','/':'slash','.':'dot',':':'shift-semicolon','_':'shift-minus','=':'equal'}
        for ch in text:
            if ch == '\n':
                ms.sendall(b'sendkey ret 120\n'); time.sleep(0.12)
                ms.sendall(b'sendkey kp-enter 120\n'); time.sleep(0.12)
                continue
            key=keymap.get(ch)
            if key is None:
                key=('shift-'+ch.lower()) if ch.isupper() else ch
            ms.sendall(f'sendkey {key} 40\n'.encode())
            time.sleep(0.04)
    boot_shot = shot('boot-menu')
    data=b''; login_at=None; deadline=started+args.timeout
    while time.monotonic() < deadline:
        try:
            chunk=ss.recv(65536)
        except socket.timeout:
            chunk=b''
        if chunk:
            data+=chunk
            if login_at is None and b'login:' in data:
                login_at=time.monotonic()-started
                break
        if qemu.poll() is not None:
            raise RuntimeError('qemu exited before login: '+data[-2000:].decode('utf-8','replace'))
    if login_at is None:
        raise RuntimeError('login prompt timeout; serial tail: '+data[-3000:].decode('utf-8','replace'))
    if args.timing_only:
        print(json.dumps({'tag':args.tag,'memory_mb':args.memory,'boot_seconds':round(login_at,3),'mode':'timing-only'},ensure_ascii=False))
        raise SystemExit(0)
    login_shot=shot('login')
    # Log in on the VGA console using QEMU key events; the serial console is
    # used only to timestamp the login prompt.
    send_text('debian\n')
    time.sleep(0.8)
    send_text('s7test\n')
    time.sleep(1.5)
    if args.capture:
        send_text('ls -la /etc | head -30 > /tmp/a.txt; clear; cat /tmp/a.txt\n')
        time.sleep(1.0)
        ls_shot=shot('terminal-ls')
        send_text('sudo dmesg | tail -20 > /tmp/b.txt; clear; cat /tmp/b.txt\n')
        time.sleep(1.0)
        dmesg_shot=shot('terminal-dmesg')
    else:
        send_text('ls -la /etc | head -30\n')
        time.sleep(1.0)
        ls_shot=shot('terminal-ls')
        send_text('sudo dmesg | tail -20\n')
        time.sleep(1.0)
        dmesg_shot=shot('terminal-dmesg')
    serial_capture={}
    if args.capture:
        # log in on the serial console only to read the same files
        def serial_read(until, limit=40):
            global data
            end=time.monotonic()+limit
            while time.monotonic()<end and until not in data:
                try: data += ss.recv(65536)
                except socket.timeout: pass
        ss.sendall(b'debian\n'); time.sleep(0.5)
        serial_read(b'assword:',20)
        ss.sendall(b's7test\n'); time.sleep(0.5)
        serial_read(b'$ ',20)
        for key,path in [('ls','/tmp/a.txt'),('dmesg','/tmp/b.txt')]:
            marker=f'__S7B_{key}__'
            ss.sendall(f'echo {marker}; cat {path}; echo {marker}\n'.encode()); time.sleep(1.0)
            end=time.monotonic()+30
            while time.monotonic()<end and data.count(marker.encode())<2:
                try: data += ss.recv(65536)
                except socket.timeout: pass
            text=data.decode('utf-8','replace')
            if text.count(marker)>=2:
                serial_capture[key]=text.split(marker)[1]
    # gather guest facts

    def guest(cmd):
        return subprocess.check_output(['sh','-c',cmd], text=True, stderr=subprocess.STDOUT, timeout=20).strip()
    free=guest('free -m')
    rss=guest("ps -o rss= -C qemu-system-x86_64 | awk '{s+=$1} END{print s+0}'")
    qemu_pid=qemu.pid
    ls_out=guest('ls -la /etc | head -30')
    dmesg_out=guest('sudo dmesg | tail -20')
    with open(f'{args.screenshots}/{args.tag}-serial.log','wb') as f:
        f.write(data)
    result={'tag':args.tag,'memory_mb':args.memory,'boot_seconds':round(login_at,3),
            'ls_output':ls_out,'dmesg_output':dmesg_out,'serial_capture':serial_capture,
            'free_m':free,'qemu_rss_kb':int(rss or 0),'qemu_pid':qemu_pid,
            'boot_shot':boot_shot,'login_shot':login_shot,
            'ls_shot':ls_shot,'dmesg_shot':dmesg_shot,
            'serial_tail':data[-1200:].decode('utf-8','replace')}
    print(json.dumps(result, ensure_ascii=False))
finally:
    try:
        ms.sendall(b'quit\n')
    except Exception:
        pass
    try: qemu.terminate()
    except Exception: pass
    try: qemu.wait(timeout=10)
    except Exception: qemu.kill()
    for p in (mon,ser):
        try: os.unlink(p)
        except Exception: pass
    try: os.unlink(overlay)
    except Exception: pass
