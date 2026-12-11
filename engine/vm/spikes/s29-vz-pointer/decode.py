#!/usr/bin/env python3
"""Decode what s29.swift read in the guest: result.json -> a readable table."""
import json, re, struct, sys

KEYS = {42: "LSHIFT", 54: "RSHIFT", 57: " ", 12: "-", 53: "/", 43: "\\", 41: "`", 13: "=",
        11: "0", 2: "1", 3: "2", 4: "3", 5: "4", 6: "5", 7: "6", 8: "7", 9: "8", 10: "9"}
ROWS = {16: "qwertyuiop", 30: "asdfghjkl", 44: "zxcvbnm"}
for first, letters in ROWS.items():
    for i, c in enumerate(letters):
        KEYS[first + i] = c
SHIFTED = {"-": "_", "\\": "|", "`": "~", "/": "?", "=": "+"}


def events(text):
    """evdev records from od's hex dump (only lines that are all hex bytes)."""
    raw = bytearray()
    for line in text.splitlines():
        parts = line.split()
        if parts and all(re.fullmatch(r"[0-9a-f]{2}", p) for p in parts):
            raw += bytes(int(p, 16) for p in parts)
    out = []
    for i in range(0, len(raw) - 23, 24):
        _, _, typ, code, value = struct.unpack_from("<qqHHi", raw, i)
        out.append((typ, code, value))
    return out


def pointer(evs):
    points, cur, others = [], {}, []
    for typ, code, value in evs:
        if typ == 3 and code in (0, 1):
            cur["x" if code == 0 else "y"] = value
        elif typ == 0 and code == 0:
            if cur:
                points.append((cur.get("x"), cur.get("y")))
                cur = {}
        elif typ != 0:
            others.append((typ, code, value))
    return points, others


def typed(evs):
    out, shift = [], False
    for typ, code, value in evs:
        if typ != 1:
            continue
        name = KEYS.get(code, f"<{code}>")
        if name in ("LSHIFT", "RSHIFT"):
            shift = value != 0
        elif value == 1:
            out.append(SHIFTED.get(name, name.upper()) if shift else name)
    return "".join(out)


r = json.load(open(sys.argv[1]))
print("mode", r.get("mode"), "exit", r.get("exit"), "hidden_all_along", r.get("hidden_all_along"))
for note in r.get("notes", []):
    print("note:", note)
for method in ("view", "window", "app"):
    key = f"pointer_{method}"
    if key in r:
        evs = events(r[key])
        points, others = pointer(evs)
        print(f"pointer via {method}: {len(evs)} events; points {points}; others {others}")
if "pointer_points_window_xy" in r:
    print("sent (window x,y):", r["pointer_points_window_xy"])
if "keyboard" in r:
    evs = events(r["keyboard"])
    got = typed(evs)
    print("keyboard sent:", repr(r.get("keyboard_sent")))
    print("keyboard got: ", repr(got), "MATCH" if got == r.get("keyboard_sent") else "DIFFERENT")
for key in sorted(k for k in r if k.startswith("frames_") or k.endswith("_s") or "resident" in k):
    print(key, json.dumps(r[key], ensure_ascii=False))
