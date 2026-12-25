"""Join stdin/stdout to a Unix socket (ssh ProxyCommand)."""
import os, socket, sys, threading
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
def up():
    while (b := os.read(0, 65536)): s.sendall(b)
    try: s.shutdown(socket.SHUT_WR)
    except OSError: pass
threading.Thread(target=up, daemon=True).start()
while (b := s.recv(65536)):
    while b: b = b[os.write(1, b):]
