import socket, time, sys
dev=sys.argv[1].encode()
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, dev)
s.settimeout(5)
t=time.time()
try:
 s.connect(('1.1.1.1',443)); print('connected',s.getpeername())
except Exception as e: print(type(e).__name__,str(e))
print('elapsed',round(time.time()-t,3))
