#!/usr/bin/env bash
# S33: build the spike and run one step.
#   s33.sh keys <variant> <out-dir>              send keys through the view in one way and let the
#                                                guest say what arrived (our own image, kernel + initrd)
#                                                variant: changed | changedraw | cg | flags | keydown
#   s33.sh fetch <generic|genericcloud> <out-dir>  download that arm64 cloud image inside a temporary
#                                                machine and keep it as a raw disk
#   s33.sh efi <generic|genericcloud> <out-dir> [--variant v]
#                                                boot a clone of that raw disk through EFI and watch
#   s33.sh all <out-root>                        every variant of keys, both images, a summary, clean
#   s33.sh clean                                 remove the kept raw disks
# The raw disks are kept in /tmp/s33-disks between steps; our own image is
# never written, and every other temporary file is removed when a step ends.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
KEEP=/tmp/s33-disks
VARIANTS="changed changedraw cg flags keydown"
STEP=${1:?step: keys | fetch | efi | all | clean}

if [ "$STEP" = clean ]; then
  rm -f "$KEEP/generic.raw" "$KEEP/genericcloud.raw" "$KEEP/s33"
  rmdir "$KEEP" 2>/dev/null || true
  echo "s33 step=clean left=$(ls -d "$KEEP" 2>/dev/null || echo nothing)"
  exit 0
fi

build() { # into $1
  local cache; cache=$(mktemp -d /tmp/s33-build-XXXXXX)
  mkdir -p "$cache/.cache" "$cache/.tmp"
  CLANG_MODULE_CACHE_PATH="$cache/.cache" TMPDIR="$cache/.tmp" \
    swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
    -framework Vision -o "$1" "$DIR/s33.swift"
  codesign --force --sign - --entitlements "$ENT" "$1"
  rm -rf "$cache/.cache" "$cache/.tmp"
  rmdir "$cache"
}

if [ "$STEP" = all ]; then
  OUT=${2:?out root}
  mkdir -p "$OUT" "$KEEP"
  build "$KEEP/s33"
  export S33_BIN="$KEEP/s33"
  for V in $VARIANTS; do
    bash "$0" keys "$V" "$OUT/keys-$V"
  done
  WIN=$(python3 "$DIR/decode.py" --winner "$OUT")
  echo "s33 variant for the foreign images: $WIN"
  for F in generic genericcloud; do
    [ -f "$KEEP/$F.raw" ] || bash "$0" fetch "$F" "$OUT/fetch-$F"
    bash "$0" efi "$F" "$OUT/efi-$F" --variant "$WIN"
  done
  python3 "$DIR/decode.py" "$OUT" | tee "$OUT/summary.txt"
  unset S33_BIN
  bash "$0" clean
  exit 0
fi

WHAT=${2:?variant or flavor}
OUT=${3:?out dir}
shift 3
case "$STEP" in
  keys) case " $VARIANTS " in *" $WHAT "*) ;; *) echo "unknown variant $WHAT"; exit 2 ;; esac ;;
  fetch | efi) case "$WHAT" in generic | genericcloud) ;; *) echo "unknown flavor $WHAT"; exit 2 ;; esac ;;
  *) echo "unknown step $STEP"; exit 2 ;;
esac
WORK=$(mktemp -d /tmp/s33-XXXXXX)
trap 'rm -f "$WORK/disk.img" "$WORK/efi-vars" "$WORK/s33"; rm -rf "$WORK/share"; rmdir "$WORK" 2>/dev/null || true' EXIT
mkdir -p "$OUT" "$KEEP" "$WORK/share/out"
rm -f "$OUT/result.json"
if [ -n "${S33_BIN:-}" ] && [ -x "$S33_BIN" ]; then
  BIN="$S33_BIN"
else
  build "$WORK/s33"
  BIN="$WORK/s33"
fi
set +e
case "$STEP" in
  keys)
    cp -c "$IMAGE/disk.img" "$WORK/disk.img"
    cp "$DIR/guest/keys.sh" "$WORK/share/keys.sh"
    "$BIN" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode keys --variant "$WHAT" "$@"
    RC=$?
    mkdir -p "$OUT/guest"
    cp "$WORK/share/out/"* "$OUT/guest/" 2>/dev/null
    ;;
  fetch)
    cp -c "$IMAGE/disk.img" "$WORK/disk.img"
    cp "$DIR/guest/fetch.sh" "$WORK/share/fetch.sh"
    "$BIN" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode fetch --flavor "$WHAT" "$@"
    RC=$?
    mkdir -p "$OUT/guest"
    cp "$WORK/share/out/"*.txt "$WORK/share/out/SHA512SUMS" "$OUT/guest/" 2>/dev/null
    if [ "$RC" = 0 ] && [ -f "$WORK/share/out/$WHAT.raw" ]; then
      mv "$WORK/share/out/$WHAT.raw" "$KEEP/$WHAT.raw"
      echo "raw_kb_on_host=$(du -k "$KEEP/$WHAT.raw" | cut -f1) raw_bytes=$(stat -f %z "$KEEP/$WHAT.raw")" | tee "$OUT/disk-size.txt"
    fi
    ;;
  efi)
    if [ ! -f "$KEEP/$WHAT.raw" ]; then
      echo "no raw disk for $WHAT: run the fetch step first"
      exit 0
    fi
    cp -c "$KEEP/$WHAT.raw" "$WORK/disk.img"
    "$BIN" --image-dir "$IMAGE" --work-dir "$WORK" --out "$OUT" --mode efi --flavor "$WHAT" "$@"
    RC=$?
    ;;
esac
set -e
echo "s33 step=$STEP what=$WHAT exit=$RC out=$OUT"
exit 0
