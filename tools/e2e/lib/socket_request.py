#!/usr/bin/env python3
"""Send one request to the Sysemble runtime socket and print the final frame."""
import json
import socket
import sys


def main() -> int:
    if len(sys.argv) < 5:
        print("usage: socket_request.py <socket> <method> <params-json> <session> [actor]", file=sys.stderr)
        return 2
    path, method, params_text, session = sys.argv[1:5]
    actor = sys.argv[5] if len(sys.argv) > 5 else None
    request = {
        "v": 1,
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
