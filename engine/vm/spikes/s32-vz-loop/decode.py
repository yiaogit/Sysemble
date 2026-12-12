#!/usr/bin/env python3
"""S32: one line for each of the six runs."""
import json, os, sys

out = sys.argv[1]
print("loop     window  finished  surface    still: frames changed   scrolling: frames changed  /s     hidden")
for window in ("yes", "no"):
    for loop in ("app", "events", "runloop"):
        run = os.path.join(out, f"{loop}-window-{window}")
        path = os.path.join(run, "result.json")
        if not os.path.exists(path):
            why = "stopped after the wait" if os.path.exists(os.path.join(run, "timeout")) else "no result"
            print(f"{loop:8} {window:7} no ({why})")
            continue
        with open(path) as handle:
            result = json.load(handle)
        still = result.get("frames_still", {})
        moving = result.get("frames_scrolling", {})
        seconds = moving.get("frames", 0) / moving["frames_per_s"] if moving.get("frames_per_s") else 0
        rate = moving.get("frames_changed", 0) / seconds if seconds else 0
        print(
            f"{loop:8} {window:7} yes       {moving.get('surface', still.get('surface', '?')):10} "
            f"{still.get('frames', 0):6} {still.get('frames_changed', 0):7}   "
            f"{moving.get('frames', 0):10} {moving.get('frames_changed', 0):7}  {rate:5.1f}  "
            f"{result.get('hidden_all_along')}"
        )
