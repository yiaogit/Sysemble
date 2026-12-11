#!/usr/bin/env bash
# S31: build the spike and run one case.
#   s31.sh roundtrip <out-dir> [options]   save and restore in one process
#   s31.sh cross     <out-dir> [options]   save in one process, restore in another
# A fresh clone of the base image's disk is used for every run and removed
# afterwards together with the saved state; the base image is never written.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
CASE=${1:?case: roundtrip | cross}
OUT=${2:?out dir}
shift 2
WORK=$(mktemp -d /tmp/s31-XXXXXX)
# S31_STATE_DIR=<dir>: keep the saved state there instead of the work dir.
STATE_DIR=${S31_STATE_DIR:-$WORK}
STATE=()
if [ -n "${S31_STATE_DIR:-}" ]; then
  mkdir -p "$STATE_DIR"
  STATE=(--state-dir "$STATE_DIR")
fi
trap 'rm -f "$WORK/disk.img" "$WORK/s31" "$STATE_DIR/state.vzvmsave" "$WORK/meta.json"; rm -rf "$WORK/share-a" "$WORK/share-b" "$WORK/.cache" "$WORK/.tmp"; rmdir "$WORK" 2>/dev/null || true' EXIT
mkdir -p "$OUT" "$WORK/.cache" "$WORK/.tmp"
export CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp"
swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
  -o "$WORK/s31" "$DIR/s31.swift"
codesign --force --sign - --entitlements "$ENT" "$WORK/s31"
cp -c "$IMAGE/disk.img" "$WORK/disk.img"
set +e
if [ "$CASE" = cross ]; then
  "$WORK/s31" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT/save" --mode save ${STATE[@]+"${STATE[@]}"} "$@"
  RC1=$?
  sleep 20
  "$WORK/s31" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT/restore" --mode restore ${STATE[@]+"${STATE[@]}"}
  RC2=$?
  echo "s31 case=cross save_exit=$RC1 restore_exit=$RC2 out=$OUT"
else
  "$WORK/s31" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode roundtrip ${STATE[@]+"${STATE[@]}"} "$@"
  RC=$?
  echo "s31 case=roundtrip exit=$RC out=$OUT"
fi
exit 0
