#!/usr/bin/env python3
"""Check that every write the server acknowledged to this client is there.

    verify-acked.py <server address> [port]

Exit 0 and print the count when all are there; exit 1 and name the first one
that is missing or wrong; exit 2 when the server cannot be asked.
"""
import os
import socket
import sys

ROOT = os.environ.get("KV_ROOT", "/")


def main():
    server = sys.argv[1]
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 8080
    with open(os.path.join(ROOT, "var/lib/kvc/acked")) as handle:
        keys = [line.strip() for line in handle if line.strip()]
    try:
        connection = socket.create_connection((server, port), timeout=10)
    except OSError as error:
        print(f"cannot reach {server}:{port}: {error}")
        return 2
    stream = connection.makefile("rw")
    for key in keys:
        stream.write(f"GET {key}\n")
        stream.flush()
        answer = stream.readline().strip()
        expected = "VAL v-" + key.split("-", 1)[1]
        if answer != expected:
            print(f"{key}: expected `{expected}`, got `{answer}`")
            return 1
    print(f"all {len(keys)} acknowledged writes are there")
    return 0


if __name__ == "__main__":
    sys.exit(main())
