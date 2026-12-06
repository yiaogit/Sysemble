#!/usr/bin/env python3
"""Keep writing to the key-value service and remember what it acknowledged.

    client.py <server address> [port]

Writes k-1, k-2, ... with values v-1, v-2, ...; after each "OK" the key goes
on the end of <root>/var/lib/kvc/acked, on disk before the next write. When
the server cannot be reached the same key is tried again half a second
later. Runs until killed.
"""
import os
import socket
import sys
import time

ROOT = os.environ.get("KV_ROOT", "/")
STATE = os.path.join(ROOT, "var/lib/kvc")


def main():
    server = sys.argv[1]
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 8080
    os.makedirs(STATE, exist_ok=True)
    acked = open(os.path.join(STATE, "acked"), "a")
    number = sum(1 for _ in open(os.path.join(STATE, "acked"))) + 1
    connection = None
    while True:
        key, value = f"k-{number}", f"v-{number}"
        try:
            if connection is None:
                connection = socket.create_connection((server, port), timeout=3)
                stream = connection.makefile("rw")
            stream.write(f"PUT {key} {value}\n")
            stream.flush()
            if stream.readline().strip() != "OK":
                raise OSError("no OK")
        except OSError:
            if connection is not None:
                connection.close()
            connection = None
            time.sleep(0.5)
            continue
        acked.write(key + "\n")
        acked.flush()
        os.fsync(acked.fileno())
        number += 1
        time.sleep(0.1)


if __name__ == "__main__":
    sys.exit(main())
