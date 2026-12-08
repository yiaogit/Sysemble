#!/usr/bin/env python3
"""A one-workspace HTTPS credential helper over a Unix socket.

Reads one git-credential request (key=value lines, blank line ends it) per
connection.  Only protocol=https and host=git.example.test receive the fixed
fake token.  The log names the request's host and whether it was served, never
the token.
"""
import os
import socket
import sys

TOKEN = "s24-fake-token-0123456789"


def parse_request(connection):
    data = b""
    while b"\n\n" not in data:
        chunk = connection.recv(4096)
        if not chunk:
            break
        data += chunk
    values = {}
    for line in data.split(b"\n"):
        text = line.decode("utf-8", "replace").rstrip("\r")
        if not text:
            break
        if "=" in text:
            key, value = text.split("=", 1)
            values[key] = value
    return values


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: cred_server.py <socket>")
    path = sys.argv[1]
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    old = os.umask(0o077)
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(path)
    server.listen(8)
    os.umask(old)
    while True:
        connection, _ = server.accept()
        with connection:
            request = parse_request(connection)
            allowed = request.get("protocol") == "https" and request.get("host") == "git.example.test"
            print(
                "credential request protocol=%s host=%s served=%s"
                % (request.get("protocol", "-"), request.get("host", "-"), "yes" if allowed else "no"),
                file=sys.stderr,
                flush=True,
            )
            if allowed:
                answer = b"username=x-access-token\npassword=" + TOKEN.encode() + b"\n\n"
            else:
                answer = b"\n"
            connection.sendall(answer)


if __name__ == "__main__":
    main()
