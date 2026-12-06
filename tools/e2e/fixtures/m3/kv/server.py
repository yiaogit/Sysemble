#!/usr/bin/env python3
"""A small key-value service for the M3 acceptance scenario.

Answers "ok" to a write only after the write is on disk. Version 1 keeps a
log of `key<TAB>value` lines; version 2 a log of JSON objects. Which one runs
is decided by the VERSION file; the upgrade (migrate.py) moves the data from
one to the other.

Protocol, one line each way over TCP:
    PUT <key> <value>   ->  OK
    GET <key>           ->  VAL <value>  |  NONE
    VERSION             ->  <1|2>
Keys and values are non-empty and contain no whitespace.

Everything lives under KV_ROOT (default "/"): <root>/opt/kv/VERSION and
<root>/var/lib/kv/data.v1 or data.v2.
"""
import json
import os
import socketserver
import sys
import threading

ROOT = os.environ.get("KV_ROOT", "/")
OPT = os.path.join(ROOT, "opt/kv")
DATA = os.path.join(ROOT, "var/lib/kv")
PORT = int(os.environ.get("KV_PORT", "8080"))


def version():
    with open(os.path.join(OPT, "VERSION")) as handle:
        return handle.read().strip()


def load(current):
    store = {}
    path = os.path.join(DATA, "data.v" + current)
    if not os.path.exists(path):
        return store
    with open(path) as handle:
        for line in handle:
            if not line.endswith("\n"):
                break  # a write that was cut off; never acknowledged
            if current == "1":
                key, _, value = line.rstrip("\n").partition("\t")
            else:
                record = json.loads(line)
                key, value = record["k"], record["v"]
            store[key] = value
    return store


class Store:
    def __init__(self):
        self.version = version()
        self.lock = threading.Lock()
        self.items = load(self.version)
        os.makedirs(DATA, exist_ok=True)
        self.log = open(os.path.join(DATA, "data.v" + self.version), "a")
        # The log's name must be on disk too before the first "OK".
        directory = os.open(DATA, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)

    def put(self, key, value):
        if self.version == "1":
            line = f"{key}\t{value}\n"
        else:
            line = json.dumps({"k": key, "v": value}) + "\n"
        with self.lock:
            self.log.write(line)
            self.log.flush()
            os.fsync(self.log.fileno())
            self.items[key] = value

    def get(self, key):
        with self.lock:
            return self.items.get(key)


STORE = None


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        for raw in self.rfile:
            parts = raw.decode("utf-8", "replace").split()
            if len(parts) == 3 and parts[0] == "PUT":
                STORE.put(parts[1], parts[2])
                answer = "OK"
            elif len(parts) == 2 and parts[0] == "GET":
                value = STORE.get(parts[1])
                answer = "NONE" if value is None else f"VAL {value}"
            elif parts == ["VERSION"]:
                answer = STORE.version
            else:
                answer = "ERR"
            self.wfile.write((answer + "\n").encode())
            self.wfile.flush()


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


def main():
    global STORE
    STORE = Store()
    with Server(("0.0.0.0", PORT), Handler) as server:
        print(f"kv: version {STORE.version}, {len(STORE.items)} keys, port {PORT}", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    sys.exit(main())
