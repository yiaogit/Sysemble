#!/usr/bin/env bash
# S35: does `target down --keep` cut a peer target's power faithfully, and
# what do the pieces of a verdict's overhead cost?
#
# This is a validation script, not part of the runtime.  It runs the real
# code paths the MP segment of runtime_real.sh uses: a temporary
# SYSEMBLE_HOME, the runtime and test host built from source, the cached
# arm64 cloud image, the SSH copy mp_prepare_ssh makes, and a peer target
# defined with `network: ssh` and `access.ssh`.
#
#   S35-1  twenty power cuts.  After each one the last SEQ-SYNCED reported
#          by the serial port is compared with the last complete line the
#          boot service finds in the count file.  Every round must have
#          r <= n <= r + 10.
#   S35-2  three `target up --file` runs, three `target down` runs, and
#          three fallback block copies of a sparse 2 GiB and 6 GiB image.
#
# Usage: bash tools/e2e/s35_peer_power_cut.sh [--out DIR] [--rounds N]
#
# The default output directory is docs/experiments/<UTC date>-s35.  The
# script never uses the installed CLI, the desktop app or the real
# SYSEMBLE_HOME, installs nothing on the host and uses no sudo there.
#
# Text files written under --out: rounds.tsv, boot logs, helper logs,
# S35-2 measurements, the runtime log and the operation log.

set -u
set -o pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
S35_OUT="$ROOT/docs/experiments/$(date -u +%F)-s35"
ROUNDS=${S35_ROUNDS:-20}
KEEP_TMP=0

s35_usage() {
  cat <<'EOF'
Usage: bash tools/e2e/s35_peer_power_cut.sh [--out DIR] [--rounds N] [--keep-tmp]

  --out DIR     where the text record of this run goes
                (default: docs/experiments/<UTC date>-s35)
  --rounds N    number of power-cut rounds (default and S35-1: 20)
  --keep-tmp    keep the temporary SYSEMBLE_HOME and images; they are removed at the end

The script builds target/debug/sysemble and target/debug/sysemble-testhost
from source, uses a fresh temporary SYSEMBLE_HOME and stops the runtime on
exit.  It does not touch the installed program, the app, or the real home.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out)
      [ "$#" -ge 2 ] || { echo "--out needs a directory" >&2; exit 2; }
      S35_OUT=$2; shift 2 ;;
    --rounds)
      [ "$#" -ge 2 ] || { echo "--rounds needs a number" >&2; exit 2; }
      ROUNDS=$2; shift 2 ;;
    --keep-tmp) KEEP_TMP=1; shift ;;
    -h|--help) s35_usage; exit 0 ;;
    *) echo "unknown option: $1 (try --help)" >&2; exit 2 ;;
  esac
done

case "$ROUNDS" in ''|*[!0-9]*) echo "--rounds must be a positive number" >&2; exit 2 ;; esac
[ "$ROUNDS" -ge 1 ] || { echo "--rounds must be at least 1" >&2; exit 2; }

export CARGO_HOME="$ROOT/../.tools/cargo"
export RUSTUP_HOME="$ROOT/../.tools/rustup"
export PATH="$CARGO_HOME/bin:$PATH"

s35_die() { printf 'S35 ERROR: %s\n' "$*" >&2; exit 1; }

if [ -e "$S35_OUT" ] && [ -n "$(ls -A "$S35_OUT" 2>/dev/null)" ]; then
  s35_die "the output directory is not empty: $S35_OUT (a new run must not overwrite an old record)"
fi
mkdir -p "$S35_OUT" || s35_die "cannot create $S35_OUT"
: >"$S35_OUT/run.log"

say() {
  printf 'S35 %s %s\n' "$(date -u +%H:%M:%S)" "$*" | tee -a "$S35_OUT/run.log"
}

[ "$(uname -s)" = "Darwin" ] || s35_die "this validation needs macOS"
[ "$(uname -m)" = "arm64" ] || s35_die "this validation needs an arm64 host"
command -v jq >/dev/null 2>&1 || s35_die "jq is required"
command -v python3 >/dev/null 2>&1 || s35_die "python3 is required"

