#!/usr/bin/env bash
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
WORK=${1:?usage: run.sh <work-dir> [seconds] [inject-user]}
SECONDS_ARG=${2:-120}
INJECT=${3:-dev}
mkdir -p "$WORK"
export CLANG_MODULE_CACHE_PATH="${CLANG_MODULE_CACHE_PATH:-$WORK/.clang-module-cache}"
export TMPDIR="${TMPDIR:-$WORK/.tmp}"
mkdir -p "$CLANG_MODULE_CACHE_PATH" "$TMPDIR"
if [ ! -f "$WORK/disk.img" ]; then
  # APFS clone; never modify the base image.
  cp -c "$IMAGE/disk.img" "$WORK/disk.img"
fi
mkdir -p "$WORK/frames" "$WORK/logs"
swiftc -O -target arm64-apple-macos14.0 \
  -framework AppKit -framework Virtualization -framework CoreImage \
  -o "$WORK/s2-spike" "$DIR/main.swift"
codesign --force --sign - --entitlements "$ENT" "$WORK/s2-spike"
codesign --verify "$WORK/s2-spike"
"$WORK/s2-spike" --image-dir "$IMAGE" --work-dir "$WORK" \
  --frames-dir "$WORK/frames" --log-dir "$WORK/logs" \
  --seconds "$SECONDS_ARG" --inject-user "$INJECT" --out "$WORK/stage-a-serial.log"
