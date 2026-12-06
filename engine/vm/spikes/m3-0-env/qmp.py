#!/usr/bin/env python3
"""Send QMP commands to a running emulator and print what went and what came back.

    qmp.py SOCKET '{"execute": ...}' ...

Every command is sent after the capabilities handshake; events that arrive in
between are printed as "event ..." lines. Exits 1 if any command got an error.
"""
import json
import socket
import sys


def main():
    sock = socket.socket(socket.AF_UNIX)
    sock.settimeout(30)
    sock.connect(sys.argv[1])
    stream = sock.makefile("rw")

    def read():
        while True:
            line = stream.readline()
            if not line:
                return None
            message = json.loads(line)
            if "event" in message:
                print("event", json.dumps(message))
                continue
            return message

    read()
    failed = False
    for text in ['{"execute": "qmp_capabilities"}'] + sys.argv[2:]:
        stream.write(text + "\n")
        stream.flush()
        print(">>", text)
        answer = read()
        print("<<", json.dumps(answer))
        if answer is None or "error" in answer:
            failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
