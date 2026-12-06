import socket,json,sys,time,os
sock=sys.argv[1]; cmds=sys.argv[2:]
s=socket.socket(socket.AF_UNIX); s.connect(sock); s.settimeout(3)
def recv():
 out=b''
 try:
  while True:
   b=s.recv(65536)
   if not b: break
   out+=b
   if b'\n' in out: break
 except Exception: pass
 return out.decode(errors='replace')
greet=recv(); print('GREETING',greet.strip())
s.sendall(json.dumps({"execute":"qmp_capabilities"}).encode()+b'\n'); print('CAPS',recv().strip())
for c in cmds:
 obj=json.loads(c); s.sendall(json.dumps(obj).encode()+b'\n'); print('SEND',c); print('RECV',recv().strip())
