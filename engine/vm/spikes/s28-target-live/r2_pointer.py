#!/usr/bin/env python3
import base64,json,re,socket,struct,sys,time
SER,QMP,OUT=sys.argv[1:4]
s=socket.socket(socket.AF_UNIX); s.settimeout(.3); s.connect(SER); time.sleep(.3)
try:
 while s.recv(65536): pass
except: pass
s.sendall(b'\n'); time.sleep(.2)
try:
 while s.recv(65536): pass
except: pass
def sh(cmd, wait=1.0):
    s.sendall((cmd+'\n').encode()); out=b''; end=time.time()+wait
    while time.time()<end:
        try:
            x=s.recv(65536)
            if x: out+=x
        except socket.timeout: pass
    return out.decode('utf-8','replace')
# restart reader with READY marker, root via sudo -n
print(sh('sudo -n kill 444 2>/dev/null || true; sudo -n rm -f /tmp/e2probe2; sudo -n sh -c "echo READY; exec cat /dev/input/event2" > /tmp/e2probe2 2>&1 & echo reader_started',1.0))
time.sleep(.5)
print(sh('sudo -n head -c 80 /tmp/e2probe2 | base64 -w0; echo',.5))
q=socket.socket(socket.AF_UNIX); q.settimeout(5); q.connect(QMP); f=q.makefile('rwb',buffering=0); f.readline()
def qcmd(o):
 f.write((json.dumps(o)+'\n').encode()); return json.loads(f.readline())
qcmd({'execute':'qmp_capabilities'})
print('QUERY-MICE',json.dumps(qcmd({'execute':'query-mice'})))
# try HMP mouse_set index 0/1
for idx in ['0','1','2']:
 r=qcmd({'execute':'human-monitor-command','arguments':{'command-line':'mouse_set '+idx}})
 print('mouse_set',idx,r)
# interrupts before
before=sh('grep -i virtio /proc/interrupts | grep input',1)
print('INTERRUPTS-BEFORE',before)
def send(events, device=None):
 args={'events':events}
 if device: args['device']=device
 r=qcmd({'execute':'input-send-event','arguments':args})
 print('QMP',device,r)
 return r
for device in [None,'pt']:
 print('=== device',device)
 # one point to test
 send([{'type':'abs','data':{'axis':'x','value':32767}},{'type':'abs','data':{'axis':'y','value':32767}}],device)
 time.sleep(.3)
 # 5 points
 for x,y in [(0,0),(8192,8192),(16384,16384),(24576,24576),(32767,32767)]:
  send([{'type':'abs','data':{'axis':'x','value':x}},{'type':'abs','data':{'axis':'y','value':y}}],device); time.sleep(.15)
 send([{'type':'btn','data':{'down':True,'button':'left'}}],device); send([{'type':'btn','data':{'down':False,'button':'left'}}],device)
 send([{'type':'btn','data':{'down':True,'button':'wheel-up'}}],device); send([{'type':'btn','data':{'down':False,'button':'wheel-up'}}],device)
 time.sleep(.5)
after=sh('grep -i virtio /proc/interrupts | grep input',1)
print('INTERRUPTS-AFTER',after)
time.sleep(.5)
print('FILE-SIZE',sh('sudo -n stat -c %s /tmp/e2probe2',.5))
b64=sh('sudo -n base64 -w0 /tmp/e2probe2',1)
print('B64LEN',len(b64))
try:
 raw=base64.b64decode(''.join(re.findall(r'[A-Za-z0-9+/=]+',b64)))
except Exception as e: raw=b''; print('b64 err',e)
print('RAWLEN',len(raw))
ev=[struct.unpack_from('<qqHHi',raw,i) for i in range(0,len(raw)-23,24)]
print('EVENTS',len(ev))
print('FIRST',ev[:8])
json.dump({'mouse':qcmd({'execute':'query-mice'}),'events':[(t,c,v) for _,_,t,c,v in ev]},open(OUT,'w'),indent=2)
