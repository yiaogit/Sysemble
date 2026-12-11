#!/usr/bin/env bash
# S30: build the spike and run one step.
#   s30.sh install <xfce|icewm> <out-dir>            make a desktop disk (downloads packages inside the VM)
#   s30.sh desktop <xfce|icewm> <out-dir> [options]  boot a clone of that disk with a display and measure
#   s30.sh clean                                     remove the desktop disks
#   s30.sh try [xfce|icewm]                          install if needed, open the desktop in a window to
#                                                    use by hand, and clean up when the window is closed
# The desktop disks are kept in /tmp/s30-disks between steps; the base image is
# never written, and every other temporary file is removed when a step ends.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
KEEP=/tmp/s30-disks
STEP=${1:?step: install | desktop | clean | try}
if [ "$STEP" = clean ]; then
  rm -f "$KEEP/xfce.img" "$KEEP/icewm.img"
  rmdir "$KEEP" 2>/dev/null || true
  echo "s30 step=clean left=$(ls -d "$KEEP" 2>/dev/null || echo nothing)"
  exit 0
fi
if [ "$STEP" = try ]; then
  VARIANT=${2:-xfce}
  OUT=${3:-"$ROOT/target/reports/s30/try-$VARIANT"}
  [ -f "$KEEP/$VARIANT.img" ] || bash "$0" install "$VARIANT" "$OUT/install"
  bash "$0" window "$VARIANT" "$OUT" --width 1280 --height 800
  python3 "$DIR/decode.py" "$OUT/result.json"
  bash "$0" clean
  exit 0
fi
VARIANT=${2:?variant: xfce | icewm}
OUT=${3:?out dir}
shift 3
case "$VARIANT" in xfce | icewm) ;; *) echo "unknown variant $VARIANT"; exit 2 ;; esac
WORK=$(mktemp -d /tmp/s30-XXXXXX)
trap 'rm -f "$WORK/disk.img" "$WORK/s30"; rm -rf "$WORK/share" "$WORK/.cache" "$WORK/.tmp"; rmdir "$WORK" 2>/dev/null || true' EXIT
mkdir -p "$OUT" "$KEEP" "$WORK/.cache" "$WORK/.tmp" "$WORK/share/out"
export CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp"
swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
  -o "$WORK/s30" "$DIR/s30.swift"
codesign --force --sign - --entitlements "$ENT" "$WORK/s30"
set +e
if [ "$STEP" = install ]; then
  cp -c "$IMAGE/disk.img" "$WORK/disk.img"
  cp "$DIR/guest/install.sh" "$WORK/share/install.sh"
  "$WORK/s30" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode install --variant "$VARIANT"
  RC=$?
  mkdir -p "$OUT/guest"
  cp "$WORK/share/out/"* "$OUT/guest/" 2>/dev/null
  if [ "$RC" = 0 ]; then
    mv "$WORK/disk.img" "$KEEP/$VARIANT.img"
    echo "disk_kb_on_host=$(du -k "$KEEP/$VARIANT.img" | cut -f1) base_kb_on_host=$(du -k "$IMAGE/disk.img" | cut -f1)" | tee "$OUT/disk-size.txt"
  fi
else
  if [ ! -f "$KEEP/$VARIANT.img" ]; then
    echo "no desktop disk for $VARIANT: run the install step first"
    exit 0
  fi
  cp -c "$KEEP/$VARIANT.img" "$WORK/disk.img"
  MODE=desktop
  [ "$STEP" = window ] && MODE=window
  "$WORK/s30" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode "$MODE" --variant "$VARIANT" "$@"
  RC=$?
fi
set -e
echo "s30 step=$STEP variant=$VARIANT exit=$RC out=$OUT"
exit 0
