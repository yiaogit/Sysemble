#!/usr/bin/env python3
"""On the host (the MP segment, R504): judge what `mp-events` printed against
the pointer actions that were sent: the four corners and the middle of a
WIDTHxHEIGHT screen, a left click there, two lines of wheel downwards.

    mp-events-check.py <serial text> <width> <height>

Prints `OK …` or `BAD …` with what was seen. A position matches when it is
within one pixel's worth of the device's range of where that pixel is."""
import re
import sys


def main():
    text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
    width, height = int(sys.argv[2]), int(sys.argv[3])
    ready = re.findall(r"MP-EV-READY (\S+) (-?\d+) (-?\d+) (-?\d+) (-?\d+)", text)
    if not ready:
        print("BAD the reader printed no ranges")
        return 0
    _name, xmin, xmax, ymin, ymax = ready[-1]
    xmin, xmax, ymin, ymax = int(xmin), int(xmax), int(ymin), int(ymax)
    body = text.split(ready[-1][0], 1)[-1] if ready else text
    events = [tuple(int(part) for part in found) for found in re.findall(r"^E (\d+) (\d+) (-?\d+)\s*$", body, re.M)]
    x = y = None
    positions, keys, wheel = [], [], []
    for kind, code, value in events:
        if kind == 3 and code == 0:
            x = value
        elif kind == 3 and code == 1:
            y = value
        elif kind == 0 and x is not None and y is not None:
            if not positions or positions[-1] != (x, y):
                positions.append((x, y))
        elif kind == 1:
            keys.append((code, value))
        elif kind == 2:
            wheel.append((code, value))

    def where(px, size, low, high):
        return low + (px + 0.5) * (high - low + 1) / size

    def near(seen, px, py):
        sx, sy = seen
        tx = where(px, width, xmin, xmax)
        ty = where(py, height, ymin, ymax)
        return abs(sx - tx) <= (xmax - xmin + 1) / width + 1 and abs(sy - ty) <= (ymax - ymin + 1) / height + 1

    wanted = [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1), (width // 2, height // 2)]
    problems = []
    for px, py in wanted:
        if not any(near(seen, px, py) for seen in positions):
            problems.append("no position near pixel (%d,%d)" % (px, py))
    if (272, 1) not in keys:
        problems.append("no left press")
    if (272, 0) not in keys:
        problems.append("no left release")
    # Two lines down: REL_WHEEL (8) adds up to -2, the kernel's convention
    # being negative downwards; REL_WHEEL_HI_RES (11) is reported beside it.
    steps = sum(value for code, value in wheel if code == 8)
    if steps != -2:
        problems.append("the wheel moved %d step(s), expected -2" % steps)
    summary = "range x %d..%d y %d..%d; positions %s; keys %s; wheel %s" % (
        xmin, xmax, ymin, ymax, positions[:12], keys[:6], wheel[:6])
    print(("BAD " + "; ".join(problems) + "; " + summary) if problems else "OK " + summary)
    return 0


if __name__ == "__main__":
    sys.exit(main())
