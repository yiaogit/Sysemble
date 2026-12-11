#!/usr/bin/env python3
import base64,json,re,socket,struct,sys,time
SER,QMP,OUT=sys.argv[1:4]
s=socket.socket(socket.AF_UNIX); s.settimeout(.3); s.connect(SER); time.sleep(.4)
try:
 while s.recv(65536): pass
except: pass
s.sendall(b'\n'); out=b''
end=time.time()+2
while time.time()<end:
 try:
  x=s.recv(65536)
  if x: out+=x
 except socket.timeout: pass
print('shell:',out[-200:].decode('utf-8','replace'))
q=socket.socket(socket.AF_UNIX); q.settimeout(5); q.connect(QMP); f=q.makefile('rwb',buffering=0); f.readline()
def qcmd(o):
 f.write((json.dumps(o)+'\n').encode()); return json.loads(f.readline())
qcmd({'execute':'qmp_capabilities'})
def send(es):
 r=qcmd({'execute':'input-send-event','arguments':{'events':es}})
 if 'error' in r: print('QMP',r)
# determine tablet event
for evn in range(8):
 s.sendall(("test -e /dev/input/event%d && cat /sys/class/input/event%d/device/name || true\n"%(evn,evn)).encode()); time.sleep(.1)
 out=b''; end=time.time()+.4
 while time.time()<end:
  try:
   x=s.recv(65536)
   if x: out+=x
  except socket.timeout: pass
 if b'QEMU Virtio Tablet' in out or b'QEMU USB Tablet' in out:
  ev='/dev/input/event%d'%evn; print('device',ev,out.decode('utf-8','replace').strip()); break
else: raise SystemExit('no tablet')
# start cat
s.sendall(("sudo -n timeout 5 cat %s | base64 -w0; echo END\n"%ev).encode()); time.sleep(.5)
pts=[(0,0),(8192,8192),(16384,16384),(24576,24576),(32767,32767)]
for x,y in pts:
 send([{'type':'abs','data':{'axis':'x','value':x}},{'type':'abs','data':{'axis':'y','value':y}}]); time.sleep(.1)
send([{'type':'btn','data':{'down':True,'button':'left'}}]); send([{'type':'btn','data':{'down':False,'button':'left'}}])
send([{'type':'btn','data':{'down':True,'button':'wheel-up'}}]); send([{'type':'btn','data':{'down':False,'button':'wheel-up'}}])
out=b''; end=time.time()+8
while time.time()<end:
 try:
  x=s.recv(65536)
  if x:
   out+=x
   if b'END' in out: break
 except socket.timeout: pass
text=out.decode('utf-8','replace'); print(text[-500:])
b64=''.join(line.strip() for line in text.splitlines() if re.fullmatch(r'[A-Za-z0-9+/=]+',line.strip()))
raw=base64.b64decode(b64)
events=[struct.unpack_from('<qqHHi',raw,i) for i in range(0,len(raw)-23,24)]
print('raw',len(raw),'events',len(events))
ab=[]; cur={}
for sec,usec,t,c,v in events:
 if t==3 and c==0: cur['x']=v
 elif t==3 and c==1: cur['y']=v
 elif t==0 and cur: ab.append((cur.get('x'),cur.get('y'))); cur={}
 elif t==1: print('KEY',c,v)
 elif t==2: print('REL',c,v)
print('ABS',ab)
json.dump({'points':pts,'abs':ab,'events':[(t,c,v) for _,_,t,c,v in events]},open(OUT,'w'),indent=2)