IMAGE_DIR="$ROOT/engine/vm/image/build"
IMAGE_REF=$(jq -r '.ref // empty' "$IMAGE_DIR/sysemble-vm.json" 2>/dev/null || true)
[ -n "$IMAGE_REF" ] || s35_die "no ref in $IMAGE_DIR/sysemble-vm.json"
VERSION=${IMAGE_REF#*:}
CLI="$ROOT/target/debug/sysemble"
HOST="$ROOT/target/debug/sysemble-testhost"
HELPER="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
GUEST_TOOL="$ROOT/target/guest/aarch64/sysemble-guest"

[ -x "$HELPER" ] || s35_die "helper not built: $HELPER"
[ -f "$IMAGE_DIR/sysemble-vm.json" ] || s35_die "image manifest not found: $IMAGE_DIR/sysemble-vm.json"

if pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1; then
  s35_die "a peer target helper is already running; this script runs alone"
fi

say "building sysemble-cli and sysemble-testhost from source"
( cd "$ROOT" && "$CARGO_HOME/bin/cargo" build -q -p sysemble-cli -p sysemble-testhost ) \
  || s35_die "the source build failed"
[ -x "$CLI" ] && [ -x "$HOST" ] || s35_die "the source build left no CLI or test host"

TMP=$(mktemp -d /tmp/sysemble-s35.XXXXXX) || s35_die "cannot create a temporary directory"
HOST_LOG="$TMP/host.log"
mkdir -p "$TMP/home" "$TMP/image-root" "$TMP/repo" "$TMP/evidence"
ln -s "$IMAGE_DIR" "$TMP/image-root/$VERSION" || s35_die "cannot link the image directory"
printf 'hello from the temporary repo\n' >"$TMP/repo/hello.txt"

export SYSEMBLE_HOME="$TMP/home"
export SYSEMBLE_NO_AUTOSTART=1
export SYSEMBLE_SESSION="s35"
export SYSEMBLE_LANG="zh"
export SYSEMBLE_TEST_HELPER="$HELPER"
export SYSEMBLE_TEST_IMAGE_ROOT="$TMP/image-root"
export SYSEMBLE_TEST_DEFAULT_IMAGE="$IMAGE_REF"
export SYSEMBLE_TEST_BASELINES="$ROOT/apps/desktop/baselines"
export SYSEMBLE_GUEST_TOOL="$GUEST_TOOL"
export SYSEMBLE_VM_HELPER="$HELPER"
export SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR"
mkdir -p "$SYSEMBLE_HOME/images"
ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" || true
SOCKET="$SYSEMBLE_HOME/run/api.sock"

# The helper functions of runtime_real.sh and the MP segment are reused as
# they are.  runtime_real.sh cannot be sourced directly (its top level runs
# the whole suite), so take out its top-level function definitions by brace
# depth and source those; mp_segment.sh is a pure library.
. "$ROOT/tools/e2e/lib/host.sh"
. "$ROOT/tools/e2e/lib/timeout_guard.sh"
python3 - "$ROOT/tools/e2e/runtime_real.sh" "$TMP/runtime-functions.sh" <<'PY'
import re
import sys

source, target = sys.argv[1], sys.argv[2]
lines = open(source, encoding="utf-8").read().splitlines(keepends=True)
out = []
i = 0
count = 0
while i < len(lines):
    if re.match(r"^[A-Za-z_][A-Za-z0-9_]*\(\)\s*\{", lines[i]):
        depth = 0
        while i < len(lines):
            line = lines[i]
            out.append(line)
            i += 1
            depth += line.count("{") - line.count("}")
            if depth <= 0:
                break
        count += 1
    else:
        i += 1
if count < 90:
    raise SystemExit("only %d functions taken from runtime_real.sh" % count)
open(target, "w", encoding="utf-8").write("".join(out))
PY
bash -n "$TMP/runtime-functions.sh" || s35_die "the reused runtime helpers do not parse"
. "$TMP/runtime-functions.sh"
. "$ROOT/tools/e2e/lib/mp_segment.sh"
type host_start >/dev/null 2>&1 || s35_die "host_start was not reused"
type run_cli_timeout >/dev/null 2>&1 || s35_die "run_cli_timeout was not reused"
type mp_material >/dev/null 2>&1 || s35_die "mp_material was not reused"

HOST_PID=""
CLI_SEQ=0
PASS=0
FAIL=0
SKIP=0
FAILED_IDS=""
SOCKET="$SYSEMBLE_HOME/run/api.sock"
ONLY_SET=0
ONLY=""
M2_ONLY=0
M3_ONLY=0
M4_ONLY=0
NO_M2=0
NO_M3=0
NO_M4=0
LONG=0
PROJECT=0
KEEP=0

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  if [ -n "${HOST_PID:-}" ] && kill -0 "$HOST_PID" 2>/dev/null; then
    host_stop
  fi
  if [ "$KEEP_TMP" -eq 1 ]; then
    printf 'S35 kept temporary tree: %s\n' "$TMP" >&2
  elif [ -n "${TMP:-}" ] && [ -d "$TMP" ]; then
    rm -rf "$TMP"
  fi
  exit "$rc"
}
trap cleanup EXIT INT TERM

