#!/bin/bash
set -u
ROOT=/Users/yiao/Documents/linux软件设计框架/sysemble
SPIKE="$ROOT/engine/vm/spikes/s18-serial-exec"
OUT="$SPIKE/raw/v2"
CLI="$ROOT/target/debug/sysemble"
CIPHER_HOME=/tmp/s18b/home
export SYSEMBLE_HOME="$CIPHER_HOME"
export SYSEMBLE_NO_AUTOSTART=1
export SYSEMBLE_SESSION=s18b
HOST_BIN="$ROOT/target/debug/sysemble-testhost"
HELPER_BIN="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
IMAGE_DIR="$ROOT/engine/vm/image/build"
GUEST_TOOL="$ROOT/target/guest/aarch64/sysemble-guest"
export SYSEMBLE_TEST_HELPER="$HELPER_BIN"
export SYSEMBLE_VM_HELPER="$HELPER_BIN"
export SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR"
export SYSEMBLE_TEST_IMAGE_ROOT=/tmp/s18b/image-root
export SYSEMBLE_TEST_DEFAULT_IMAGE=sysemble-vm:0.4.1
export SYSEMBLE_GUEST_TOOL="$GUEST_TOOL"
mkdir -p "$CIPHER_HOME" "$OUT" /tmp/s18b/image-root "$CIPHER_HOME/images"
ln -sfn "$IMAGE_DIR" /tmp/s18b/image-root/sysemble-vm:0.4.1
ln -sfn "$IMAGE_DIR" "$CIPHER_HOME/images/sysemble-vm:0.4.1"
"$HOST_BIN" --home "$CIPHER_HOME" --trust-client-actor > "$OUT/testhost.log" 2>&1 &
HOST_PID=$!
echo "$HOST_PID" > "$OUT/testhost.pid"
cleanup() {
  kill -TERM "$HOST_PID" 2>/dev/null || true
  for _ in $(seq 1 100); do kill -0 "$HOST_PID" 2>/dev/null || break; sleep 0.1; done
  kill -KILL "$HOST_PID" 2>/dev/null || true
}
trap cleanup EXIT
for _ in $(seq 1 300); do grep -q '^ready ' "$OUT/testhost.log" && break; sleep 0.1; done
grep -q '^ready ' "$OUT/testhost.log" || { echo TESTHOST_NOT_READY; tail -20 "$OUT/testhost.log"; exit 1; }
cd "$ROOT" || exit 1
{
  echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "pwd=$ROOT"
  echo "cli=$CLI"
  echo "helper_before:"; pgrep -fl '^/[^ ]*sysemble-vm' || true
} > "$OUT/host-before.txt" 2>&1
"$CLI" env up --name s18b --repo "$SPIKE" --file "$SPIKE/env.yaml" --wait=300 --json \
  > "$OUT/host-up.json" 2> "$OUT/host-up.err"
up_rc=$?
echo "up_rc=$up_rc" >> "$OUT/host-before.txt"
if [ "$up_rc" -ne 0 ]; then
  echo "UP_FAILED" >&2; cat "$OUT/host-up.err" >&2; exit "$up_rc"
fi
"$CLI" env exec s18b --timeout 3600 -- python3 /work/guest/serial_session_v2.py \
  > "$OUT/host-exec.log" 2> "$OUT/host-exec.err"
exec_rc=$?
echo "exec_rc=$exec_rc" > "$OUT/host-exec.rc"
"$CLI" env down s18b > "$OUT/host-down.log" 2>&1
down_rc=$?
echo "down_rc=$down_rc" > "$OUT/host-down.rc"
{
  echo "finished=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "helper_after:"; pgrep -fl '^/[^ ]*sysemble-vm' || true
  echo "exec_rc=$exec_rc down_rc=$down_rc"
} > "$OUT/host-after.txt" 2>&1
exit "$exec_rc"
