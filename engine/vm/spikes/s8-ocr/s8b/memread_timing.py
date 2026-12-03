import socket, subprocess, time, os, statistics, json
mon='/tmp/s8b-memtimer-mon'
try: os.unlink(mon)
except: pass
q=subprocess.Popen(['qemu-system-x86_64','-S','-display','none','-monitor',f'unix:{mon},server=on,wait=off'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
def conn():
 for _ in range(200):
  try:
   s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(mon); s.settimeout(1); return s
  except OSError: time.sleep(.05)
 raise RuntimeError('monitor')
s=conn(); vals=[]
for i in range(5):
 t=time.monotonic(); s.sendall(f'pmemsave 753664 4000 "/work/s8b/artifacts/mixed/text-read-{i}.bin"\n'.encode())
 # drain until prompt
 buf=b''
 while b'(qemu)' not in buf:
  try: buf+=s.recv(65536)
  except socket.timeout: break
 vals.append(round((time.monotonic()-t)*1000,3))
s.sendall(b'quit\n')
q.wait(timeout=10)
print(json.dumps({'runs_ms':vals,'median_ms':statistics.median(vals)}))
