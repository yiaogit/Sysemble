#!/usr/bin/env bash
# S32: which main loop keeps an unseen machine view's picture coming.
#   s32.sh <out-dir> [seconds]
# Builds the program once and runs its `frames` mode six times: three main
# loops (app, events, runloop) with the view in an unseen window and in no
# window. A fresh clone of the base image's disk is used for every run and
# removed afterwards; the base image is never written. Nothing is shown.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
OUT=${1:?out dir}
SECONDS_EACH=${2:-10}
WORK=$(mktemp -d /tmp/s32-XXXXXX)
trap 'rm -f "$WORK/disk.img" "$WORK/s32"; rm -rf "$WORK/.cache" "$WORK/.tmp"; rmdir "$WORK" 2>/dev/null || true' EXIT
mkdir -p "$OUT" "$WORK/.cache" "$WORK/.tmp"
export CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp"
swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
  -o "$WORK/s32" "$DIR/s32.swift"
codesign --force --sign - --entitlements "$ENT" "$WORK/s32"
for window in yes no; do
  for loop in app events runloop; do
    run="$OUT/$loop-window-$window"
    mkdir -p "$run"
    rm -f "$WORK/disk.img"
    cp -c "$IMAGE/disk.img" "$WORK/disk.img"
    set +e
    "$WORK/s32" --image-dir "$IMAGE" --work-dir "$WORK" --out "$run" --mode frames \
      --loop "$loop" --window "$window" --seconds "$SECONDS_EACH" > "$run/stdout.txt" 2> "$run/stderr.txt" &
    pid=$!
    # A loop that never lets the program finish is a result too: stop it
    # after a generous wait.
    limit=$(( SECONDS_EACH * 2 + 120 ))
    waited=0
    while kill -0 "$pid" 2>/dev/null && [ "$waited" -lt "$limit" ]; do sleep 1; waited=$((waited + 1)); done
    if kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null; sleep 1; kill -9 "$pid" 2>/dev/null
      echo "s32 loop=$loop window=$window: did not finish in ${limit}s, stopped"
      echo timeout > "$run/timeout"
    fi
    wait "$pid" 2>/dev/null
    rc=$?
    set -e
    echo "s32 loop=$loop window=$window exit=$rc after ${waited}s"
  done
done
python3 "$DIR/decode.py" "$OUT"
