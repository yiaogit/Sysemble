#!/usr/bin/env python3
"""Score OCR runs. Standard library only; no network, no UI."""
import json, os, re, sys, statistics
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[3]
RESULTS = ROOT / "results"
RAW = RESULTS / "raw"

def read_tsv(path):
    rows = []
    for line in Path(path).read_text().splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        parts = [p.strip() for p in line.split('|')]
        if parts:
            rows.append(parts)
    return rows

def manifest():
    out = []
    for row in read_tsv(ROOT / "frames.tsv"):
        if len(row) < 4:
            continue
        category, image, truth, note = row[:4]
        out.append({"category": category, "image": image, "truth": truth,
                    "note": note, "id": Path(image).stem})
    return out

def phrases():
    out = {}
    for row in read_tsv(ROOT / "phrases.tsv"):
        if len(row) < 3:
            continue
        cls, kind, text = row[:3]
        out.setdefault(cls, []).append((kind, text))
    return out

def conds():
    out = []
    for line in (RESULTS / "conditions.txt").read_text().splitlines():
        if not line.strip():
            continue
        level, scale, smooth, invert, lang, name = line.split('|')
        out.append({"name": name, "level": level, "scale": int(scale),
                    "smooth": int(smooth), "invert": int(invert), "lang": int(lang)})
    return out

def load_doc(image_id, cond, run=1):
    path = RAW / f"{image_id}__{cond}__{run}.json"
    if not path.exists():
        return None
    return json.loads(path.read_text())

def truth_lines(item):
    if not item["truth"]:
        return []
    truth_path = Path(item["truth"])
    if not truth_path.is_absolute():
        truth_path = REPO / truth_path
    lines = truth_path.read_text().splitlines()
    if lines and lines[0].startswith('# '):
        lines = lines[1:]
    return [line.rstrip('\r') for line in lines]

def ocr_lines(doc, item):
    lines = [l["text"].rstrip('\r') for l in doc.get("lines", [])]
    cursor_removed = False
    if item["id"] == "mixed-2" and lines and lines[-1].endswith('_'):
        lines[-1] = lines[-1][:-1]
        cursor_removed = True
    return lines, cursor_removed

def collapse(s):
    return re.sub(r'[ \t]+', ' ', s)

def text_of(lines, kind):
    if kind == 'raw':
        return '\n'.join(lines)
    return '\n'.join(collapse(x) for x in lines)

def lev(a, b):
    if len(a) < len(b):
        a, b = b, a
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1,
                           prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]

def cer(truth, rec):
    if len(truth) == 0:
        return None
    return lev(truth, rec) / len(truth)

def norm_line(s):
    return collapse(s)

def phrase_hit(phrase, lines, insensitive=False):
    p = norm_line(phrase)
    for line in lines:
        n = norm_line(line)
        if insensitive:
            if p.lower() in n.lower():
                return True
        elif p in n:
            return True
    return False

def median(vals):
    vals = [v for v in vals if v is not None]
    return statistics.median(vals) if vals else None

