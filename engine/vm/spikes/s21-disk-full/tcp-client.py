import socket,time
s=socket.create_connection(('10.20.0.2',9999)); n=0
with open('/tmp/tcp-client-count','w') as f:
 for i in range(300):
  try: s.sendall(b'x'*1024); n+=1024; f.write(str(n)+'\n'); f.flush()
  except Exception as e: f.write('ERR '+repr(e)+'\n'); f.flush(); break
  time.sleep(0.1)
