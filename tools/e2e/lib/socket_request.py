#!/usr/bin/env python3
"""Send one request to the Sysemble runtime socket and print the final frame."""
import json
import os
import socket
import sys


def main() -> int:
    if len(sys.argv) < 5:
        print("usage: socket_request.py <socket> <method> <params-json> <session> [actor]", file=sys.stderr)
        return 2
    path, method, params_text, session = sys.argv[1:5]
    actor = sys.argv[5] if len(sys.argv) > 5 else None
    request = {
        "v": 2,
        "id": "e2e",
        "method": method,
        "params": json.loads(params_text),
        "client": {
            "cli": "runtime-real",
            "session": session,
            "agent": "runtime-real",
            "cwd": "/tmp",
        },
    }
    if actor:
        request["client"]["actor"] = actor
    # The user's own decisions come only from the app's process (M4 contract
    # Q3); a test host started with --trust-client-actor offers that path as
    # user-door.sock next to its socket.
    door = os.path.join(os.path.dirname(path), "user-door.sock")
    if actor == "user" and os.path.exists(door):
        path = door
    stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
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
                    return 0
    finally:
        stream.close()
    print("no final frame", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