# What this run was: host, versions, image and the helper's digest.
{
  printf 'started_utc=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  printf 'rounds=%s\n' "$ROUNDS"
  sw_vers
  uname -a
  printf 'ncpu=%s\n' "$(sysctl -n hw.ncpu)"
  printf 'memory_bytes=%s\n' "$(sysctl -n hw.memsize)"
  printf 'cli_sha256=%s\n' "$(shasum -a 256 "$CLI" | awk '{print $1}')"
  printf 'testhost_sha256=%s\n' "$(shasum -a 256 "$HOST" | awk '{print $1}')"
  printf 'helper_sha256=%s\n' "$(shasum -a 256 "$HELPER" | awk '{print $1}')"
  printf 'seq_writer_sha256=%s\n' "$(shasum -a 256 "$ROOT/tools/e2e/fixtures/seq-writer.sh" | awk '{print $1}')"
  printf 'image_manifest=%s\n' "$(jq -c . "$IMAGE_DIR/sysemble-vm.json")"
} >"$S35_OUT/environment.txt"

# ---------------------------------------------------------------------------
# Setup: workspace, cached image, SSH copy, boot service
# ---------------------------------------------------------------------------

say "starting the temporary runtime and its workspace"
mp_begin || s35_die "the MP workspace did not start"
say "workspace $MP_ENV is ready; taking the cached image"
mp_material || s35_die "the arm64 image: ${MP_WHY:-unknown}"
mp_prepare_ssh || s35_die "the SSH copy: ${MP_SSH_WHY:-unknown}"
mp_definitions

{ cat "$MP_REPO/mp/peer-ssh.yaml"; printf 'network: ssh\n'; } >"$MP_REPO/mp/s35-peer.yaml"
cp "$MP_REPO/mp/s35-peer.yaml" "$S35_OUT/definition.yaml"
cp "$ROOT/tools/e2e/fixtures/seq-writer.sh" "$MP_REPO/mp/seq-writer.sh"

cat >"$MP_REPO/mp/s35-boot.sh" <<'BOOT'
#!/bin/sh
# S35 boot service: report the last complete count line, then run the writer.
set -u

count=/var/lib/s35/count
console=/dev/hvc0
n=0

if [ -f "$count" ] && [ -s "$count" ]; then
    # Only a line that ends in a newline is a whole line.  If the last byte
    # is not one, leave the partial last line out.
    if [ "$(tail -c 1 "$count" | od -An -tu1 | tr -d ' \n')" = 10 ]; then
        last=$(tail -n 1 "$count")
    else
        last=$(head -n -1 "$count" | tail -n 1)
    fi
    case "$last" in
        ''|*[!0-9]*) n=0 ;;
        *) n=$last ;;
    esac
    tail -n 8 "$count" > /run/s35-count-tail.txt 2>/dev/null || true
fi

printf 'SEQ-LAST %s\n' "$n" > "$console"
exec /opt/s35/seq-writer.sh "$count" "$console"
BOOT

cat >"$MP_REPO/mp/s35-peer-seq.service" <<'UNIT'
[Unit]
Description=S35 peer power-cut sequence writer
ConditionPathExists=/opt/s35/seq-writer.sh
After=local-fs.target dev-hvc0.device

[Service]
Type=simple
ExecStart=/bin/sh /opt/s35/s35-boot.sh
Restart=no
KillMode=process

[Install]
WantedBy=multi-user.target
UNIT

cp "$MP_REPO/mp/s35-boot.sh" "$S35_OUT/s35-boot.sh.txt"
cp "$MP_REPO/mp/s35-peer-seq.service" "$S35_OUT/s35-peer-seq.service.txt"

