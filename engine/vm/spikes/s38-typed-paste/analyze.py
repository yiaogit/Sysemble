#!/usr/bin/env python3
"""Recompute the S38 part-A numbers from the saved raw files and results.

Usage: python3 analyze.py <image-result-dir> [<image-result-dir> ...]
The script reads received *.bin files and the per-item *-result.json files,
prints a compact table, and writes nothing.  All numbers are derived from the
raw bytes and timestamps in those files.
"""
import hashlib
import json
import os
import statistics
import sys


def load(path):
    with open(path) as handle:
        return json.load(handle)


def norm(data):
    out = bytearray()
    i = 0
    while i < len(data):
        if data[i] == 13:
            out.append(10)
            if i + 1 < len(data) and data[i + 1] == 10:
                i += 1
        else:
            out.append(data[i])
        i += 1
    return bytes(out)


def one(base):
    print("\n=== " + base)
    a_path = os.path.join(base, "a-result.json")
    if os.path.exists(a_path):
        a = load(a_path)
        for key, expfile, gotfile in (
                ("chars97", "a-97-expected.bin", "a-97-received.bin"),
                ("mixed200", "a-mixed-200-expected.bin", "a-mixed-200-received.bin")):
            exp = open(os.path.join(base, expfile), "rb").read()
            got = norm(open(os.path.join(base, gotfile), "rb").read())
            print("a", key, "expected", len(exp), "got", len(got), "equal", exp == got,
                  "duration_ms=%.1f" % a[key]["typing"]["duration_ms"],
                  "cps=%.2f" % a[key]["typing"]["chars_per_s"],
                  "events=", a[key]["typing"]["event_count"])

    bsum = os.path.join(base, "b-summary.json")
    if os.path.exists(bsum):
        s = load(bsum)
        print("b fastest:", s.get("fastest_all_three_equal_ms"))
        exp = open(os.path.join(base, "b-1024-expected.bin"), "rb").read()
        runs = load(os.path.join(base, "b-runs.partial.json"))["runs"]
        for h in [50, 30, 20, 10, 5, 2]:
            xs = [x for x in runs if x["tier_ms"] == h]
            ok = all(norm(open(os.path.join(base, "b-%d-r%d.bin" % (h, p)), "rb").read()) == exp
                     for p in (1, 2, 3))
            rates = [1024 / (x["duration_ms"] / 1000) for x in xs]
            print("  %d+%d: equal3=%s cps %.3f %.3f %.3f events %s" %
                  (h, h, ok, rates[0], rates[1], rates[2],
                   sorted(set(x["event_count"] for x in xs))))

    cpath = os.path.join(base, "c-result.json")
    if os.path.exists(cpath):
        c = load(cpath)
        allv = [x["total_ms"] for x in c["surface_reads"]]
        during = [x["total_ms"] for x in c["surface_reads"]
                  if x["requested_ms"] <= c["typing"]["duration_ms"]]
        print("c: equal", c["comparison"]["equal"], "reads", len(allv),
              "during", len(during), "max all %.2f" % max(allv),
              "max during %.2f" % max(during),
              "median %.2f" % statistics.median(allv),
              "under1000", c["all_under_1000_ms"])

    dpath = os.path.join(base, "d-result.json")
    if os.path.exists(dpath):
        d = load(dpath)
        for k, v in d.items():
            t = v["typing"]
            print("d", k, "events", t["event_count"], "cancelled", t["cancelled"],
                  "to_handled_ms %.2f" % t["signal_to_handled_ms"],
                  "last_minus_signal_ms %.2f" % t["last_event_minus_signal_ms"],
                  "received", v["received_after_300ms"],
                  "probe", v["probe_after_cancel"]["got_character"],
                  "release", v["released_all_modifiers_immediately"])

    gpath = os.path.join(base, "g-result.json")
    if os.path.exists(gpath):
        g = load(gpath)
        print("g: available", g.get("available"), "mechanism", g.get("mechanism"),
              "changed", len(g.get("changed", [])), "reason", g.get("reason", ""))
        if g.get("changed"):
            print("   ", g["changed"][:30])


if __name__ == "__main__":
    roots = sys.argv[1:]
    if not roots:
        roots = [os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "..", "..",
                                              "docs", "experiments",
                                              "2026-12-20-s36-s38-part-a", d))
                 for d in ("s38-distro", "s38-desktop")]
    for root in roots:
        one(root)
