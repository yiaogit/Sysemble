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
        "v": 11,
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
    # Only a door that answers counts: a file left by an earlier host is not
    # one, and the request then goes to the socket like any other.
    door = os.path.join(os.path.dirname(path), "user-door.sock")
    stream = None
    if actor == "user" and os.path.exists(door):
        stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            stream.connect(door)
        except OSError:
            stream.close()
            stream = None
    if stream is None:
        stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        stream.connect(path)
    try:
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
