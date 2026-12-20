#!/usr/bin/env python3
"""Recompute the S36 part-A numbers from the saved raw results.

Usage: python3 analyze.py [<raw-root>]
The default raw root is docs/experiments/2026-12-20-s36-s38-part-a.  The
script reads only result JSON and the saved PNG frames; it writes no files.
The PNG comparison at the end needs Pillow (available in the workspace's
bundled Python), all other output uses the standard library.
"""
import collections
import json
import os
import statistics
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "..", ".."))
DEFAULT = os.path.join(ROOT, "docs", "experiments", "2026-12-20-s36-s38-part-a")
OUT = sys.argv[1] if len(sys.argv) > 1 else DEFAULT


def load(*parts):
    with open(os.path.join(OUT, *parts)) as handle:
        return json.load(handle)


def summarize_i(name):
    path = os.path.join(OUT, name, "result.json")
    if not os.path.exists(path):
        print(name, "not run")
        return
    r = load(name, "result.json")
    ms = r["moves"]
    print("\n%s: exits=%s hidden=%s notes=%d" %
          (name, r.get("exit"), r.get("hidden_all_along"), len(r.get("notes", []))))
    print("  moves", len(ms), "dimensions", dict(collections.Counter(
        (m.get("width"), m.get("height")) for m in ms)))
    print("  content_changed", sum(m["content_changed"] for m in ms), "/", len(ms),
          "seed_nondecreasing", sum(m["seed_nondecreasing"] for m in ms), "/", len(ms),
          "surface_id_same_as_before", sum(m.get("surface_id_same_as_before", False) for m in ms),
          "/", len(ms))
    print("  nil samples", sum(m["surface_nil_samples"] for m in ms),
          "sample count", min(m["sample_count"] for m in ms), max(m["sample_count"] for m in ms))
    print("  distinct (surface,seed) points", min(m["distinct_seed_points"] for m in ms),
          max(m["distinct_seed_points"] for m in ms),
          "distinct hashes", min(m["distinct_content_hashes"] for m in ms),
          max(m["distinct_content_hashes"] for m in ms))
    print("  first surface ms min/median/max",
          min(m["first_surface_ms"] for m in ms),
          statistics.median(m["first_surface_ms"] for m in ms),
          max(m["first_surface_ms"] for m in ms))
    by = collections.defaultdict(list)
    for m in ms:
        for p in m["seed_points"]:
            by[p["surface_id"]].append(p["seed"])
    for sid, seeds in sorted(by.items()):
        deltas = [b - a for a, b in zip(seeds, seeds[1:])]
        print("  surface", sid, "points", len(seeds), "negative", sum(x < 0 for x in deltas),
              "delta counts", dict(collections.Counter(deltas)))
    print("  target visible/key/app active",
          sum(m["target_window_visible"] for m in ms),
          sum(m["target_window_is_key"] for m in ms), sum(m["app_is_active"] for m in ms))


def summarize_g(name):
    path = os.path.join(OUT, name, "result.json")
    if not os.path.exists(path):
        print(name, "not run")
        return
    r = load(name, "result.json")
    print("\n%s: exits=%s hidden=%s notes=%d" %
          (name, r.get("exit"), r.get("hidden_all_along"), len(r.get("notes", []))))
    for c in r.get("g_cases", []):
        def dims(x):
            return (x.get("width"), x.get("height"))
        before = dims(c.get("before", {}))
        last = dims(c.get("last", {}))
        ds = (c.get("display_size_before", {}).get("width"),
              c.get("display_size_before", {}).get("height"),
              "->", c.get("display_size_after", {}).get("width"),
              c.get("display_size_after", {}).get("height"))
        first_new = next((p["elapsed_ms"] for p in c.get("points", [])
                          if dims(p) != before), None)
        seen = []
        for p in c.get("points", []):
            if dims(p) not in seen:
                seen.append(dims(p))
        print(" ", c["name"], "auto", c["auto_before"], "->", c["auto_after"],
              "view", tuple(c["view_frame_before"]), "->", tuple(c["view_frame_after"]),
              "display", ds, "surface", before, "->", last, "dims seen", seen,
              "first new ms", first_new, "points", len(c.get("points", [])))
        probe = c.get("guest_probe", "")
        for line in probe.splitlines():
            if "virtual_size=" in line or "current " in line:
                print("   ", line.strip()[:180])
    for cname, f1, f2 in [
        ("g-distro", "s36-g-explicit-reconfigure-800x600-before.png",
         "s36-g-explicit-reconfigure-800x600-frame-1.png"),
    ]:
        p = os.path.join(OUT, cname, f1), os.path.join(OUT, cname, f2)
        if both(p):
            try:
                from PIL import Image
                a = Image.open(p[0]).convert("RGB")
                b = Image.open(p[1]).convert("RGB")
                same_crop = a.crop((0, 0, b.width, b.height)).tobytes() == b.tobytes()
                print("  crop equality", cname, b.size, same_crop)
            except Exception as exc:
                print("  crop comparison not available/did not match:", exc)


def both(paths):
    return all(os.path.exists(p) for p in paths)


if __name__ == "__main__":
    print("S36 e:", load("s36-e-geometry.json").get("passed"), "passed,",
          load("s36-e-geometry.json").get("failed"), "failed")
    j = load("s36-j-conditions.json")
    print("S36 j: screen count", j["values"]["nsscreen_count"],
          "main screen", j["values"]["nsscreen_main_present"],
          "active displays", j["values"]["cg_active_display_count"],
          "backing scale", j["values"]["screens"][0]["backing_scale_factor"])
    summarize_i("i-text")
    summarize_i("i-desktop")
    summarize_i("i-distro")
    summarize_g("g-desktop")
    summarize_g("g-distro")
