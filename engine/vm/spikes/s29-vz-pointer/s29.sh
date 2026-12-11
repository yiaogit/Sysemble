#!/usr/bin/env bash
# S29: build the spike and run one mode.
#   s29.sh <mode> <out-dir> [extra options for the program]
# A fresh clone of the base image's disk is used for every run and removed
# afterwards; the base image is never written.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
MODE=${1:?mode: input | frames | boot}
OUT=${2:?out dir}
shift 2
WORK=$(mktemp -d /tmp/s29-XXXXXX)
trap 'rm -f "$WORK/disk.img" "$WORK/s29"; rm -rf "$WORK/.cache" "$WORK/.tmp"; rmdir "$WORK" 2>/dev/null || true' EXIT
mkdir -p "$OUT" "$WORK/.cache" "$WORK/.tmp"
export CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp"
swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
  -o "$WORK/s29" "$DIR/s29.swift"
codesign --force --sign - --entitlements "$ENT" "$WORK/s29"
cp -c "$IMAGE/disk.img" "$WORK/disk.img"
set +e
"$WORK/s29" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode "$MODE" "$@"
RC=$?
set -e
echo "s29 mode=$MODE exit=$RC out=$OUT"
exit 0
