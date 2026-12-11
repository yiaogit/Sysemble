#!/usr/bin/env python3
import json, socket, struct, sys, time

def recv_exact(s, n):
    b = b""
    while len(b) < n:
        x = s.recv(n - len(b))
        if not x: raise EOFError("eof")
        b += x
    return b

def read_msg(s):
    t = recv_exact(s, 1)[0]
    if t == 0:
        recv_exact(s, 1)
        n = struct.unpack(">H", recv_exact(s, 2))[0]
        rects = []
        for _ in range(n):
            x,y,w,h,enc = struct.unpack(">HHHHi", recv_exact(s, 12))
            if enc != 0: raise RuntimeError("encoding %d" % enc)
            data = recv_exact(s, w*h*(bpp//8))
            rects.append((x,y,w,h,len(data)))
        return t, rects
    if t == 1:  # SetColourMapEntries
        recv_exact(s, 3); n = struct.unpack(">H", recv_exact(s,2))[0]
        recv_exact(s, n*6); return t, None
    if t == 2:  # Bell
        return t, None
    if t == 3:  # ServerCutText
        recv_exact(s, 3); n = struct.unpack(">I", recv_exact(s,4))[0]; recv_exact(s,n)
        return t, None
    raise RuntimeError("msg %d" % t)

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(10); s.connect(sys.argv[1])
banner = recv_exact(s, 12); s.sendall(b"RFB 003.008\n")
n = recv_exact(s, 1)[0]
types = recv_exact(s, n)
if 1 not in types:
    raise SystemExit("security types %r" % types)
s.sendall(b"\x01")
res = struct.unpack(">I", recv_exact(s,4))[0]
if res != 0: raise SystemExit("security result %r" % res)
s.sendall(b"\x01")
head = recv_exact(s, 24)
w,h = struct.unpack(">HH", head[:4])
bpp = head[4]
# head layout: w,h, pixel-format 16, name-len 4
name_len = struct.unpack(">I", head[20:24])[0]
name = recv_exact(s, name_len).decode("utf-8", "replace")
# SetPixelFormat is optional; SetEncodings: raw only
s.sendall(struct.pack(">BBH", 2, 0, 1) + struct.pack(">i", 0))
# full update
s.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, w, h))
t0 = time.perf_counter()
first = read_msg(s); t_first = time.perf_counter() - t0
# incremental update loop for 5 s; send a key after 1 s
start = time.perf_counter(); next_key = start + 0.5; key_sent = None; first_after_key = None
updates = 0; bytes_total = 0; keys = 0
s.settimeout(0.2)
while time.perf_counter() - start < 5.0:
    now = time.perf_counter()
    if now >= next_key:
        s.sendall(struct.pack(">BBHI", 4, 1, 0, 0x61)); s.sendall(struct.pack(">BBHI", 4, 0, 0, 0x61))
        keys += 1
        if key_sent is None: key_sent = now
        next_key += 0.2
    try:
        msg = read_msg(s)
        now = time.perf_counter()
        if msg[0] == 0:
            updates += 1
            for r in msg[1]: bytes_total += r[4]
            if key_sent is not None and first_after_key is None:
                first_after_key = now - key_sent
    except socket.timeout:
        s.sendall(struct.pack(">BBHHHH", 3, 1, 0, 0, w, h))
        continue
    s.sendall(struct.pack(">BBHHHH", 3, 1, 0, 0, w, h))
print(json.dumps({"banner": banner.decode("ascii", "replace").strip(), "width": w, "height": h,
                  "bpp": bpp, "name": name, "first_update_s": t_first,
                  "updates_5s": updates, "update_rate_per_s": updates/5.0,
                  "bytes_5s": bytes_total, "keys_sent": keys, "key_to_first_update_s": first_after_key}, indent=2, sort_keys=True))
