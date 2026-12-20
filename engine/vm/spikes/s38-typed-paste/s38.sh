#!/usr/bin/env bash
# S38 part A: send characters through an unseen view and read what the guest
# received from a raw terminal.
#
#   s38.sh table <out-dir>                 export the 97-character key table
#   s38.sh a <desktop|distro|text> <out>  97 characters and a 200-character mixed text
#   s38.sh b <desktop|distro|text> <out>  six hold+gap tiers, 1024 chars, three passes
#   s38.sh c <desktop|distro|text> <out> [hold-ms]  surface read every 200 ms
#   s38.sh d <desktop|distro|text> <out>  cancel while Shift is held
#   s38.sh g <distro> <out>               repeat the 97 characters in the German console layout
#   s38.sh all <desktop|distro> <out>     a,b,c,d (and g only for distro), one boot
#   s38.sh clean                           remove any work dir left by an interrupted run
#
# distro = target/e2e-cache/mp/debian-13-generic-arm64.raw (the S33 raw digest) via EFI;
# desktop = engine/vm/image/build (0.5.0) booted normally with sysemble.display=1;
# text = the same 0.5.0 image booted with init=/bin/bash (a debugging console).
# Every invocation copies its disk to a private /tmp work dir and removes all
# work files on exit.  No window is shown; the host downloads and installs nothing.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
DISTRO="$ROOT/target/e2e-cache/mp/debian-13-generic-arm64.raw"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
DEFAULT_OUT="$ROOT/docs/experiments/2026-12-20-s36-s38-part-a"
STEP=${1:?step: table | a | b | c | d | g | all | clean}
shift

if [ "$STEP" = clean ]; then
  find /private/tmp -maxdepth 1 -type d -name 's38-*' -print 2>/dev/null | while read -r d; do
    echo "removing leftover $d"; rm -rf "$d"
  done
  exit 0
fi

WORK_DIRS=""
LATEST_WORK=""
cleanup() { local d; for d in $WORK_DIRS; do rm -rf "$d"; done; }
trap cleanup EXIT
new_work() { LATEST_WORK=$(mktemp -d "/tmp/s38-$1-XXXXXX"); WORK_DIRS="$WORK_DIRS $LATEST_WORK"; }

build_s38() { # dir
  local w=$1
  mkdir -p "$w/.cache" "$w/.tmp"
  CLANG_MODULE_CACHE_PATH="$w/.cache" TMPDIR="$w/.tmp" \
    swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
      -framework IOSurface -framework CryptoKit -o "$w/s38" \
      "$DIR/keyboard.swift" "$DIR/s38.swift" "$DIR/main.swift"
  codesign --force --sign - --entitlements "$ENT" "$w/s38" >/dev/null
}

prepare_text_share() { # work dir
  local w=$1
  mkdir -p "$w/share/out"
  cp "$DIR/guest/rawio.py" "$w/share/rawio.py"
  chmod 755 "$w" "$w/share" "$w/share/out"
  chmod 644 "$w/share/rawio.py"
}

prepare_desktop_control() { # work dir
  local w=$1
  mkdir -p "$w/control/out" "$w/share/out"
  chmod 755 "$w" "$w/control"
  chmod 777 "$w/control/out" "$w/share/out"
  ssh-keygen -q -t ed25519 -N '' -C s38 -f "$w/control/id"
  cp "$w/control/id.pub" "$w/control/authorized_keys"
  chmod 600 "$w/control/authorized_keys"
  printf '1000:1000:dev\n' > "$w/control/uid_gid"
  cp "$DIR/guest/rawio.py" "$w/control/rawio.py"
  chmod 644 "$w/control/rawio.py"
}

