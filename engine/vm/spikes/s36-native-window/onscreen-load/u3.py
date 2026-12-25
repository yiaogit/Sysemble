#!/usr/bin/env python3
import os
import sys
import time

PROG = "/run/sysemble/out/u3.progress.json"

def write_progress(i, t0):
    try:
        tmp = PROG + ".tmp"
        with open(tmp, "w") as f:
            f.write('{"iterations": %d, "elapsed": %.6f}\n' % (i, time.monotonic() - t0))
        os.replace(tmp, PROG)
    except OSError:
        pass

def main():
    i = 0
    t0 = time.monotonic()
    write_progress(0, t0)
    while i < 20000:
        sys.stdout.write("\r%06d" % i)
        sys.stdout.flush()
        i += 1
        if i % 25 == 0:
            write_progress(i, t0)
        time.sleep(0.01)
    write_progress(i, t0)

if __name__ == "__main__":
    main()
