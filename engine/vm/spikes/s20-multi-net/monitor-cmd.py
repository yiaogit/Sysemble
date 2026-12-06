import socket,sys,time
path=sys.argv[1]; cmd=sys.argv[2]
s=socket.socket(socket.AF_UNIX); s.connect(path); time.sleep(0.2); s.sendall((cmd+'\n').encode()); s.settimeout(2); out=b''
try:
 while True:
  b=s.recv(4096)
  if not b: break
  out+=b
except Exception: pass
print(out.decode(errors='replace'))
