#!/usr/bin/env python3
"""Send one request straight to the runtime socket, even as `user`.

`socket_request.py` sends a user's request through the test host's in-process
door; this helper is for the checks that must see a socket request refused
whatever it says about its actor.
"""
import json
import socket
import sys

if len(sys.argv) != 6:
    print("usage: raw_socket.py <socket> <method> <params-json> <session> <actor>", file=sys.stderr)
    raise SystemExit(2)
path, method, params_text, session, actor = sys.argv[1:6]
request = {
    "v": 11,
    "id": "raw-e2e",
    "method": method,
    "params": json.loads(params_text),
    "client": {
        "cli": "runtime-real",
        "session": session,
        "agent": "runtime-real",
        "cwd": "/tmp",
        "actor": actor,
    },
}
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
    stream.connect(path)
    stream.sendall((json.dumps(request) + "\n").encode())
    with stream.makefile("r", encoding="utf-8") as reader:
        for line in reader:
            line = line.strip()
            if not line:
                continue
            frame = json.loads(line)
            if "result" in frame or "error" in frame:
                print(json.dumps(frame, sort_keys=True))
                raise SystemExit(0)
print("no final frame", file=sys.stderr)
raise SystemExit(1)