say "booting the SSH copy for the first time (booting with --file)"
run_cli_timeout 150 target up "$MP_ENV" --name ps --file mp/s35-peer.yaml --json
[ "$RC" -eq 0 ] || s35_die "target up --file: rc=$RC $(head -c 400 "$OUT" 2>/dev/null)"
[ "$(jq -r '.data.backend // empty' "$OUT")" = peer ] || s35_die "the target did not come up as peer"

mp_wait_address ps 120 || s35_die "no address from DHCP in 120 s"

deadline=$(( $(date +%s) + 180 ))
while :; do
  run_cli_timeout 60 target exec "$MP_ENV" --name ps --json -- true
  [ "$RC" -eq 0 ] && break
  [ "$(date +%s)" -ge "$deadline" ] && s35_die "target exec never became ready"
  sleep 1
done

say "installing the sequence writer and its boot service"
run_cli_timeout 60 target exec "$MP_ENV" --name ps --json -- mkdir -p /opt/s35
[ "$RC" -eq 0 ] || s35_die "mkdir /opt/s35 failed"

run_cli_timeout 120 target copy "$MP_ENV" --name ps --src mp/seq-writer.sh \
  --to /opt/s35/seq-writer.sh --timeout 60 --json
[ "$RC" -eq 0 ] || s35_die "copying seq-writer.sh failed"
run_cli_timeout 120 target copy "$MP_ENV" --name ps --src mp/s35-boot.sh \
  --to /opt/s35/s35-boot.sh --timeout 60 --json
[ "$RC" -eq 0 ] || s35_die "copying the boot script failed"
run_cli_timeout 120 target copy "$MP_ENV" --name ps --src mp/s35-peer-seq.service \
  --to /etc/systemd/system/s35-peer-seq.service --timeout 60 --json
[ "$RC" -eq 0 ] || s35_die "copying the unit failed"

run_cli_timeout 120 target exec "$MP_ENV" --name ps --json -- sh -c \
  'chmod 0755 /opt/s35/seq-writer.sh /opt/s35/s35-boot.sh && mkdir -p /var/lib/s35 && systemctl daemon-reload && systemctl enable s35-peer-seq.service'
[ "$RC" -eq 0 ] && [ "$(jq -r '.data.exit_code // 1' "$OUT")" = 0 ] || s35_die "installing or enabling the boot service failed"

run_cli_timeout 60 target exec "$MP_ENV" --name ps --json -- sync
[ "$RC" -eq 0 ] && [ "$(jq -r '.data.exit_code // 1' "$OUT")" = 0 ] || s35_die "sync in the guest failed"

say "powering the guest off cleanly, then keeping its disk"
run_cli_timeout 60 target exec "$MP_ENV" --name ps --timeout 30 --json -- poweroff
[ "$RC" -eq 0 ] || s35_die "guest poweroff request failed"

deadline=$(( $(date +%s) + 120 ))
state=""
while :; do
  run_cli_timeout 30 target status "$MP_ENV" --name ps --json
  state=$(jq -r '.data.state // empty' "$OUT" 2>/dev/null)
  [ "$state" = stopped ] && break
  [ "$(date +%s)" -ge "$deadline" ] && s35_die "the guest did not stop after poweroff (state=$state)"
  sleep 1
done
cp "$(mp_peer_dir ps)/serial.log" "$S35_OUT/prep-serial.log"
cp "$(mp_peer_dir ps)/helper.log" "$S35_OUT/prep-helper.log"
cp "$(mp_peer_dir ps)/peer.json" "$S35_OUT/prep-peer.json"

run_cli_timeout 90 target down "$MP_ENV" --name ps --keep --json
[ "$RC" -eq 0 ] || s35_die "target down --keep after the clean poweroff failed"
[ "$(jq -r '.data.kept // false' "$OUT")" = true ] || s35_die "target down --keep did not keep the target"
say "preparation done: the disk and the service are in place"

# The waits are drawn before the first cut, from the range the contract
# names: 5 to 20 whole seconds.
python3 - "$S35_OUT/waits.json" "$ROUNDS" <<'PY'
import json
import secrets
import sys

path, rounds = sys.argv[1], int(sys.argv[2])
waits = [secrets.randbelow(16) + 5 for _ in range(rounds)]
with open(path, "w", encoding="utf-8") as f:
    json.dump(waits, f)
    f.write("\n")
PY

