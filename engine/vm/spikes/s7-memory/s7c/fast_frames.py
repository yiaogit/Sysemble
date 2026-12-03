#!/usr/bin/env python3
import argparse,base64,json,os,socket,subprocess,time
a=argparse.ArgumentParser(); a.add_argument('--tag',default='s7c'); a.add_argument('--mode',default='main'); a=a.parse_args()
out='/var/tmp/s7c-fast'; os.makedirs(out,exist_ok=True); os.makedirs(out+'/truth',exist_ok=True)
ov=f'/var/tmp/{a.tag}-ov.qcow2'; subprocess.run(['qemu-img','create','-f','qcow2','-b','/work/qemu/base.qcow2','-F','qcow2',ov],check=True,stdout=subprocess.DEVNULL)
mon=f'/var/tmp/{a.tag}-mon'; ser=f'/var/tmp/{a.tag}-ser'
for p in (mon,ser):
 try: os.unlink(p)
 except: pass
q=subprocess.Popen(['qemu-system-x86_64','-machine','pc','-accel','tcg,thread=multi','-m','1024','-smp','2','-drive',f'file={ov},if=virtio,format=qcow2','-drive','file=/var/tmp/s7-seed.iso,if=virtio,format=raw,readonly=on','-display','none','-vga','std','-boot','menu=on','-monitor',f'unix:{mon},server=on,wait=off','-serial',f'unix:{ser},server=on,wait=off'],stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
def conn(p):
 for _ in range(600):
  try:
   s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(p); s.settimeout(1); return s
  except: time.sleep(.05)
 raise RuntimeError('connect '+p)
try:
 ms=conn(mon); ss=conn(ser); data=b''; start=time.time()
 while time.time()-start<240:
  try: data+=ss.recv(65536)
  except socket.timeout: pass
  if b'login:' in data: break
  if q.poll() is not None: raise RuntimeError('qemu dead')
 def shot(n):
  p=f'{out}/{n}.ppm'; ms.sendall(f'screendump {p}\n'.encode()); time.sleep(.5)
  try: ms.recv(65536)
  except: pass
  return p
 shot(a.tag+'-login')
 if a.mode=='login':
  print(json.dumps({'tag':a.tag,'boot':round(time.time()-start,3)})); raise SystemExit(0)
 ss.sendall(b'debian\n'); time.sleep(.5)
 def wait(s,seconds=20):
  global data
  end=time.time()+seconds
  while time.time()<end and s not in data:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
 wait(b'assword:'); ss.sendall(b's7test\n'); wait(b'$ ',30)
 def send(cmd):
  global data
  ss.sendall(cmd.encode()+b'\n'); time.sleep(.2)
  end=time.time()+20
  while time.time()<end:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
   if data.rstrip().endswith(b'$ '): break
 def readfile(path):
  global data
  m='__S7C__'; ss.sendall(f'echo {m}; cat {path}; echo {m}\n'.encode()); time.sleep(.3)
  end=time.time()+30
  while time.time()<end and data.count(m.encode())<2:
   try: data+=ss.recv(65536)
   except socket.timeout: pass
  t=data.decode('utf-8','replace'); parts=t.split(m)
  return parts[-2].replace('\r','') if len(parts)>=3 else ''
 def capture(name,path):
  send(f"sudo sh -c 'printf \"\\033[2J\\033[H\" > /dev/tty1; cat {path} > /dev/tty1'"); time.sleep(.4); shot(a.tag+'-'+name)
  text=readfile(path); open(f'{out}/truth/{name}.txt','w').write(text)
 send('ls -la /etc | head -22 | cut -c1-80 > /tmp/a.txt'); capture('ls-1','/tmp/a.txt')
 send('ls -la /usr/bin | head -22 | cut -c1-80 > /tmp/b.txt'); capture('ls-2','/tmp/b.txt')
 send('sudo dmesg | tail -20 | cut -c1-80 > /tmp/c.txt'); capture('dmesg-1','/tmp/c.txt')
 send('sudo dmesg | head -20 | cut -c1-80 > /tmp/d.txt'); capture('dmesg-2','/tmp/d.txt')
 mixed1='''0O 1lI | ( ) [ ] { }\n/var/lib/dpkg/info/libc6_2.36-9.list\n6.1.0-57-cloud-amd64\n# command line starts here\n$ second command line\nNAME     SIZE     STATUS\nalpha     12      OK\nbeta       7      FAIL\nALLCAPS TEXT 123\n0123456789 .,;:!?@#$%^&*()'''
 mixed2='''O0 Il1 |/\\\\\n/usr/lib/x86_64-linux-gnu/libc.so.6\nversion 2.36-9+deb12u10\n# hash command\n$ dollar command\nCOLUMN1  COLUMN2  COLUMN3\none       two      three\nABCDEFGHIJKLMNOP\n1234567890 !@#$%^&*()'''
 for name,content in [('mixed-1',mixed1),('mixed-2',mixed2)]:
  b=base64.b64encode(content.encode()).decode(); send(f'echo {b} | base64 -d | sudo tee /tmp/{name}.txt >/dev/null'); capture(name,f'/tmp/{name}.txt')
 # issue
 send('sudo agetty --show-issue > /tmp/issue.txt'); iss=readfile('/tmp/issue.txt'); open(f'{out}/truth/login.txt','w').write(iss)
 print(json.dumps({'tag':a.tag,'truth':out+'/truth'})); 
finally:
 try:
  ms.sendall(b'quit\n')
 except: pass
 try: q.terminate(); q.wait(timeout=10)
 except: q.kill()
 for p in (mon,ser):
  try: os.unlink(p)
  except: pass
 try: os.unlink(ov)
 except: pass
