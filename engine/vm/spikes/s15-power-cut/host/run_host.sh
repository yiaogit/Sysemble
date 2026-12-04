#!/bin/bash
set -u
ROOT=/Users/yiao/Documents/linux软件设计框架/sysemble
STAGE="$ROOT/target/reports/s15-power-cut-raw"
OUT="$STAGE"
CLI="$ROOT/target/debug/sysemble"
HOST_BIN="$ROOT/target/debug/sysemble-testhost"
HELPER="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
IMAGE="$ROOT/engine/vm/image/build"
export SYSEMBLE_HOME=/tmp/s15/home
export SYSEMBLE_NO_AUTOSTART=1
export SYSEMBLE_SESSION=s15
export SYSEMBLE_TEST_HELPER="$HELPER"
export SYSEMBLE_VM_HELPER="$HELPER"
export SYSEMBLE_VM_IMAGE_DIR="$IMAGE"
export SYSEMBLE_TEST_IMAGE_ROOT=/tmp/s15/image-root
export SYSEMBLE_TEST_DEFAULT_IMAGE=sysemble-vm:0.4.1
export SYSEMBLE_GUEST_TOOL="$ROOT/target/guest/aarch64/sysemble-guest"
mkdir -p /tmp/s15/home /tmp/s15/image-root "$STAGE" /tmp/s15/home/images
ln -sfn "$IMAGE" /tmp/s15/image-root/sysemble-vm:0.4.1
ln -sfn "$IMAGE" /tmp/s15/home/images/sysemble-vm:0.4.1
"$HOST_BIN" --home /tmp/s15/home --trust-client-actor > "$OUT/testhost.log" 2>&1 &
HP=$!
cleanup(){ kill -TERM "$HP" 2>/dev/null || true; for _ in $(seq 1 100); do kill -0 "$HP" 2>/dev/null || break; sleep 0.1; done; kill -KILL "$HP" 2>/dev/null || true; }
trap cleanup EXIT
for _ in $(seq 1 300); do grep -q '^ready ' "$OUT/testhost.log" && break; sleep 0.1; done
grep -q '^ready ' "$OUT/testhost.log" || { echo TESTHOST_NOT_READY; tail -20 "$OUT/testhost.log"; exit 1; }
cd "$ROOT" || exit 1
"$CLI" env up --name s15 --repo "$STAGE" --file "$STAGE/env.yaml" --wait=300 --json > "$OUT/host-up.json" 2> "$OUT/host-up.err"
rc=$?; if [ $rc -ne 0 ]; then echo UP_FAILED; cat "$OUT/host-up.err"; exit $rc; fi
"$CLI" env exec s15 --timeout 2400 -- python3 /work/run_s15.py "$@" > "$OUT/host-exec.log" 2> "$OUT/host-exec.err"
erc=$?
echo "exec_rc=$erc" > "$OUT/host-exec.rc"
"$CLI" env down s15 > "$OUT/host-down.log" 2>&1
exit $erc
