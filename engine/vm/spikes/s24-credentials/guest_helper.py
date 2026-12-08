#!/usr/bin/env python3
"""Git credential helper: forward get to the workspace's Unix socket."""
import socket
import sys

SOCKET = "/tmp/s24-cred.sock"


def main():
    action = sys.argv[1] if len(sys.argv) > 1 else ""
    if action != "get":
        return 0
    payload = sys.stdin.buffer.read()
    connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    connection.connect(SOCKET)
    connection.sendall(payload)
    connection.shutdown(socket.SHUT_WR)
    while True:
        chunk = connection.recv(4096)
        if not chunk:
            break
        sys.stdout.buffer.write(chunk)
    connection.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
