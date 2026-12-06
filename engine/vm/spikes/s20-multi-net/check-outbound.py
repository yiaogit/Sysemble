import socket, time
t = time.time()
try:
    s = socket.create_connection(("1.1.1.1", 443), 5, source_address=("10.20.0.1", 0))
    print("connected", s.getpeername())
except Exception as e:
    print(type(e).__name__, str(e))
print("elapsed", round(time.time() - t, 3))
