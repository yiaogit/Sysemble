#!/usr/bin/env python3
"""What s30.swift measured: result.json -> a few readable lines."""
import json, re, sys


def clean(text):
    text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", str(text))
    return [l.strip() for l in re.split(r"[\r\n]+", text) if l.strip()]


def cpu_seconds(t):
    """ps time 'M:SS.cc' or 'H:MM:SS' -> seconds."""
    parts = [float(p) for p in t.split(":")]
    s = 0.0
    for p in parts:
        s = s * 60 + p
    return s


def vm_use(before, after, seconds):
    """Per VM process: resident MiB and processor share over the interval."""
    def table(rows):
        out = {}
        for row in rows:
            f = row.split()
            if len(f) >= 3 and f[0].isdigit():
                out[f[0]] = (int(f[1]), cpu_seconds(f[2]))
        return out
    b, a = table(before), table(after)
    if not a:
        return "no VM process seen (%r)" % (after[:1],)
    return "; ".join(
        "pid %s rss %.0f MiB cpu %s" % (
            pid, rss / 1024,
            "%.1f%%" % ((cpu - b[pid][1]) / seconds * 100) if pid in b else "n/a")
        for pid, (rss, cpu) in a.items())


def main(path):
    r = json.load(open(path))
    print("mode", r.get("mode"), "variant", r.get("variant"), "exit", r.get("exit"),
          "%sx%s" % (r.get("width"), r.get("height")), "memory_mib", r.get("memory_mib"),
          "hidden_all_along", r.get("hidden_all_along"), "total_s %.1f" % r.get("total_s", -1))
    if r.get("mode") == "install":
        for key in ("setup", "net", "share", "install", "seal"):
            lines = clean(r.get(key, "missing"))
            keep = [l for l in lines if re.search(
                r"_rc=[0-9]|newly installed|Need to get|After this operation|_s=|setup done|TIMEOUT|missing", l)
                and "$?" not in l]
            print("%s: %s" % (key, " | ".join(keep) if keep else "(nothing matched) " + " / ".join(lines[-3:])))
        print("install_total_s", r.get("install_total_s"))
    else:
        for key in ("first_report_s", "xorg_after_s", "terminal_after_s"):
            print(key, r.get(key))
        print("report_at_desktop", r.get("report_at_desktop"))
        print("workload", r.get("workload"))
        for label in ("idle", "scrolling"):
            w = r.get("watch_" + label)
            if not w:
                continue
            rep = w.get("report", {})
            print("%s: %.0f s, picture changes %.1f/s, copy a frame %.2f ms median %.2f ms p95 (%d copies), "
                  "this process %.1f%% cpu, surface %s" % (
                      label, w["seconds"], w["changes_per_s"], w["grab_ms_median"], w["grab_ms_p95"],
                      w["grabs"], w["cpu_percent_this_process"], w["surface"]))
            print("%s: guest used %s MiB, available %s MiB; host: %s" % (
                label,
                int(rep.get("used_kb", 0)) // 1024, int(rep.get("avail_kb", 0)) // 1024,
                vm_use(w.get("vm_processes_before", []), w.get("vm_processes_after", []), w["seconds"])))
        for key in ("keyboard_ok", "pointer_center", "pointer_200_300"):
            if key in r:
                print(key, r[key])
    samples = r.get("window_samples")
    if samples:
        rates = [round(x["changes_per_s"], 1) for x in samples]
        print("window: picture changes per second, one number per 5 s:", rates)
        print("window: highest %.1f/s" % max(rates))
        lastone = samples[-1]
        rep = lastone.get("report", {})
        rows = [x.split() for x in lastone.get("vm_processes", [])]
        print("window: at the end guest used %s MiB; host VM processes (pid, rss MiB): %s" % (
            int(rep.get("used_kb", 0)) // 1024,
            [(x[0], int(x[1]) // 1024) for x in rows if len(x) >= 2 and x[0].isdigit()] or lastone.get("vm_processes")))
    for n in r.get("notes", []):
        print("NOTE", n)


if __name__ == "__main__":
    main(sys.argv[1])
