#!/usr/bin/env python3
"""Turn the hidden-window update-rate result.json into summary files.

A "change" is a sample whose (surface id, seed, width, height) differs
from the previous 10 ms sample.  For each 20 s trial the first and last
2 s are discarded; the statistics cover the remaining 16 per-second
counts.
"""

import json
import os
import statistics
import sys


def summarize_numbers(values):
    s = sorted(values)
    return {
        "min": min(s),
        "median": statistics.median(s),
        "mean": sum(s) / len(s),
        "max": max(s),
    }


def json_from_ssh_text(text):
    if not text:
        return None
    text = text.strip()
    try:
        return json.loads(text)
    except Exception:
        start = text.find("{")
        if start >= 0:
            try:
                return json.loads(text[start:])
            except Exception:
                return None
        return None


def load_rate(trial):
    try:
        a = json_from_ssh_text(trial.get("load_progress_start", ""))
        b = json_from_ssh_text(trial.get("load_progress_end", ""))
    except Exception:
        return None
    if not a or not b:
        return None
    counter = "iterations" if "iterations" in b else "frames"
    if counter not in a or counter not in b or "elapsed" not in a or "elapsed" not in b:
        return None
    dcount = b[counter] - a[counter]
    dt = b["elapsed"] - a["elapsed"]
    out = {
        "counter": counter,
        "start": a,
        "end": b,
        "window_delta_count": dcount,
        "window_elapsed_s": dt,
        "window_rate_per_s": (dcount / dt) if dt > 0 else None,
        "whole_trial_rate_per_s": (b[counter] / b["elapsed"]) if b["elapsed"] > 0 else None,
    }
    if "lines_per_frame" in b:
        out["lines_per_frame"] = b["lines_per_frame"]
        out["window_lines_per_s"] = out["window_rate_per_s"] * b["lines_per_frame"] if out["window_rate_per_s"] is not None else None
    return out


def main():
    if len(sys.argv) != 2:
        print("usage: analyze_update_rate.py <out-dir>", file=sys.stderr)
        return 2
    out = sys.argv[1]
    with open(os.path.join(out, "result.json")) as f:
        result = json.load(f)
    trials = result.get("u_trials") or []
    samples = result.get("u_samples") or []

    samples_path = os.path.join(out, "seed-samples.jsonl")
    with open(samples_path, "w") as f:
        for s in samples:
            f.write(json.dumps(s, separators=(",", ":"), sort_keys=True) + "\n")

    by_trial = {}
    for s in samples:
        by_trial.setdefault(s.get("trial"), []).append(s)

    warnings = []
    for t in trials:
        id_ = t["id"]
        counts = t.get("changed_per_second") or []
        if len(counts) != 20:
            warnings.append("%s: changed_per_second length %d" % (id_, len(counts)))
        # Recompute the counts from the raw samples, independent of the
        # numbers accumulated by Swift.
        ss = by_trial.get(id_, [])
        re = [0] * 20
        prev = None
        for s in ss:
            key = (s.get("surface_id"), s.get("seed"), s.get("width"), s.get("height"))
            if prev is not None and key != prev:
                i = int(s["t_ms"] // 1000)
                if i < 0:
                    i = 0
                if i > 19:
                    i = 19
                re[i] += 1
            prev = key
        t["changed_per_second_recomputed"] = re
        t["recomputed_matches"] = re == counts
        if re != counts:
            warnings.append("%s: recomputed counts differ from Swift counts" % id_)
        mid = counts[2:18]
        t["middle_16"] = mid
        t.update(summarize_numbers(mid))
        t["load_rate"] = load_rate(t)
        if ss:
            times = [s["t_ms"] for s in ss]
            diffs = [b - a for a, b in zip(times, times[1:])]
            t["actual_sample_interval_ms_median"] = statistics.median(diffs)
            t["actual_sample_interval_ms_min"] = min(diffs)
            t["actual_sample_interval_ms_max"] = max(diffs)
            t["sample_count_per_second_min"] = min(t["sample_count_per_second"])
            t["sample_count_per_second_max"] = max(t["sample_count_per_second"])
        # Do not duplicate the raw samples into summary.json.
        t.pop("load_progress_start", None)
        t.pop("load_progress_end", None)

    by_load = {}
    for t in trials:
        by_load.setdefault(t["kind"], []).append(t)

    aggregate = {}
    for kind, ts in by_load.items():
        vals = [v for t in ts for v in t["middle_16"]]
        means = [t["mean"] for t in ts]
        aggregate[kind] = {
            "trials": [t["id"] for t in ts],
            "pooled_middle_16": summarize_numbers(vals),
            "trial_means": means,
        }

    seqprobe = None
    txt = result.get("u_seq_probe", "")
    for line in txt.splitlines():
        if line.startswith("seq_probe_n="):
            seqprobe = {"n": int(line.split("=", 1)[1])}
        if line.startswith("seq_probe_elapsed_s=") and seqprobe is not None:
            seqprobe["elapsed_s"] = float(line.split("=", 1)[1])
    if seqprobe and seqprobe.get("elapsed_s"):
        seqprobe["lines_per_s"] = seqprobe["n"] / seqprobe["elapsed_s"]

    seq_runs = []
    seq_done = os.path.join(out, "control-out", "u2.done")
    try:
        with open(seq_done) as f:
            for line in f:
                a, b = line.split()
                elapsed = (int(b) - int(a)) / 1e9
                if elapsed > 0:
                    seq_runs.append({
                        "elapsed_s": elapsed,
                        "lines": 99999999,
                        "lines_per_s": 99999999 / elapsed,
                    })
    except (OSError, ValueError):
        pass

    summary = {
        "experiment": "s36 hidden-window update rate",
        "measurement": {
            "trial_seconds": 20,
            "discard_head_seconds": 2,
            "discard_tail_seconds": 2,
            "middle_seconds": 16,
            "sampling_interval_ms": 10,
            "change_definition": "sample where (surface_id, seed, width, height) differs from previous sample",
            "hidden_window": True,
        },
        "started_at": result.get("started_at"),
        "finished_at": result.get("finished_at"),
        "exit": result.get("exit"),
        "hidden_all_along": result.get("hidden_all_along"),
        "app_activation_policy": result.get("app_activation_policy"),
        "has_tkinter": result.get("u_has_tk"),
        "tk_skipped": result.get("u_tk_skipped"),
        "trials": trials,
        "by_load": aggregate,
        "seq_probe": seqprobe,
        "seq_completed_runs": seq_runs,
        "display_info_available": ["display-info-before.txt", "display-info-after.txt"],
        "tool_probe_file": "tool-probe.txt",
        "raw_samples_file": "seed-samples.jsonl",
        "warnings": warnings,
    }
    with open(os.path.join(out, "summary.json"), "w") as f:
        json.dump(summary, f, indent=2, sort_keys=True)
        f.write("\n")

    # A small tab-separated table is handy for reading and pasting.
    with open(os.path.join(out, "summary.tsv"), "w") as f:
        f.write("kind\ttrial\tmin\tmedian\tmean\tmax\tload_rate_per_s\n")
        for t in trials:
            rate = t.get("load_rate") or {}
            r = rate.get("window_rate_per_s")
            f.write("%s\t%s\t%s\t%s\t%s\t%s\t%s\n" % (
                t["kind"], t["id"], t["min"], t["median"], t["mean"], t["max"],
                "" if r is None else "%.3f" % r))

    print("wrote", os.path.join(out, "summary.json"))
    print("wrote", samples_path)
    if warnings:
        print("warnings:", "; ".join(warnings), file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
