#!/usr/bin/env python3
"""On the host (the MV segment, R612): judge whether left clicks that a guest
reported with `mp-events` landed on a button drawn on its screen.

    mv-click-check.py <serial text> <width> <height> <x0> <y0> <x1> <y1> <clicks>

The screen is WIDTHxHEIGHT pixels, the button covers the pixels x0..x1 by
y0..y1. Prints `OK ...` when at least CLICKS left presses were seen and every
one of them was inside the button, `BAD ...` otherwise."""
import re
import sys


def main():
    text = open(sys.argv[1], encoding="utf-8", errors="replace").read().replace("\r", "")
    width, height, x0, y0, x1, y1, clicks = (int(value) for value in sys.argv[2:9])
    # The reader runs in the background of a shell, whose prompt may stand on
    # the same line before it.
    ready = list(re.finditer(r"^.*?MP-EV-READY (\S+) (-?\d+) (-?\d+) (-?\d+) (-?\d+)", text, re.M))
    if not ready:
        print("BAD the reader printed no ranges")
        return 0
    xmin, xmax, ymin, ymax = (int(ready[-1].group(index)) for index in range(2, 6))
    x = y = None
    waiting = 0
    presses = []
    # A press and the position it belongs to come in one report, in either
    # order: the press counts where the report ends.
    for found in re.finditer(r"^E (\d+) (\d+) (-?\d+)\s*$", text[ready[-1].end():], re.M):
        kind, code, value = (int(part) for part in found.groups())
        if kind == 3 and code == 0:
            x = value
        elif kind == 3 and code == 1:
            y = value
        elif kind == 1 and code == 272 and value == 1:
            waiting += 1
        elif kind == 0 and waiting:
            if x is None or y is None:
                presses.append(None)
            else:
                presses.append((
                    int((x - xmin) * width / (xmax - xmin + 1)),
                    int((y - ymin) * height / (ymax - ymin + 1)),
                ))
            waiting = 0
    button = "button %d..%d x %d..%d" % (x0, x1, y0, y1)
    problems = []
    if len(presses) < clicks:
        problems.append("%d left press(es), expected %d" % (len(presses), clicks))
    for press in presses:
        if press is None:
            problems.append("a press without a position")
        elif not (x0 <= press[0] <= x1 and y0 <= press[1] <= y1):
            problems.append("a press at pixel (%d,%d) is outside the button" % press)
    summary = "%s; presses at %s" % (button, presses[:8])
    print(("BAD " + "; ".join(problems) + "; " + summary) if problems else "OK " + summary)
    return 0


if __name__ == "__main__":
    sys.exit(main())