inject_distro() { # work dir, out dir, binary
  local w=$1 out=$2 bin=$3
  cp -c "$IMAGE/disk.img" "$w/disk.img"
  cp -c "$DISTRO" "$w/distro.raw"
  mkdir -p "$w/inject-out"
  set +e
  "$bin" --mode inject --boot text --image-dir "$IMAGE" --work-dir "$w" \
    --out "$w/inject-out" --extra-disk "$w/distro.raw"
  local rc=$?
  set -e
  mkdir -p "$out/inject"
  cp "$w/inject-out/result.json" "$w/inject-out/serial.log" "$out/inject/" 2>/dev/null || true
  if [ "$rc" != 0 ]; then echo "s38: distribution autologin injection failed"; return 1; fi
  rm -f "$w/disk.img"
  mv "$w/distro.raw" "$w/disk.img"
  rm -f "$w/efi-vars" "$w/efi-vars."*
}

run_case() { # image bootkind mode out [hold]
  local image=$1 boot=$2 mode=$3 out=$4 hold=${5:-}
  mkdir -p "$out"
  local w
  new_work "$image"; w=$LATEST_WORK
  build_s38 "$w"
  if [ "$image" = distro ]; then
    prepare_text_share "$w"
    inject_distro "$w" "$out" "$w/s38"
    set +e
    if [ -n "$hold" ]; then
      "$w/s38" --mode "$mode" --boot efi --image-dir "$IMAGE" --work-dir "$w" --out "$out" --hold-ms "$hold"
    else
      "$w/s38" --mode "$mode" --boot efi --image-dir "$IMAGE" --work-dir "$w" --out "$out"
    fi
    local rc=$?; set -e; return $rc
  elif [ "$image" = desktop ]; then
    prepare_text_share "$w"
    prepare_desktop_control "$w"
    cp -c "$IMAGE/disk.img" "$w/disk.img"
    set +e
    if [ -n "$hold" ]; then
      "$w/s38" --mode "$mode" --boot desktop --image-dir "$IMAGE" --work-dir "$w" --out "$out" \
        --control-dir "$w/control" --ssh-key "$w/control/id" --hold-ms "$hold"
    else
      "$w/s38" --mode "$mode" --boot desktop --image-dir "$IMAGE" --work-dir "$w" --out "$out" \
        --control-dir "$w/control" --ssh-key "$w/control/id"
    fi
    local rc=$?; set -e
    cp "$w/control/ready" "$w/control/ip.txt" "$out/" 2>/dev/null || true
    return $rc
  elif [ "$image" = text ]; then
    prepare_text_share "$w"
    cp -c "$IMAGE/disk.img" "$w/disk.img"
    set +e
    if [ -n "$hold" ]; then
      "$w/s38" --mode "$mode" --boot text --image-dir "$IMAGE" --work-dir "$w" --out "$out" --hold-ms "$hold"
    else
      "$w/s38" --mode "$mode" --boot text --image-dir "$IMAGE" --work-dir "$w" --out "$out"
    fi
    local rc=$?; set -e; return $rc
  else
    echo "unknown image $image (desktop|distro|text)"; return 2
  fi
}

if [ "$STEP" = table ]; then
  OUT=${1:-"$DEFAULT_OUT"}
  mkdir -p "$OUT"
  new_work table; W=$LATEST_WORK
  build_s38 "$W"
  "$W/s38" --mode table --out "$OUT"
  echo "s38 table: wrote $OUT/keymap-us-ascii.json"
  exit 0
fi

if [ "$STEP" = all ]; then
  IMAGE_KIND=${1:?desktop or distro}; OUT=${2:?out dir}
  run_case "$IMAGE_KIND" "" all "$OUT"
  exit $?
fi

case "$STEP" in
  a|b|c|d|g) ;;
  *) echo "unknown step $STEP"; exit 2 ;;
esac
IMAGE_KIND=${1:?desktop or distro}; OUT=${2:?out dir}
HOLD=${3:-}
if [ "$STEP" = g ] && [ "$IMAGE_KIND" != distro ]; then echo "g is only for the distribution text console"; exit 2; fi
run_case "$IMAGE_KIND" "" "$STEP" "$OUT" "$HOLD"
