#!/usr/bin/env python3
"""Move the data of the key-value service from version 1 to version 2.

Runs at every boot before the service (kv-migrate.service), and from
upgrade.sh. Does something only while an upgrade has been asked for
(<data>/upgrade-requested) and the version is still 1. Safe to cut at any
point: the version-1 log is only removed after the new log and the new
version are both on disk, so a later run starts over from it.

The step between putting the new log in place and writing the new version
is where a power cut hurts most; the script says so on the serial port and
waits there for KV_PAUSE seconds (default 5), so that a check can cut the
power exactly there.
"""
import json
import os
import sys
import time

ROOT = os.environ.get("KV_ROOT", "/")
OPT = os.path.join(ROOT, "opt/kv")
DATA = os.path.join(ROOT, "var/lib/kv")
SERIAL = os.environ.get("KV_SERIAL", "/dev/ttyS0")
PAUSE = float(os.environ.get("KV_PAUSE", "5"))
# Keys with a dash in them are dropped by the migration. Kept False; the
# bisection fixture turns it on in one commit (tools/e2e/fixtures/m3/make-bisect-repo.sh).
SKIP_DASH = False


def say(text):
    print(text, flush=True)
    try:
        with open(SERIAL, "w") as port:
            port.write(text + "\r\n")
    except OSError:
        pass


def fsync_dir(path):
    handle = os.open(path, os.O_RDONLY)
    try:
        os.fsync(handle)
    finally:
        os.close(handle)


def write_durably(path, text):
    temporary = path + ".tmp"
    with open(temporary, "w") as handle:
        handle.write(text)
        handle.flush()
        os.fsync(handle.fileno())
    os.rename(temporary, path)
    fsync_dir(os.path.dirname(path))


def main():
    marker = os.path.join(DATA, "upgrade-requested")
    version_file = os.path.join(OPT, "VERSION")
    with open(version_file) as handle:
        current = handle.read().strip()
    if current == "2":
        if os.path.exists(marker):
            os.remove(marker)
            fsync_dir(DATA)
        old = os.path.join(DATA, "data.v1")
        if os.path.exists(old):
            os.remove(old)
            fsync_dir(DATA)
        return 0
    if not os.path.exists(marker):
        return 0
    say("kv: migrating")
    items = {}
    old = os.path.join(DATA, "data.v1")
    if os.path.exists(old):
        with open(old) as handle:
            for line in handle:
                if not line.endswith("\n"):
                    break
                key, _, value = line.rstrip("\n").partition("\t")
                items[key] = value
    lines = [
        json.dumps({"k": key, "v": value}) + "\n"
        for key, value in items.items()
        if not (SKIP_DASH and "-" in key)
    ]
    write_durably(os.path.join(DATA, "data.v2"), "".join(lines))
    say(f"kv: new log in place, {len(lines)} keys; writing the version")
    time.sleep(PAUSE)
    write_durably(version_file, "2\n")
    os.remove(marker)
    if os.path.exists(old):
        os.remove(old)
    fsync_dir(DATA)
    say("kv: migrated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
