#!/usr/bin/env python3
"""Boot a cloud image under QEMU and read VGA text memory via HMP."""
import argparse, json, os, socket, subprocess, time
from pathlib import Path

BASE = '/var/tmp/debian-12-genericcloud-amd64.qcow2'
parser = argparse.ArgumentParser()
parser.add_argument('--tag', required=True)
parser.add_argument('--seed', required=True)
parser.add_argument('--truth', required=True)
parser.add_argument('--outdir', default='/work/s8b/artifacts')
parser.add_argument('--memory', type=int, default=1024)
args = parser.parse_args()
out = Path(args.outdir) / args.tag
out.mkdir(parents=True, exist_ok=True)
overlay = f'/var/tmp/s8b-{args.tag}.qcow2'
mon = f'/var/tmp/s8b-{args.tag}-mon.sock'
ser = f'/var/tmp/s8b-{args.tag}-ser.sock'
for p in (overlay, mon, ser):
    try: os.unlink(p)
    except FileNotFoundError: pass
subprocess.run(['qemu-img','create','-f','qcow2','-b',BASE,'-F','qcow2',overlay],
               check=True, stdout=subprocess.DEVNULL)
qemu = subprocess.Popen([
    'qemu-system-x86_64','-machine','pc','-accel','tcg,thread=multi',
    '-m',str(args.memory),'-smp','2','-no-reboot',
    '-drive',f'file={overlay},if=virtio,format=qcow2',
    '-drive',f'file={args.seed},if=virtio,format=raw,readonly=on',
    '-display','none','-vga','std',
    '-monitor',f'unix:{mon},server=on,wait=off',
    '-serial',f'unix:{ser},server=on,wait=off',
], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=False)
def connect(path, timeout=30):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        try:
            s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(path); s.settimeout(.5); return s
        except OSError:
            time.sleep(.05)
    raise RuntimeError('cannot connect '+path)
result={}
try:
    ms=connect(mon); ss=connect(ser)
    started=time.monotonic(); data=b''; login_at=None
    while time.monotonic()-started < 300:
        try: data += ss.recv(65536)
        except socket.timeout: pass
        if b'login:' in data:
            login_at=time.monotonic()-started; break
        if qemu.poll() is not None:
            raise RuntimeError('qemu exited: '+data[-2000:].decode('utf-8','replace'))
    if login_at is None:
        raise RuntimeError('login timeout: '+data[-3000:].decode('utf-8','replace'))
    time.sleep(1.0)
    def hmp(cmd, wait=.5):
        ms.sendall(cmd.encode()+b'\n'); time.sleep(wait)
        buf=b''
        try:
            while True: buf += ms.recv(65536)
        except socket.timeout: pass
        return buf.decode('utf-8','replace')
    ppm=str(out/'screen.ppm')
    png=str(out/'screen.png')
    mem=str(out/'text.bin')
    hmp(f'screendump {ppm}', 1.0)
    pm=hmp(f'pmemsave 753664 4000 "{mem}"', .5)
    (out/'pmemsave-response.txt').write_text(pm)
    vga=hmp('info vga', .5)
    (out/'info-vga.txt').write_text(vga)
    # A second HMP display-info attempt is recorded even if unsupported.
    disp=hmp('info display', .3)
    (out/'info-display.txt').write_text(disp)
    subprocess.run(['pnmtopng',ppm], stdout=open(png,'wb'), check=True)
    w=h=None
    with open(ppm,'rb') as f:
        magic=f.readline().strip(); dims=f.readline().split()
        if len(dims)>=2: w,h=int(dims[0]),int(dims[1])
    raw=Path(mem).read_bytes()
    rows=[]
    for r in range(25):
        chars=[]
        for c in range(80):
            b=raw[(r*80+c)*2] if (r*80+c)*2 < len(raw) else 0
            chars.append(chr(b) if 32 <= b < 127 else ' ')
        rows.append(''.join(chars).rstrip())
    (out/'decoded-25lines.txt').write_text('\n'.join(rows)+'\n')
    # The login prompt is printed two text rows below the top; compare the
    # contiguous non-empty screen block, preserving its internal blank lines.
    first=0
    while first < len(rows) and rows[first] == '': first += 1
    last=len(rows)-1
    while last >= first and rows[last] == '': last -= 1
    trimmed=rows[first:last+1]
    (out/'decoded.txt').write_text('\n'.join(trimmed)+'\n')
    truth=Path(args.truth).read_text().splitlines()
    cmp=[]
    for i in range(max(len(truth),len(trimmed))):
        t=truth[i] if i<len(truth) else None
        d=trimmed[i] if i<len(trimmed) else None
        if t != d: cmp.append({'line':i+1,'truth':t,'decoded':d})
    (out/'serial.tail').write_text(data[-2000:].decode('utf-8','replace'))
    result={'tag':args.tag,'login_seconds':round(login_at,3),'screen_ppm':ppm,'screen_png':png,
            'width':w,'height':h,'text_bin':mem,'decoded':trimmed,'decoded_full':rows,
            'leading_blank_rows':first,'truth':truth,'mismatches':cmp,
            'info_vga':vga,'info_display':disp,
            'serial_tail':data[-500:].decode('utf-8','replace')}
    (out/'result.json').write_text(json.dumps(result,indent=2,ensure_ascii=False))
    print(json.dumps(result,ensure_ascii=False))
finally:
    try: ms.sendall(b'quit\n')
    except Exception: pass
    try: qemu.terminate()
    except Exception: pass
    try: qemu.wait(timeout=10)
    except Exception: qemu.kill()
    for p in (mon,ser):
        try: os.unlink(p)
        except Exception: pass
    try: os.unlink(overlay)
    except Exception: pass
