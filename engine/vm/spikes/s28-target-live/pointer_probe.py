#!/usr/bin/env python3
import base64, json, os, re, socket, struct, sys, time

SER=sys.argv[1]; QMP=sys.argv[2]; PW=open(sys.argv[3]).read().strip()
s=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(0.2); s.connect(SER)
buf=b""
def read_until(needle, timeout=90):
    global buf
    end=time.time()+timeout; out=b""
    while time.time()<end:
        try: x=s.recv(65536)
        except socket.timeout: continue
        if not x: break
        buf+=x; out+=x
        if needle in out: return out
    raise TimeoutError("waiting %r; got %r" % (needle, out[-500:]))
def send(x): s.sendall(x)
# login if the console is not already at a shell
time.sleep(0.4)
try:
    drained=b""
    while True:
        x=s.recv(65536)
        if not x: break
        drained+=x
except Exception:
    pass
if b"$ " not in drained:
    send(b"\n")
    try:
        read_until(b"$ ", 4)
    except Exception:
        read_until(b"login: ")
        send(b"m2e2e\n")
        read_until(b"Password: ")
        send(PW.encode()+b"\n")
        read_until(b"$ ")
send(b"m2e2e\n")
read_until(b"Password: ")
send(PW.encode()+b"\n")
read_until(b"$ ")
# list input devices
send(b"for e in /sys/class/input/event*/; do echo $(basename $e):$(cat $e/device/name); done\n")
out=read_until(b"$ ", 10)
print("--- devices ---"); print(out.decode("utf-8","replace"))
# find QEMU tablet event
m=re.search(r"event(\d+):QEMU USB Tablet", out.decode("utf-8","replace"))
if not m: m=re.search(r"event(\d+):QEMU Virtio Tablet", out.decode("utf-8","replace"))
if not m: raise SystemExit("no tablet device")
ev="event"+m.group(1)
print("using", ev)
# QMP handshake
q=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); q.settimeout(5); q.connect(QMP)
qf=q.makefile("rwb", buffering=0)
qf.readline()
def qcmd(obj):
    qf.write((json.dumps(obj)+"\n").encode()); return json.loads(qf.readline())
qcmd({"execute":"qmp_capabilities"})
def evsend(events):
    r=qcmd({"execute":"input-send-event","arguments":{"events":events}})
    if "error" in r: print("QMP error",r)
    return r
# 5 absolute points
points=[(0,0),(8192,8192),(16384,16384),(24576,24576),(32767,32767)]
send(("sudo -n timeout 4 cat /dev/input/%s | base64 -w0; echo END\n"%ev).encode())
time.sleep(0.4)
for x,y in points:
    evsend([{"type":"abs","data":{"axis":"x","value":x}},{"type":"abs","data":{"axis":"y","value":y}}])
    time.sleep(0.08)
# button down/up and wheel
evsend([{"type":"btn","data":{"down":True,"button":"left"}}])
evsend([{"type":"btn","data":{"down":False,"button":"left"}}])
evsend([{"type":"btn","data":{"down":True,"button":"wheel-up"}}])
evsend([{"type":"btn","data":{"down":False,"button":"wheel-up"}}])
out=read_until(b"END", 8)
# base64 between command echo and END
text=out.decode("utf-8","replace")
b64="".join(x for x in text.splitlines() if re.fullmatch(r"[A-Za-z0-9+/=]+", x.strip()) and x.strip()!="END")
raw=base64.b64decode(b64)
print("--- raw bytes", len(raw)); print(" ".join(f"{b:02x}" for b in raw[:240]))
# parse evdev events 24 bytes
events=[]
for i in range(0,len(raw)-23,24):
    sec,usec,typ,code,val=struct.unpack_from("<qqHHi",raw,i)
    events.append((typ,code,val))
print("--- parsed")
abspts=[]; cur={}
for typ,code,val in events:
    if typ==3 and code==0: cur['x']=val
    elif typ==3 and code==1: cur['y']=val
    elif typ==0 and cur:
        abspts.append((cur.get('x'),cur.get('y'))); cur={}
    elif typ==1: print("KEY", code, val)
    elif typ==2: print("REL", code, val)
print("ABS", abspts)
# save
json.dump({"device":ev,"points":points,"abs":abspts,"events":events},open(sys.argv[4],"w"),indent=2)