def analyze():
    items = manifest()
    ph = phrases()
    condition_list = conds()
    timings = {}
    warmups = {}
    for line in (RESULTS / "timings.tsv").read_text().splitlines():
        if not line.strip():
            continue
        image_id, cond, run, ms = line.split('\t')
        timings.setdefault((image_id, cond), []).append(int(ms))
    for line in (RESULTS / "warmups.tsv").read_text().splitlines():
        if not line.strip():
            continue
        image_id, cond, ms = line.split('\t')
        warmups[(image_id, cond)] = int(ms)

    docs = {}
    stability = {}
    for item in items:
        for c in condition_list:
            ds = [load_doc(item["id"], c["name"], n) for n in range(1, 6)]
            if any(d is None for d in ds):
                continue
            docs[(item["id"], c["name"])] = ds[0]
            sigs = []
            for d in ds:
                sigs.append(json.dumps(d.get("lines", []), sort_keys=True))
            stability[(item["id"], c["name"])] = len(set(sigs)) == 1

    # per image/condition metrics
    metrics = {}
    for item in items:
        tl = truth_lines(item)
        for c in condition_list:
            key = (item["id"], c["name"])
            doc = docs.get(key)
            if not doc:
                continue
            ol, cursor = ocr_lines(doc, item)
            m = {"cursor_removed": cursor, "truth_lines": tl, "ocr_lines": ol,
                 "width": doc.get("width"), "height": doc.get("height"),
                 "stability": stability.get(key), "timing_ms": median(timings.get(key, [])),
                 "warmup_ms": warmups.get(key)}
            if tl:
                m["cer_spaces"] = cer(text_of(tl, 'raw'), text_of(ol, 'raw'))
                m["cer_collapsed"] = cer(text_of(tl, 'collapse'), text_of(ol, 'collapse'))
                m["line_mismatches"] = []
                for i in range(max(len(tl), len(ol))):
                    t = tl[i] if i < len(tl) else None
                    o = ol[i] if i < len(ol) else None
                    if t != o:
                        m["line_mismatches"].append({"line": i + 1, "truth": t, "ocr": o})
                # position metric for 720x400 25x80 frames
                if m["width"] == 720 and m["height"] == 400:
                    rows = []
                    for l in doc.get("lines", []):
                        cy = l["y"] + l["height"] / 2.0
                        row = int(cy / (m["height"] / 25.0)) + 1
                        rows.append(max(1, min(25, row)))
                    ok = sum(1 for i in range(1, len(tl) + 1) if i in rows)
                    m["position_rows"] = {"correct": ok, "total": len(tl), "accuracy": ok / len(tl) if tl else None, "rows": rows}
                else:
                    m["position_rows"] = None
            metrics[key] = m

    def images_for(cat):
        return [i for i in items if i["category"] == cat and i["truth"]]

    condition_rows = {}
    for cat in ("login", "terminal"):
        rows = []
        imgs = images_for(cat)
        for c in condition_list:
            cers, cers_spaces, hits, app, fp, fp_ci, hits_ci, app_ci, times, warm, stables = [], [], 0, 0, 0, 0, 0, 0, [], [], []
            for item in imgs:
                m = metrics.get((item["id"], c["name"]))
                if not m:
                    continue
                cers.append(m["cer_collapsed"])
                cers_spaces.append(m["cer_spaces"])
                times.append(m["timing_ms"])
                warm.append(m["warmup_ms"])
                stables.append(m["stability"])
                for kind, text in ph.get(cat, []):
                    if kind == 'pos':
                        if phrase_hit(text, m["truth_lines"], False):
                            app += 1
                            hits += 1 if phrase_hit(text, m["ocr_lines"], False) else 0
                            if phrase_hit(text, m["truth_lines"], True):
                                app_ci += 1
                                hits_ci += 1 if phrase_hit(text, m["ocr_lines"], True) else 0
                    else:
                        if phrase_hit(text, m["ocr_lines"], False):
                            fp += 1
                        if phrase_hit(text, m["ocr_lines"], True):
                            fp_ci += 1
            rows.append({"condition": c["name"], "level": c["level"], "scale": c["scale"],
                         "smooth": c["smooth"], "invert": c["invert"], "lang": c["lang"],
                         "n_images": len(cers),
                         "cer_mean": (sum(cers) / len(cers)) if cers else None,
                         "cer_median": median(cers),
                         "cer_spaces_mean": (sum(cers_spaces) / len(cers_spaces)) if cers_spaces else None,
                         "cer_spaces_median": median(cers_spaces),
                         "phrase_hits": hits,
                         "phrase_applicable": app,
                         "phrase_rate": (hits / app) if app else None,
                         "phrase_hits_ci": hits_ci, "phrase_applicable_ci": app_ci,
                         "phrase_rate_ci": (hits_ci / app_ci) if app_ci else None,
                         "false_positive": fp, "false_positive_ci": fp_ci,
                         "time_median_ms": median(times),
                         "cold_median_ms": median(warm),
                         "all_stable": all(stables) if stables else None})
        condition_rows[cat] = rows

    def choose(cat):
        # Only the un-upscaled accurate conditions are practical for the
        # "single screenshot" path; pick terminal by CER and login by phrase hit.
        rows = [r for r in condition_rows.get(cat, [])
                if r["n_images"] and r["level"] == "accurate" and r["scale"] == 1]
        if cat == "terminal":
            rows.sort(key=lambda r: (r["false_positive"],
                                     r["cer_mean"] if r["cer_mean"] is not None else 9,
                                     -(r["phrase_rate"] or 0),
                                     r["time_median_ms"] or 99999))
        else:
            rows.sort(key=lambda r: (r["false_positive"], -(r["phrase_rate"] or 0),
                                     r["cer_mean"] if r["cer_mean"] is not None else 9,
                                     r["time_median_ms"] or 99999))
        return rows[0]["condition"] if rows else None
    recommended = {cat: choose(cat) for cat in ("login", "terminal")}

    # per-image details at recommended condition
    image_details = []
    for item in items:
        if not item["truth"]:
            continue
        cat = item["category"]
        cond = recommended.get(cat)
        m = metrics.get((item["id"], cond)) if cond else None
        if not m:
            continue
        image_details.append({"id": item["id"], "category": cat, "condition": cond,
                              "truth": m["truth_lines"], "ocr": m["ocr_lines"],
                              "mismatches": m["line_mismatches"],
                              "cursor_removed": m["cursor_removed"],
                              "position_rows": m["position_rows"],
                              "stability": m["stability"],
                              "cer_spaces": m.get("cer_spaces"),
                              "cer_collapsed": m.get("cer_collapsed"),
                              "timing_ms": m["timing_ms"],
                              "warmup_ms": m["warmup_ms"],
                              "width": m["width"], "height": m["height"]})

    other_details = []
    for item in items:
        if item["truth"]:
            continue
        cond = "accurate-s1-orig-lang0"
        m = metrics.get((item["id"], cond))
        if m:
            other_details.append({"id": item["id"], "category": item["category"],
                                  "condition": cond, "timing_ms": m["timing_ms"],
                                  "warmup_ms": m["warmup_ms"], "stability": m["stability"],
                                  "ocr": m["ocr_lines"]})
    summary = {"items": items, "conditions": condition_list,
               "condition_rows": condition_rows, "recommended": recommended,
               "image_details": image_details, "other_details": other_details,
               "stability": {f"{k[0]}__{k[1]}": v for k, v in stability.items()},
               "timings": {f"{k[0]}__{k[1]}": median(v) for k, v in timings.items()},
               "warmups": {f"{k[0]}__{k[1]}": v for k, v in warmups.items()}}
    (RESULTS / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True))
    write_markdown(summary)
    return 0

