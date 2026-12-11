#!/usr/bin/env python3
import base64,json,math,socket,statistics,sys,time
sock=sys.argv[1]; env=sys.argv[2]; out=sys.argv[3]
def rpc():
 t=time.perf_counter(); s=socket.socket(socket.AF_UNIX); s.connect(sock)
 req={"v":2,"id":"r2","method":"target.frame","params":{"env":env},"client":{"cli":"r2","session":"m1","agent":"r2","cwd":"/tmp"}}
 s.sendall((json.dumps(req)+"\n").encode()); f=s.makefile("rb")
 while True:
  line=f.readline()
  if not line: raise RuntimeError("eof")
  o=json.loads(line)
  if "result" in o or "error" in o:
   s.close(); return time.perf_counter()-t,o
def pct(v,q):
 v=sorted(v); return v[min(len(v)-1,int(math.ceil(q*len(v)))-1)]
vals=[]; sizes=[]; dims=[]
for _ in range(100):
 dt,o=rpc()
 if "error" in o: raise RuntimeError(o["error"])
 r=o["result"]; b=base64.b64decode(r["png_base64"]); vals.append(dt); sizes.append(len(b)); dims.append((r["width"],r["height"]))
res={"n":len(vals),"median_ms":statistics.median(vals)*1000,"p95_ms":pct(vals,.95)*1000,"rate_per_s":1/statistics.mean(vals),"bytes_min":min(sizes),"bytes_median":sorted(sizes)[len(sizes)//2],"bytes_max":max(sizes),"dims":dims[0]}
json.dump(res,open(out,"w"),indent=2); print(json.dumps(res,indent=2))
