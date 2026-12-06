import socket, time
s=socket.create_connection(('10.20.0.2',9999),5); s.settimeout(5)
with open('/tmp/tcp-client-count','w') as f:
 for i in range(200):
  try: s.sendall(b'x'*1024)
  except Exception as e: f.write('ERR '+repr(e)+'\n'); f.flush(); break
  f.write(str((i+1)*1024)+'\n'); f.flush(); time.sleep(0.1)
