#!/usr/bin/env python3
import argparse, hashlib, json, os, socket, subprocess, time
from pathlib import Path
p=argparse.ArgumentParser(); p.add_argument('--tag',required=True); p.add_argument('--uefi',action='store_true'); p.add_argument('--outdir',default='/work/s8b/artifacts')
a=p.parse_args(); out=Path(a.outdir)/a.tag; out.mkdir(parents=True,exist_ok=True)
mon=f'/var/tmp/s8b-{a.tag}-mon.sock'
try: os.unlink(mon)
except: pass
cmd=['qemu-system-x86_64','-machine','pc','-accel','tcg,thread=multi','-m','1024','-smp','2','-no-reboot',
     '-cdrom','/var/tmp/mini.iso','-boot','d','-display','none','-vga','std',
     '-monitor',f'unix:{mon},server=on,wait=off']
vars='/var/tmp/s8b-uefi-vars.fd'
if a.uefi:
    cmd[2]='q35'
    subprocess.run(['cp','/usr/share/OVMF/OVMF_VARS_4M.fd',vars],check=True)
    cmd += ['-drive','if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd',
            '-drive',f'if=pflash,format=raw,file={vars}']
q=subprocess.Popen(cmd,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
def conn(path):
 for _ in range(200):
  try:
   s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(path); s.settimeout(.5); return s
  except OSError: time.sleep(.05)
 raise RuntimeError('monitor connect')
try:
 ms=conn(mon)
 def hmp(c,wait=.4):
  ms.sendall(c.encode()+b'\n'); time.sleep(wait); b=b''
  try:
   while True: b+=ms.recv(65536)
  except socket.timeout: pass
  return b.decode('utf-8','replace')
 frames=[]; last=None; same=0; final=None
 for i in range(25):
  time.sleep(3)
  ppm=str(out/f'frame-{i:02d}.ppm'); hmp(f'screendump "{ppm}"',.8)
  if not os.path.exists(ppm): continue
  digest=hashlib.sha256(Path(ppm).read_bytes()).hexdigest(); frames.append({'i':i,'digest':digest,'ppm':ppm})
  if digest==last: same+=1
  else: same=1; last=digest
  if same>=3:
   final=ppm; break
 if final is None: final=frames[-1]['ppm']
 png=str(out/'screen.png'); subprocess.run(['pnmtopng',final],stdout=open(png,'wb'),check=True)
 mem=str(out/'text.bin'); resp=hmp(f'pmemsave 753664 4000 "{mem}"',.5); (out/'pmemsave-response.txt').write_text(resp)
 info=hmp('info vga',.3); (out/'info-vga.txt').write_text(info)
 raw=Path(mem).read_bytes(); rows=[]
 for r in range(25):
  chars=[]
  for c in range(80):
   b=raw[(r*80+c)*2] if (r*80+c)*2<len(raw) else 0
   chars.append(chr(b) if 32<=b<127 else ' ')
  rows.append(''.join(chars).rstrip())
 (out/'decoded-textbuffer.txt').write_text('\n'.join(rows)+'\n')
 # PPM dimensions
 dims=None
 with open(final,'rb') as f:
  f.readline(); dims=f.readline().decode().split()
 result={'tag':a.tag,'uefi':a.uefi,'frames':frames,'stable_frame':final,'screen_png':png,
         'width':int(dims[0]) if dims else None,'height':int(dims[1]) if dims else None,
         'textbuffer_80x25':rows,'info_vga':info,'pmemsave_response':resp}
 (out/'result.json').write_text(json.dumps(result,indent=2,ensure_ascii=False))
 print(json.dumps({k:v for k,v in result.items() if k not in ('textbuffer_80x25','info_vga','pmemsave_response')},ensure_ascii=False))
finally:
 try: ms.sendall(b'quit\n')
 except: pass
 try: q.terminate(); q.wait(timeout=10)
 except: q.kill()
 try: os.unlink(mon)
 except: pass
