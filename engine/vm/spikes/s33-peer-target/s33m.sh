#!/usr/bin/env bash
# S33-M: how much memory the host gives up, and whether everything still
# works, when a workspace, a closed verifier and then one and two peer
# targets (2 GiB each, with a display) run at the same time.
#
#   s33m.sh <out-dir>
#
# The workspace and the closed verifier come from the real suite itself:
# runtime_real.sh --long --only R118 (a workspace, then a verdict that runs
# the same check three times in the closed verifier, about three minutes).
# While the verifier runs, a first peer target starts (fills 1 GiB of its
# memory and holds), and 20 s later a second one. Every 2 s the script
# writes down the host's memory readings and, through libproc
# (guest/procmem.py; ps and top may not be allowed to run), the resident size
# and physical footprint of the processes involved. It only reads; it never
# signals a process it did not start. The verifier is noticed by the runner
# directory appearing in the suite's own temporary home (given with --tmp),
# or by its helper's command line.
#
# Writes <out>/{host.txt,samples.txt,phases.txt,suite.log,peer-1/,peer-2/,
# summary.txt}. Our own image is never written (the peers use clones).
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
OUT=${1:?out dir}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
rm -f "$OUT/samples.txt" "$OUT/phases.txt" "$OUT/summary.txt"

BIN=$(mktemp -d /tmp/s33m-bin-XXXXXX)
SUITE_TMP=$(mktemp -d /tmp/s33m-suite-XXXXXX)
W1=""; W2=""; SAMPLER=""
cleanup() {
  [ -n "$SAMPLER" ] && kill "$SAMPLER" 2>/dev/null || true
  for w in "$W1" "$W2"; do
    [ -n "$w" ] || continue
    rm -f "$w/disk.img" "$w/touched"
    rm -rf "$w/share"
    rmdir "$w" 2>/dev/null || true
  done
  rm -f "$BIN/s33n"; rm -rf "$BIN/.cache" "$BIN/.tmp"; rmdir "$BIN" 2>/dev/null || true
  rmdir "$SUITE_TMP" 2>/dev/null || true
}
trap cleanup EXIT
mkdir -p "$BIN/.cache" "$BIN/.tmp"
CLANG_MODULE_CACHE_PATH="$BIN/.cache" TMPDIR="$BIN/.tmp" \
  swiftc -O -target arm64-apple-macos14.0 -framework Virtualization -o "$BIN/s33n" "$DIR/s33n.swift"
codesign --force --sign - --entitlements "$ENT" "$BIN/s33n"

stamp() { perl -MTime::HiRes=time -e 'printf "%.1f\n", time'; }
phase() { echo "$(stamp) $*" >> "$OUT/phases.txt"; echo "s33m phase: $*"; }

{
  echo "memsize=$(sysctl -n hw.memsize) ncpu=$(sysctl -n hw.ncpu) macos=$(sw_vers -productVersion)"
  echo "swap: $(sysctl -n vm.swapusage)"
  memory_pressure 2>/dev/null | grep -i 'free percentage' || true
} > "$OUT/host.txt"

# Every 2 s: time, free percentage, swap, compressed pages, and the processes.
(
  while :; do
    t=$(stamp)
    free=$(memory_pressure 2>/dev/null | sed -n 's/.*free percentage: *\([0-9]*\)%.*/\1/p')
    swap=$(sysctl -n vm.swapusage | sed -n 's/.*used = *\([0-9.]*\)M.*/\1/p')
    comp=$(vm_stat | sed -n 's/^Pages occupied by compressor: *\([0-9]*\)\./\1/p')
    echo "T $t free=$free swap_mb=$swap compressor_pages=$comp"
    python3 "$DIR/guest/procmem.py" 2>&1 | cut -c1-400
    sleep 2
  done
) >> "$OUT/samples.txt" 2>/dev/null &
SAMPLER=$!

phase "suite started"
bash "$ROOT/tools/e2e/runtime_real.sh" --long --only R118 --tmp "$SUITE_TMP" > "$OUT/suite.log" 2>&1 &
SUITE=$!

# Wait for the closed verifier's helper.
seen=0
for _ in $(seq 1 600); do
  if [ -n "$(ls "$SUITE_TMP/home/runners" 2>/dev/null)" ]; then seen=1; break; fi
  if pgrep -fl sysemble-vm 2>/dev/null | grep -q -E -- '--mode[= ]runner'; then seen=1; break; fi
  kill -0 "$SUITE" 2>/dev/null || break
  sleep 1
done
if [ "$seen" -ne 1 ]; then
  phase "no closed verifier seen; the peers are not started"
  wait "$SUITE" || true
else
  phase "closed verifier running"
  sleep 10
  start_peer() { # n hold -> PW (work dir), PP (pid)
    local n=$1 hold=$2
    PW=$(mktemp -d /tmp/s33m-XXXXXX)
    mkdir -p "$PW/share" "$OUT/peer-$n"
    cp -c "$IMAGE/disk.img" "$PW/disk.img"
    "$BIN/s33n" --image-dir "$IMAGE" --work-dir "$PW" --out "$OUT/peer-$n" --hold "$hold" \
      --touch-mb 1024 --memory-mb 2048 --display 2> "$OUT/peer-$n/stderr.txt" &
    PP=$!
  }
  start_peer 1 150; W1=$PW; P1=$PP
  phase "peer 1 started (pid $P1)"
  for _ in $(seq 1 120); do [ -f "$W1/touched" ] && break; kill -0 "$P1" 2>/dev/null || break; sleep 1; done
  phase "peer 1 $([ -f "$W1/touched" ] && echo 'filled 1 GiB' || echo 'did not fill')"
  sleep 20
  start_peer 2 100; W2=$PW; P2=$PP
  phase "peer 2 started (pid $P2)"
  for _ in $(seq 1 120); do [ -f "$W2/touched" ] && break; kill -0 "$P2" 2>/dev/null || break; sleep 1; done
  phase "peer 2 $([ -f "$W2/touched" ] && echo 'filled 1 GiB' || echo 'did not fill')"
  wait "$P1" || true
  phase "peer 1 ended"
  wait "$P2" || true
  phase "peer 2 ended"
  wait "$SUITE" || true
