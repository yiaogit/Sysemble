import socket,time
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(('10.20.0.2',9999)); s.listen(1)
c,_=s.accept(); n=0
with open('/tmp/tcp-server-count','w') as f:
 while True:
  b=c.recv(4096)
  if not b: break
  n+=len(b); f.write(str(n)+'\n'); f.flush()
