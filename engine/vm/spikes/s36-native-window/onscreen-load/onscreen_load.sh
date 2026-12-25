#!/bin/bash
# onscreen_load.sh <log dir of the running "s36.sh show desktop" instance> [seq]
#
# Drives steady guest loads over ssh while the show window is on screen, so
# that the per-second surface change counts the show program already writes
# to surface.jsonl can be compared with the hidden-window measurement.
# Phases (times written to <log dir>/onscreen-phases.jsonl):
#   idle 8 s, small 20 s, xlib 20 s, xlib-free 100 s (same load keeps running;
#   the window may be hidden and shown by hand during this phase).
# With a second argument "seq": idle 8 s, seq flood 20 s, small 10 s.
set -u
LOG=${1:?log dir}
HERE=$(cd "$(dirname "$0")" && pwd)
mapfile_work=$(find /tmp/ -maxdepth 1 -type d -name 's36-show-*' ! -name 's36-show-log-*' 2>/dev/null)
count=$(printf '%s\n' "$mapfile_work" | grep -c . || true)
if [ "$count" != 1 ]; then
  echo "onscreen_load: expected exactly one /tmp/s36-show-* work dir, found $count"; exit 2
fi
WORK=$mapfile_work
IP=$(tr -d '[:space:]' < "$WORK/control/ip.txt")
[ -n "$IP" ] || { echo "onscreen_load: no guest address"; exit 2; }

g() {
  ssh -i "$WORK/control/id" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o LogLevel=ERROR -o ConnectTimeout=5 -o BatchMode=yes "dev@$IP" "$@"
}
now_ms() { python3 -c 'import time; print(int(time.time() * 1000))'; }
phase() { printf '{"phase":"%s","edge":"%s","unix_ms":%s}\n' "$1" "$2" "$(now_ms)" >> "$LOG/onscreen-phases.jsonl"; }
host_state() {
  {
    echo "== $(date -u +%FT%TZ) $1"
    ioreg -n Root -d1 | grep -E 'CGSSessionScreenIsLocked|kCGSSessionOnConsoleKey' || echo "(no screen-lock key present)"
    pmset -g assertions 2>/dev/null | grep -E 'PreventUserIdleDisplaySleep|UserIsActive' | head -4
    pmset -g powerstate IODisplayWrangler 2>/dev/null | tail -2
  } >> "$LOG/onscreen-host-state.txt" 2>&1
}

cp "$HERE/u3.py" "$HERE/u5x.py" "$HERE/u_trace.sh" "$WORK/control/"
chmod 644 "$WORK/control/u3.py" "$WORK/control/u5x.py" "$WORK/control/u_trace.sh"
: > "$LOG/onscreen-phases.jsonl"
: > "$LOG/onscreen-host-state.txt"
echo "guest: $(g 'uname -r; cat /sys/class/tty/tty0/active')" | tr '\n' ' '; echo

host_state before
phase idle start; sleep 8; phase idle end

if [ "${2:-}" = seq ]; then
  # Flood variant: the terminal prints numbers as fast as it can for 20 s,
  # then the steady one-line load for 10 s in the same window as a reference.
  g "DISPLAY=:0 nohup xfce4-terminal --disable-server --command='sh -c \"while true; do seq 1 99999999; done\"' >/tmp/onscreen-term.log 2>&1 </dev/null & echo seq-started"
  sleep 3
  g "bash /run/sysemble/u_trace.sh start"
  phase seq start; sleep 20; phase seq end
  g "bash /run/sysemble/u_trace.sh stop onscreen-seq"
  g "pkill -x seq; pkill -f '[w]hile true; do seq'; true"
  sleep 2
  g "DISPLAY=:0 nohup xfce4-terminal --disable-server --command='python3 /run/sysemble/u3.py' >/tmp/onscreen-term2.log 2>&1 </dev/null & echo small-started"
  sleep 3
  phase small start; sleep 10; phase small end
  g "pkill -f '[u]3[.]py'; true"
  host_state after
  cp "$WORK/control/out/trace-onscreen-seq.txt" "$LOG/" 2>/dev/null
  ls -la "$LOG"
  echo "onscreen_load: done (seq)"
  exit 0
fi

g "DISPLAY=:0 nohup xfce4-terminal --disable-server --command='python3 /run/sysemble/u3.py' >/tmp/onscreen-term.log 2>&1 </dev/null & echo small-started"
sleep 3
g "bash /run/sysemble/u_trace.sh start"
phase small start; sleep 20; phase small end
g "bash /run/sysemble/u_trace.sh stop onscreen-small"
g "cat /run/sysemble/out/u3.progress.json; pkill -f '[u]3[.]py'; true"
sleep 2

g "DISPLAY=:0 nohup python3 /run/sysemble/u5x.py >/tmp/onscreen-u5x.out 2>/tmp/onscreen-u5x.err </dev/null & echo xlib-started"
sleep 3
g "bash /run/sysemble/u_trace.sh start"
phase xlib start; sleep 20; phase xlib end
g "bash /run/sysemble/u_trace.sh stop onscreen-xlib"
host_state middle
phase xlib-free start; sleep 100; phase xlib-free end
g "cat /run/sysemble/out/u5.progress.json; cat /tmp/onscreen-u5x.err; pkill -f '[u]5x[.]py'; true"
host_state after

cp "$WORK/control/out/trace-onscreen-small.txt" "$WORK/control/out/trace-onscreen-xlib.txt" "$LOG/" 2>/dev/null
ls -la "$LOG"
echo "onscreen_load: done"
