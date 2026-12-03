#!/usr/bin/env python3
import argparse, base64, hashlib, json, os, socket, subprocess, sys, time
ap=argparse.ArgumentParser()
ap.add_argument('--memory',type=int,default=1024)
ap.add_argument('--tag',required=True)
ap.add_argument('--mode',default='main')
ap.add_argument('--terminal-only', action='store_true')
ap.add_argument('--base',default='/work/qemu/base.qcow2')
ap.add_argument('--seed',default='/var/tmp/s7-seed.iso')
ap.add_argument('--shots',default='/var/tmp/s7c-shots')
a=ap.parse_args(); os.makedirs(a.shots,exist_ok=True)
overlay=f'/var/tmp/s7c-{a.tag}.qcow2'
subprocess.run(['qemu-img','create','-f','qcow2','-b',a.base,'-F','qcow2',overlay],check=True,stdout=subprocess.DEVNULL)
mon=f'/var/tmp/s7c-{a.tag}-mon.sock'; ser=f'/var/tmp/s7c-{a.tag}-ser.sock'
for p in (mon,ser):
 try: os.unlink(p)
 except FileNotFoundError: pass
q=subprocess.Popen(['qemu-system-x86_64','-machine','pc','-accel','tcg,thread=multi','-m',str(a.memory),'-smp','2',
 '-drive',f'file={overlay},if=virtio,format=qcow2','-drive',f'file={a.seed},if=virtio,format=raw,readonly=on',
 '-display','none','-vga','std','-boot','menu=on','-monitor',f'unix:{mon},server=on,wait=off','-serial',f'unix:{ser},server=on,wait=off'],
 stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
def connect(path,timeout=30):
 end=time.monotonic()+timeout
 while time.monotonic()<end:
  try:
   s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(path); s.settimeout(1); return s
  except OSError: time.sleep(.05)
 raise RuntimeError('cannot connect '+path)
try:
 ms=connect(mon); ss=connect(ser); data=b''; start=time.monotonic(); login_at=None; deadline=start+240
 while time.monotonic()<deadline:
  try: chunk=ss.recv(65536)
  except socket.timeout: chunk=b''
  if chunk:
   data+=chunk
   if b'login:' in data: login_at=time.monotonic()-start; break
  if q.poll() is not None: raise RuntimeError('qemu exited before login: '+data[-1000:].decode('utf-8','replace'))
 if login_at is None: raise RuntimeError('login timeout: '+data[-2000:].decode('utf-8','replace'))
 def shot(name):
  p=f'{a.shots}/{a.tag}-{name}.ppm'; ms.sendall(f'screendump {p}\n'.encode()); time.sleep(.5)
  try: ms.recv(65536)
  except Exception: pass
  return p
 shot('login')
 if a.mode=='login2':
  print(json.dumps({'tag':a.tag,'mode':a.mode,'boot_seconds':round(login_at,3),'login_shot':f'{a.shots}/{a.tag}-login.ppm'},ensure_ascii=False)); raise SystemExit(0)
 # serial login
 ss.sendall(b'debian\n'); time.sleep(.5); data+=ss.recv(65536) if False else b''
 def read_until(needle, seconds=30):
  global data
  end=time.monotonic()+seconds
  while time.monotonic()<end and needle not in data:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
  return needle in data
 read_until(b'assword:',20); ss.sendall(b's7test\n'); read_until(b'$ ',30)
 def cmd(line, seconds=30):
  global data
  ss.sendall(line.encode()+b'\n'); time.sleep(.2)
  end=time.monotonic()+seconds
  while time.monotonic()<end:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
   if data.rstrip().endswith(b'$ ') or data.rstrip().endswith(b'# '): break
  return data
 def file_b64(path, seconds=30):
  global data
  marker='__S7C_%d__'%int(time.time()*1000)
  ss.sendall(f'echo {marker}; base64 -w0 {path}; echo; echo {marker}\n'.encode()); time.sleep(.5)
  end=time.monotonic()+seconds
  while time.monotonic()<end and data.count(marker.encode())<2:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
  text=data.decode('utf-8','replace'); parts=text.split(marker)
  if len(parts)>=3:
   raw=''.join(parts[-2].split()).replace('\r','')
   try: return base64.b64decode(raw).decode('utf-8','replace')
   except Exception: return ''
  return ''
 truth={}
 def screen_from_file(path):
  cmd(f"sudo sh -c 'printf \"\\\\033[2J\\\\033[H\" > /dev/tty1; cat {path} > /dev/tty1'")
  time.sleep(.5)
 def capture(name, filepath):
  screen_from_file(filepath); time.sleep(.4); shot(name); truth[name]=file_b64(filepath)
 # data sets
 cmd('ls -la /etc | head -22 | cut -c1-80 > /tmp/a.txt')
 capture('ls-1','/tmp/a.txt')
 cmd('ls -la /usr/bin | head -22 | cut -c1-80 > /tmp/b.txt')
 capture('ls-2','/tmp/b.txt')
 cmd('sudo dmesg | tail -20 | cut -c1-80 > /tmp/c.txt')
 capture('dmesg-1','/tmp/c.txt')
 cmd('sudo dmesg | head -20 | cut -c1-80 > /tmp/d.txt')
 capture('dmesg-2','/tmp/d.txt')
 mixed1='''0O 1lI | ( ) [ ] { }\n/var/lib/dpkg/info/libc6_2.36-9.list\n6.1.0-57-cloud-amd64\n# command line starts here\n$ second command line\nNAME     SIZE     STATUS\nalpha     12      OK\nbeta       7      FAIL\nALLCAPS TEXT 123\n0123456789 .,;:!?@#$%^&*()'''
 mixed2='''O0 Il1 |/\\\\\n/usr/lib/x86_64-linux-gnu/libc.so.6\nversion 2.36-9+deb12u10\n# hash command\n$ dollar command\nCOLUMN1  COLUMN2  COLUMN3\none       two      three\nABCDEFGHIJKLMNOP\n1234567890 !@#$%^&*()'''
 for name,content in [('mixed-1',mixed1),('mixed-2',mixed2)]:
  b=base64.b64encode(content.encode()).decode()
  cmd(f'echo {b} | base64 -d | sudo tee /tmp/{name}.txt >/dev/null')
  capture(name,f'/tmp/{name}.txt')
 truth['login']=file_b64('/etc/issue')
 truth['issue_expanded']=cmd('sudo agetty --show-issue') and ''
 # expanded issue separately via base64 command (not file): use script file
 cmd('sudo agetty --show-issue > /tmp/issue.txt')
 truth['issue_expanded']=file_b64('/tmp/issue.txt')
 truth['hostname']=file_b64('/dev/stdin') if False else ''
 # hostname via command, file
 cmd('hostname > /tmp/host.txt'); truth['hostname']=file_b64('/tmp/host.txt')
 if args.terminal_only:
  os.makedirs(f'{a.shots}/truth',exist_ok=True)
  for k,v in truth.items(): open(f'{a.shots}/truth/{a.tag}-{k}.txt','w').write(v)
  print(json.dumps({'tag':a.tag,'mode':'terminal-only','boot_seconds':round(login_at,3),'truth_dir':f'{a.shots}/truth','login_shot':f'{a.shots}/{a.tag}-login.ppm'},ensure_ascii=False))
  raise SystemExit(0)
 # grub edit and reboot; no VGA input
 cmd("sudo cp /etc/default/grub /tmp/grub.orig")
 cmd("sudo sh -c 'grep -q \"^GRUB_TIMEOUT=\" /etc/default/grub && sed -i \"s/^GRUB_TIMEOUT=.*/GRUB_TIMEOUT=60/\" /etc/default/grub || echo GRUB_TIMEOUT=60 >> /etc/default/grub'")
 cmd("sudo sh -c 'grep -q \"^GRUB_TIMEOUT_STYLE=\" /etc/default/grub && sed -i \"s/^GRUB_TIMEOUT_STYLE=.*/GRUB_TIMEOUT_STYLE=menu/\" /etc/default/grub || echo GRUB_TIMEOUT_STYLE=menu >> /etc/default/grub'")
 cmd('sudo update-grub > /tmp/grub-update.txt 2>&1; true')
 cmd('grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg > /tmp/menu.txt; true')
 cmd('grub-install --version > /tmp/grubver.txt; true')
 truth['menu']=file_b64('/tmp/menu.txt'); truth['grubver']=file_b64('/tmp/grubver.txt')
 # screenshots during reboot/menu; serial socket will close
 try: ss.sendall(b'sudo reboot\n')
 except Exception: pass
 time.sleep(2)
 caps=[]
 for i in range(45):
  p=shot(f'grub-{i:02d}'); caps.append(p); time.sleep(2)
  if q.poll() is not None: break
 # save truth and metadata inside validator for host copy
 os.makedirs(f'{a.shots}/truth',exist_ok=True)
 for k,v in truth.items(): open(f'{a.shots}/truth/{a.tag}-{k}.txt','w').write(v)
 print(json.dumps({'tag':a.tag,'mode':'main','boot_seconds':round(login_at,3),'shots':caps,
  'truth_dir':f'{a.shots}/truth','login_shot':f'{a.shots}/{a.tag}-login.ppm'},ensure_ascii=False))
finally:
 try: ms.sendall(b'quit\n')
 except Exception: pass
 try: q.terminate()
 except Exception: pass
 try: q.wait(timeout=10)
 except Exception: q.kill()
 for p in (mon,ser):
  try: os.unlink(p)
  except Exception: pass
 try: os.unlink(overlay)
 except Exception: pass