def fmt(x, digits=3):
    if x is None:
        return "n/a"
    if isinstance(x, float):
        return f"{x:.{digits}f}"
    return str(x)

def write_markdown(s):
    lines = []
    lines.append("# S8 OCR results\n")
    lines.append("Generated by `run_all.sh` / `score.py`. Times are the CLI's internal elapsed_ms; per condition/image one warm-up run was discarded, then 5 timed runs.\n")
    lines.append("Condition names: level-scale-invert-lang. `s2n` = nearest-neighbour 2x, `s2s` = smooth 2x; `lang0/1` = language correction off/on.\n")
    lines.append("\n## Class / condition table\n")
    for cat in ("login", "terminal"):
        lines.append(f"\n### {cat}\n")
        lines.append("| condition | images | CER mean spaces | CER mean collapsed | phrase hit (case) | phrase hit (ci) | false positives (case/ci) | time median ms | cold median ms | stable |")
        lines.append("|---|---|---|---|---|---|---|---|---|---|")
        for r in s["condition_rows"].get(cat, []):
            lines.append(f"| {r['condition']} | {r['n_images']} | {fmt(r['cer_spaces_mean'])} | {fmt(r['cer_mean'])} | {r['phrase_hits']}/{r['phrase_applicable']} ({fmt(r['phrase_rate'],3)}) | {r['phrase_hits_ci']}/{r['phrase_applicable_ci']} | {r['false_positive']}/{r['false_positive_ci']} | {fmt(r['time_median_ms'],0)} | {fmt(r['cold_median_ms'],0)} | {r['all_stable']} |")
    lines.append("\n## Recommended condition\n")
    for cat, cond in s["recommended"].items():
        lines.append(f"- **{cat}**: `{cond}`")
    lines.append("\n## Per-image details at recommended condition\n")
    for d in s["image_details"]:
        lines.append(f"\n### {d['id']} ({d['category']}, `{d['condition']}`)\n")
        lines.append(f"- image {d['width']}x{d['height']}; timing median {d['timing_ms']} ms; cold {d['warmup_ms']} ms; stable={d['stability']}; cursor_removed={d['cursor_removed']}")
        if d.get("position_rows"):
            p = d["position_rows"]
            lines.append(f"- row positions: {p['correct']}/{p['total']} correct ({fmt(p['accuracy'],3)}); inferred rows {p['rows']}")
        else:
            lines.append("- row positions: not scored (only 720x400 / 25-row frames are scored)")
        if not d["mismatches"]:
            lines.append("- line mismatches: none")
        else:
            lines.append("- line mismatches (truth vs OCR):")
            for m in d["mismatches"]:
                lines.append(f"  - line {m['line']}: truth={m['truth']!r} ocr={m['ocr']!r}")
    lines.append("\n## Images without truth (stability/timing only)\n")
    for d in s.get("other_details", []):
        lines.append(f"- {d['id']} ({d['category']}): condition {d['condition']}; time median {d['timing_ms']} ms, cold {d['warmup_ms']} ms, stable={d['stability']}; OCR lines: {d['ocr']!r}")
    lines.append("\n## Raw data\n")
    lines.append("All per-run JSON is under `results/raw/`; timings in `results/timings.tsv`; warm-ups in `results/warmups.tsv`; full machine-readable summary in `results/summary.json`.\n")
    (RESULTS / "results.md").write_text("\n".join(lines) + "\n")

if __name__ == "__main__":
    raise SystemExit(analyze())