waits=()
while IFS= read -r w; do
  waits[${#waits[@]}]=$w
done < <(python3 -c 'import json,sys; print("\n".join(map(str,json.load(open(sys.argv[1])))))' "$S35_OUT/waits.json")
[ "${#waits[@]}" -eq "$ROUNDS" ] || s35_die "could not read the waits"

# ---------------------------------------------------------------------------
# S35-1: twenty power cuts
# ---------------------------------------------------------------------------

printf 'round\twait_s\twait_actual_ms\tr\tn\tn_minus_r\tok\tdown_ms\tstop_method\trestart_up_ms\n' \
  >"$S35_OUT/rounds.tsv"

round=1
while [ "$round" -le "$ROUNDS" ]; do
  tag=$(printf '%02d' "$round")
  peer=$(mp_peer_dir ps)
  serial="$peer/serial.log"

  if [ "$round" -eq 1 ]; then
    t0=$(now_ms)
    run_cli_timeout 150 target up "$MP_ENV" --name ps --json
    t1=$(now_ms)
    first_up_ms=$((t1 - t0))
    [ "$RC" -eq 0 ] || s35_die "round 1 target up: rc=$RC"
  fi

  # Wait for the writer's own SEQ-START on this boot's serial log.
  deadline=$(( $(date +%s) + 120 ))
  seen_ms=""
  while :; do
    if grep -aq 'SEQ-START' "$serial" 2>/dev/null; then
      seen_ms=$(now_ms)
      break
    fi
    [ "$(date +%s)" -ge "$deadline" ] && s35_die "round $round: no SEQ-START on the serial port in 120 s"
    sleep 0.1
  done

  w=${waits[$((round - 1))]}
  sleep "$w"
  t_before=$(now_ms)

  run_cli_timeout 90 target down "$MP_ENV" --name ps --keep --json
  down_rc=$RC
  t_after=$(now_ms)
  down_ms=$((t_after - t_before))
  [ "$down_rc" -eq 0 ] || s35_die "round $round: target down --keep rc=$down_rc"

  # Before the next boot replaces both files, keep this round's serial and
  # helper logs.
  cp "$serial" "$S35_OUT/round-$tag-serial.log" || s35_die "round $round: cannot save the serial log"
  cp "$peer/helper.log" "$S35_OUT/round-$tag-helper.log" || s35_die "round $round: cannot save the helper log"

  r=$(python3 - "$serial" <<'PY'
import re
import sys
text = open(sys.argv[1], "rb").read().decode("utf-8", "replace")
found = re.findall(r"SEQ-SYNCED\s+(\d+)", text)
print(found[-1] if found else "")
PY
)
  [ -n "$r" ] || s35_die "round $round: no SEQ-SYNCED in the serial log"

  stop_method=killed-helper
  if grep -aq 'sysemble-vm: teardown:' "$peer/helper.log" 2>/dev/null; then
    stop_method=stop-command
  fi

  # Boot again and read what the boot service says about the count file.
  t0=$(now_ms)
  run_cli_timeout 150 target up "$MP_ENV" --name ps --json
  t1=$(now_ms)
  restart_up_ms=$((t1 - t0))
  [ "$RC" -eq 0 ] || s35_die "round $round: the boot after the cut did not start (rc=$RC)"

  deadline=$(( $(date +%s) + 120 ))
  n=""
  while :; do
    n=$(python3 - "$serial" <<'PY'
import re
import sys
text = open(sys.argv[1], "rb").read().decode("utf-8", "replace")
found = re.findall(r"SEQ-LAST\s+(\d+)", text)
print(found[-1] if found else "")
PY
)
    [ -n "$n" ] && break
    [ "$(date +%s)" -ge "$deadline" ] && s35_die "round $round: no SEQ-LAST on the serial port in 120 s"
    sleep 0.1
  done

  cp "$serial" "$S35_OUT/round-$tag-restart-serial.log" || s35_die "round $round: cannot save the restart serial log"

  diff=$((n - r))
  ok=no
  if [ "$n" -ge "$r" ] && [ "$n" -le $((r + 10)) ]; then ok=yes; fi
  wait_actual_ms=$((t_before - seen_ms))
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$round" "$w" "$wait_actual_ms" "$r" "$n" "$diff" "$ok" "$down_ms" "$stop_method" "$restart_up_ms" \
    >>"$S35_OUT/rounds.tsv"

  say "round $tag: wait ${w}s r=$r n=$n (n-r=$diff) down=${down_ms}ms stop=$stop_method"

  if [ "$ok" != yes ]; then
    {
      printf 'round=%s\n' "$round"
      printf 'r=%s\n' "$r"
      printf 'n=%s\n' "$n"
      printf 'n_minus_r=%s\n' "$diff"
      printf 'conditional=r <= n <= r + 10\n'
      printf 'condition_held=no\n'
    } >"$S35_OUT/violation.txt"
    # The boot service stashed the count file's tail before seq-writer
    # truncated it.  Give SSH a chance to come up and keep it with the
    # other evidence of this round.
    deadline=$(( $(date +%s) + 60 ))
    while :; do
      run_cli_timeout 60 target exec "$MP_ENV" --name ps --json -- cat /run/s35-count-tail.txt
      if [ "$RC" -eq 0 ] && [ "$(jq -r '.data.exit_code // 1' "$OUT")" = 0 ]; then
        jq -r '.data.stdout // empty' "$OUT" >"$S35_OUT/round-$tag-count-tail.txt" 2>/dev/null || true
        break
      fi
      [ "$(date +%s)" -ge "$deadline" ] && break
      sleep 2
    done
    s35_die "round $round FAILED the condition: r=$r n=$n n-r=$diff"
  fi

  round=$((round + 1))
done

say "S35-1: all $ROUNDS rounds met r <= n <= r + 10"

# Last stop and removal (no --keep), after reading the last n.
run_cli_timeout 90 target down "$MP_ENV" --name ps --json
[ "$RC" -eq 0 ] || s35_die "the final target down failed"

# ---------------------------------------------------------------------------
# S35-2: overhead of a verdict's pieces
# ---------------------------------------------------------------------------

# A watcher records when the files appear while `target up --file` runs.
# This is an observation beside the runtime's log (which has neither a
# clone nor a helper-start line), not a replacement for it.
cat >"$TMP/s35_watch.py" <<'WATCH'
import os
import sys
import time

state_dir, out_path, stop_path = sys.argv[1:4]


def mark(name):
    with open(out_path, "a") as f:
        f.write("%.3f\t%s\n" % (time.time() * 1000.0, name))


mark("ready")
seen = set()
while not os.path.exists(stop_path):
    for name, path in (
        ("disk", state_dir + "/disk.img"),
        ("helper", state_dir + "/helper.log"),
        ("peerjson", state_dir + "/peer.json"),
    ):
        if name not in seen and os.path.exists(path):
            seen.add(name)
            mark(name)
    time.sleep(0.002)
WATCH

printf 'run\ttotal_ms\tclone_ms\tpost_clone_ms\thelper_log_after_disk_ms\thelper_ready_ms\tstatus\n' \
  >"$S35_OUT/s35-2-up.tsv"
printf 'run\tdown_ms\thelper_before\thelper_after\tdown_was\n' >"$S35_OUT/s35-2-down.tsv"

run=1
while [ "$run" -le 3 ]; do
  peer=$(mp_peer_dir ps)

  watch_out="$TMP/s35-watch-$run.tsv"
  watch_stop="$TMP/s35-watch-$run.stop"
  rm -f "$watch_out" "$watch_stop"
  python3 "$TMP/s35_watch.py" "$peer" "$watch_out" "$watch_stop" &
  watch_pid=$!
  for _ in $(seq 1 500); do
    [ -s "$watch_out" ] && break
    sleep 0.01
  done

  t0=$(now_ms)
  run_cli_timeout 150 target up "$MP_ENV" --name ps --file mp/s35-peer.yaml --json
  t1=$(now_ms)
  : >"$watch_stop"
  wait "$watch_pid" 2>/dev/null || true
  [ "$RC" -eq 0 ] || s35_die "S35-2 up --file run $run: rc=$RC"
  [ "$(jq -r '.data.backend // empty' "$OUT")" = peer ] || s35_die "S35-2 up --file run $run: not a peer target"

  run_cli_timeout 30 target status "$MP_ENV" --name ps --json
  state=$(jq -r '.data.state // empty' "$OUT" 2>/dev/null)
  [ "$state" = running ] || s35_die "S35-2 up --file run $run: state is [$state], not running"

  read -r clone_ms post_clone_ms helper_log_after_disk_ms helper_ready_ms < <(
    python3 - "$watch_out" "$t0" "$t1" <<'PY'
import sys
rows = []
for line in open(sys.argv[1]):
    t, name = line.rstrip("\n").split("\t", 1)
    rows.append((float(t), name))
t0, t1 = float(sys.argv[2]), float(sys.argv[3])
times = {}
for t, name in rows:
    if name not in times:
        times[name] = t
disk = times.get("disk")
helper = times.get("helper")
if disk is None or helper is None or disk < t0 or helper < t0:
    print("NA NA NA NA")
else:
    print("%.0f %.0f %.0f %.0f" % (
        disk - t0, t1 - disk, helper - disk, t1 - helper))
PY
  )

  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$run" "$((t1 - t0))" "$clone_ms" "$post_clone_ms" \
    "$helper_log_after_disk_ms" "$helper_ready_ms" "$state" >>"$S35_OUT/s35-2-up.tsv"

  helper_before=$(pgrep -f 'sysemble-vm serve --mode target' | tr '\n' ',' | sed 's/,$//')
  td0=$(now_ms)
  run_cli_timeout 90 target down "$MP_ENV" --name ps --json
  td1=$(now_ms)
  [ "$RC" -eq 0 ] || s35_die "S35-2 down run $run: rc=$RC"
  helper_after=$(pgrep -f 'sysemble-vm serve --mode target' | tr '\n' ',' | sed 's/,$//')
  [ -z "$helper_after" ] || s35_die "S35-2 down run $run: a target helper is still running"
  was=$(jq -r '.data.was // empty' "$OUT" 2>/dev/null)
  printf '%s\t%s\t%s\t%s\t%s\n' "$run" "$((td1 - td0))" "$helper_before" "$helper_after" "$was" \
    >>"$S35_OUT/s35-2-down.tsv"
  say "S35-2: up --file run $run $((t1 - t0))ms, down run $run $((td1 - td0))ms"

  run=$((run + 1))
done

say "removing the workspace and stopping the runtime"
run_cli_timeout 120 env rm "$MP_ENV" --json
[ "$RC" -eq 0 ] || s35_die "env rm failed"
cp "$HOST_LOG" "$S35_OUT/host.log" 2>/dev/null || true
if [ -f "$SYSEMBLE_HOME/oplog/2026-12.jsonl" ]; then
  cp "$SYSEMBLE_HOME/oplog/2026-12.jsonl" "$S35_OUT/oplog.jsonl"
else
  cp "$SYSEMBLE_HOME"/oplog/*.jsonl "$S35_OUT/oplog.jsonl" 2>/dev/null || true
fi
host_stop
if pgrep -f 'sysemble-vm serve --mode target' >/dev/null 2>&1; then
  s35_die "a peer target helper is still running after the runtime stopped"
fi

say "S35-2: sparse block-copy cost (2 GiB and 6 GiB, three runs each)"
python3 "$ROOT/tools/e2e/s35_sparse_copy.py" --dir "$TMP/s35-sparse" \
  --out "$S35_OUT/s35-2-sparse.json" >"$S35_OUT/s35-2-sparse.stdout" 2>"$S35_OUT/s35-2-sparse.stderr" \
  || s35_die "the sparse copy measurement failed"
cat "$S35_OUT/s35-2-sparse.json"

python3 - "$S35_OUT" <<'PY'
import json
import os
import statistics
import sys

out = sys.argv[1]


def rows(name):
    lines = open(os.path.join(out, name), encoding="utf-8").read().splitlines()
    return [line.split("\t") for line in lines[1:] if line]


def median(values):
    return statistics.median(values)

ups = rows("s35-2-up.tsv")
downs = rows("s35-2-down.tsv")
sparse = json.load(open(os.path.join(out, "s35-2-sparse.json"), encoding="utf-8"))

summary = {
    "up_file": {
        "runs_ms": [int(r[1]) for r in ups],
        "median_ms": median([int(r[1]) for r in ups]),
        "clone_ms": [r[2] for r in ups],
        "post_clone_ms": [r[3] for r in ups],
        "helper_log_after_disk_ms": [r[4] for r in ups],
        "helper_ready_ms": [r[5] for r in ups],
    },
    "down": {
        "runs_ms": [int(r[1]) for r in downs],
        "median_ms": median([int(r[1]) for r in downs]),
    },
    "sparse_copy": sparse,
}
with open(os.path.join(out, "s35-2-summary.json"), "w", encoding="utf-8") as f:
    json.dump(summary, f, indent=2)
    f.write("\n")
print(json.dumps(summary, indent=2))
PY

say "done; record in $S35_OUT"
exit 0
