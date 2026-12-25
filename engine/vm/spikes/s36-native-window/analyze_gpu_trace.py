#!/usr/bin/env python3
"""Summarize a guest kernel virtio_gpu command trace (trace-<trial>.txt).

Usage: analyze_gpu_trace.py <trace file>...

For every command type: how many were queued per second, and how long the
device took to answer (queue event to response event with the same seqno).
"""
import json
import re
import statistics
import sys

NAMES = {0x100: "GET_DISPLAY_INFO", 0x101: "RESOURCE_CREATE_2D", 0x102: "RESOURCE_UNREF",
         0x103: "SET_SCANOUT", 0x104: "RESOURCE_FLUSH", 0x105: "TRANSFER_TO_HOST_2D",
         0x106: "RESOURCE_ATTACH_BACKING", 0x107: "RESOURCE_DETACH_BACKING",
         0x300: "UPDATE_CURSOR", 0x301: "MOVE_CURSOR"}
LINE = re.compile(r"^\s*(?P<comm>.+?)-(?P<pid>\d+)\s+\[(?P<cpu>\d+)\]\s+\S+\s+(?P<t>\d+\.\d+):\s+(?P<ev>\w+):\s+(?P<rest>.*)$")

def pct(v, p):
    s = sorted(v)
    return s[min(len(s) - 1, int(round(p * (len(s) - 1))))]

def one(path):
    q = {}          # (vq, seqno) -> (t, type, comm)
    queued = {}     # type -> [t]
    lat = {}        # type -> [ms]
    comms = {}
    first = last = None
    unknown = 0
    for line in open(path, errors="replace"):
        if line.startswith("#"):
            continue
        m = LINE.match(line)
        if not m:
            continue
        t = float(m["t"])
        first = t if first is None else first
        last = t
        kv = dict(x.split("=", 1) for x in m["rest"].split() if "=" in x)
        try:
            typ = int(kv.get("type", "0"), 0)
            seq = kv.get("seqno")
            vq = kv.get("vq")
        except ValueError:
            unknown += 1
            continue
        if m["ev"].endswith("cmd_queue"):
            q[(vq, seq)] = (t, typ, m["comm"].strip())
            queued.setdefault(typ, []).append(t)
            comms.setdefault(typ, {}).setdefault(m["comm"].strip(), 0)
            comms[typ][m["comm"].strip()] += 1
        elif m["ev"].endswith("cmd_response"):
            a = q.pop((vq, seq), None)
            if a:
                lat.setdefault(a[1], []).append((t - a[0]) * 1000.0)
        else:
            unknown += 1
    out = {"file": path, "span_s": (last - first) if first is not None else 0, "unanswered": len(q), "other_lines": unknown, "types": {}}
    for typ, ts in sorted(queued.items()):
        span = ts[-1] - ts[0] if len(ts) > 1 else 0
        gaps = [(b - a) * 1000.0 for a, b in zip(ts, ts[1:])]
        d = {"queued": len(ts), "per_s": (len(ts) - 1) / span if span > 0 else None, "by": comms.get(typ)}
        if gaps:
            d["gap_ms"] = {"median": statistics.median(gaps), "p05": pct(gaps, 0.05), "p95": pct(gaps, 0.95), "max": max(gaps)}
        if typ in lat:
            v = lat[typ]
            d["answer_ms"] = {"n": len(v), "median": statistics.median(v), "p95": pct(v, 0.95), "max": max(v)}
        out["types"][NAMES.get(typ, hex(typ))] = d
    return out

if __name__ == "__main__":
    print(json.dumps([one(p) for p in sys.argv[1:]], indent=1))
