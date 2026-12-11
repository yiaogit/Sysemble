#!/usr/bin/env python3
import base64,json,re,socket,struct,sys,time
SER,QMP,PW,OUT=sys.argv[1:5]
s=socket.socket(socket.AF_UNIX); s.settimeout(.3); s.connect(SER)
def until(n,t=90):
 out=b''; end=time.time()+t
 while time.time()<end:
  try: x=s.recv(65536)
  except socket.timeout: continue
  if not x: break
  out+=x
  if n in out: return out
 raise TimeoutError(repr(out[-300:]))
until(b'login: ',120); s.sendall(b'm2e2e\n'); until(b'Password: ',10); s.sendall(open(PW).read().strip().encode()+b'\n'); until(b'$ ',10)
def sh(cmd,t=1):
 s.sendall((cmd+'\n').encode()); out=b''; end=time.time()+t
 while time.time()<end:
  try:
   x=s.recv(65536)
   if x: out+=x
  except socket.timeout: pass
 return out.decode('utf-8','replace')
print(sh('id; sudo -n true; echo sudo_rc=$?; ls -l /dev/input/event2; sudo -n stdbuf -o0 cat /dev/input/event2 >/tmp/e2p 2>&1 & echo reader=$!', .7))
time.sleep(.5)
print('READY',sh('sudo -n head -c 40 /tmp/e2p | base64 -w0', .5))
q=socket.socket(socket.AF_UNIX); q.settimeout(5); q.connect(QMP); f=q.makefile('rwb',buffering=0); f.readline()
def qc(o): f.write((json.dumps(o)+'\n').encode()); return json.loads(f.readline())
qc({'execute':'qmp_capabilities'})
print('MICE',json.dumps(qc({'execute':'query-mice'})))
print(sh('grep -i virtio /proc/interrupts | grep input', .5))
def send(es):
 try: return qc({'execute':'input-send-event','arguments':{'events':es}})
 except Exception as e: print('QMP EXC',e); return None
for x,y in [(0,0),(8192,8192),(16384,16384),(24576,24576),(32767,32767)]:
 print('SEND',x,y,send([{'type':'abs','data':{'axis':'x','value':x}},{'type':'abs','data':{'axis':'y','value':y}}])); time.sleep(.15)
print('BTN',send([{'type':'btn','data':{'down':True,'button':'left'}}]),send([{'type':'btn','data':{'down':False,'button':'left'}}]))
print('WHEEL',send([{'type':'btn','data':{'down':True,'button':'wheel-up'}}]),send([{'type':'btn','data':{'down':False,'button':'wheel-up'}}]))
time.sleep(.5)
print(sh('grep -i virtio /proc/interrupts | grep input', .5))
b64=sh('sudo -n base64 -w0 /tmp/e2p', .8)
raw=base64.b64decode(''.join(re.findall(r'[A-Za-z0-9+/=]+',b64)))
ev=[struct.unpack_from('<qqHHi',raw,i) for i in range(0,len(raw)-23,24)]
print('RAWLEN',len(raw),'EVENTS',len(ev))
print('FIRST',ev[:20])
json.dump({'mice':qc({'execute':'query-mice'}),'events':[(t,c,v) for _,_,t,c,v in ev]},open(OUT,'w'),indent=2)