fi
phase "suite ended"
sleep 4
kill "$SAMPLER" 2>/dev/null || true
SAMPLER=""

python3 - "$OUT" > "$OUT/summary.txt" <<'PY'
import json, os, re, sys
out = sys.argv[1]
host = open(os.path.join(out, "host.txt")).read()
mem = int(re.search(r"memsize=(\d+)", host).group(1))
phases = [l.split(" ", 1) for l in open(os.path.join(out, "phases.txt")).read().splitlines()]
samples, cur = [], None
for line in open(os.path.join(out, "samples.txt")):
    if line.startswith("T "):
        m = re.match(r"T ([\d.]+) free=(\d*) swap_mb=([\d.]*) compressor_pages=(\d*)", line)
        cur = {"t": float(m.group(1)), "free": int(m.group(2) or -1), "swap": float(m.group(3) or 0),
               "comp": int(m.group(4) or 0), "procs": []}
        samples.append(cur)
    elif line.startswith("P ") and cur is not None:
        parts = line[2:].split(None, 3)
        if len(parts) == 4:
            # pid, resident KiB, footprint KiB, command
            cur["procs"].append((int(parts[0]), int(parts[1]), int(parts[2]), parts[3].strip()))
    elif line.startswith("E ") and cur is not None:
        cur["unreadable"] = int(line[2:].strip() or 0)
def kind(cmd):
    if "Virtualization.VirtualMachine" in cmd: return "vm-process"
    if "s33n" in cmd: return "peer-helper"
    if "sysemble-vm" in cmd and re.search(r"--mode[= ]runner", cmd): return "verifier-helper"
    if "sysemble-vm" in cmd: return "workspace-helper"
    if "sysemble-testhost" in cmd: return "runtime"
    if "qemu-system" in cmd: return "qemu"
    return "other"
# Virtual machine processes already there in the first sample belong to
# something else on this machine; the rest are numbered in the order they
# appeared.
before = set(pid for pid, _, _, cmd in (samples[0]["procs"] if samples else []) if kind(cmd) == "vm-process")
order = {}
for s in samples:
    for pid, _, _, cmd in s["procs"]:
        if kind(cmd) == "vm-process" and pid not in before and pid not in order:
            order[pid] = len(order) + 1
def label(pid, cmd):
    k = kind(cmd)
    if k != "vm-process":
        return k
    return "vm-before-%d" % pid if pid in before else "vm-process-%d" % order[pid]
print("host memory %.1f GiB; %s" % (mem / 2**30, host.strip().replace("\n", "; ")))
print("phases:")
t0 = samples[0]["t"] if samples else 0
for t, what in phases:
    print("  %6.1f s  %s" % (float(t) - t0, what))
print("virtual machine processes in the order they appeared: %s; already there before: %s; unreadable processes per sample, max: %d"
      % (", ".join("pid %d = #%d" % kv for kv in order.items()) or "none", ", ".join(str(p) for p in sorted(before)) or "none",
         max((s.get("unreadable", 0) for s in samples), default=0)))
def window(a, b):
    return [s for s in samples if a <= s["t"] < b]
marks = [(float(t), w) for t, w in phases] + [(samples[-1]["t"] + 1 if samples else 0, "end")]
print("per phase (peak over the samples in it):")
for (ta, wa), (tb, _) in zip(marks, marks[1:]):
    ws = window(ta, tb)
    if not ws:
        continue
    peak, fpeak = {}, {}
    tot_peak = ftot_peak = 0
    for s in ws:
        tot = ftot = 0
        for pid, rss, fp, cmd in s["procs"]:
            l = label(pid, cmd)
            peak[l] = max(peak.get(l, 0), rss)
            fpeak[l] = max(fpeak.get(l, 0), fp)
            if not l.startswith("vm-before"):
                tot += rss
                ftot += fp
        tot_peak = max(tot_peak, tot)
        ftot_peak = max(ftot_peak, ftot)
    print("  [%s] samples %d; free %% min %d; swap MiB max %.0f; compressor pages max %d; "
          "ours: resident total max %.0f MiB, footprint total max %.0f MiB"
          % (wa, len(ws), min(s["free"] for s in ws), max(s["swap"] for s in ws), max(s["comp"] for s in ws),
             tot_peak / 1024, ftot_peak / 1024))
    print("    resident:  " + ", ".join("%s %.0f MiB" % (k, v / 1024) for k, v in sorted(peak.items())))
    print("    footprint: " + ", ".join("%s %.0f MiB" % (k, v / 1024) for k, v in sorted(fpeak.items())))
suite = open(os.path.join(out, "suite.log")).read()
for l in suite.splitlines():
    if re.match(r"(PASS|FAIL|SKIP) R118|SUMMARY", l):
        print("suite: " + l[:300])
for n in (1, 2):
    try:
        r = json.load(open(os.path.join(out, "peer-%d" % n, "result.json")))
        print("peer %d: exit %s; shell prompt %.1f s; filled at %.1f s; free at the end: %s" % (
            n, r.get("exit"), r.get("shell_prompt_s", -1), r.get("touched_s", -1),
            " ".join((r.get("free_at_end") or "").split())[:200]))
    except (OSError, ValueError):
        print("peer %d: no result.json" % n)
PY
cat "$OUT/summary.txt"
