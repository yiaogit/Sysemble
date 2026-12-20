#!/usr/bin/env bash
# S36 part A: native-window experiments that must not put a window on screen.
#
#   s36.sh e [<out-dir>]              S36 e: table-driven geometry self-test
#   s36.sh j [<out-dir>]              S36 j: screen-availability values in this session
#   s36.sh i [<out-dir>] [text|efi]
#                                      S36 i: ten round trips of the view between the
#                                      hidden placeholder and a hidden titled window
#   s36.sh g desktop <out-dir>         S36 g on the 0.5.0 desktop image
#   s36.sh g distro <out-dir>          S36 g on the distribution text console
#   s36.sh i-distro <out-dir>          the i round trips on the distribution text console
#   s36.sh all <out-root>              e, j, i (both images), g desktop, g distro
#   s36.sh clean                       remove any work dir left by an interrupted run
#
# Every invocation uses a fresh clone of the relevant disk under a private
# /tmp directory and deletes it and all other temporary files on exit.  No
# window is ordered in and the host does not download anything: the images
# are engine/vm/image/build (desktop 0.5.0) and the S33-identical raw from
# target/e2e-cache/mp/debian-13-generic-arm64.raw.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
DISTRO="$ROOT/target/e2e-cache/mp/debian-13-generic-arm64.raw"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
DEFAULT_OUT="$ROOT/docs/experiments/2026-12-20-s36-s38-part-a"
STEP=${1:?step: e | j | i | g | i-distro | all | clean}
shift

cleanup_work() { rm -rf "$1"; }

if [ "$STEP" = clean ]; then
  find /private/tmp -maxdepth 1 -type d -name 's36-*' -print 2>/dev/null | while read -r d; do
    echo "removing leftover $d"; rm -rf "$d"
  done
  exit 0
fi

if [ "$STEP" = e ]; then
  OUT=${1:-"$DEFAULT_OUT"}
  mkdir -p "$OUT"
  WORK=$(mktemp -d /tmp/s36-e-XXXXXX)
  trap 'rm -rf "$WORK"' EXIT
  mkdir -p "$WORK/.cache" "$WORK/.tmp"
  CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp" \
    swiftc -O -parse-as-library -o "$WORK/geometry_test" "$DIR/geometry.swift" "$DIR/geometry_test.swift"
  "$WORK/geometry_test" > "$OUT/s36-e-geometry.json"
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("s36 e: passed=%d failed=%d"%(d["passed"],d["failed"])); raise SystemExit(0 if d["ok"] else 1)' "$OUT/s36-e-geometry.json"
  exit 0
fi

if [ "$STEP" = j ]; then
  OUT=${1:-"$DEFAULT_OUT"}
  mkdir -p "$OUT"
  WORK=$(mktemp -d /tmp/s36-j-XXXXXX)
  trap 'rm -rf "$WORK"' EXIT
  mkdir -p "$WORK/.cache" "$WORK/.tmp"
  CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp" \
    swiftc -O -framework AppKit -framework CoreGraphics -o "$WORK/conditions" "$DIR/conditions.swift"
  "$WORK/conditions" > "$OUT/s36-j-conditions.json"
  echo "s36 j: wrote $OUT/s36-j-conditions.json"
  exit 0
fi

build_s36() { # destination, temp cache root
  local out=$1 cache=$2
  mkdir -p "$cache/.cache" "$cache/.tmp"
  CLANG_MODULE_CACHE_PATH="$cache/.cache" TMPDIR="$cache/.tmp" \
    swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization \
      -framework IOSurface -framework CryptoKit -o "$out" "$DIR/s36.swift"
  codesign --force --sign - --entitlements "$ENT" "$out" >/dev/null
}

prepare_desktop_control() { # work dir
  local w=$1
  mkdir -p "$w/control"
  [ -f "$w/control/id" ] || ssh-keygen -q -t ed25519 -N '' -C s36 -f "$w/control/id"
  cp "$w/control/id.pub" "$w/control/authorized_keys"
  chmod 600 "$w/control/authorized_keys"
  printf '1000:1000:dev\n' > "$w/control/uid_gid"
}

run_i_text() { # out
  local out=$1 w
  w=$(mktemp -d /tmp/s36-i-XXXXXX)
  trap 'rm -rf "$w"' RETURN || true
  mkdir -p "$w/share" "$w/.cache" "$w/.tmp"
  cp -c "$IMAGE/disk.img" "$w/disk.img"
  build_s36 "$w/s36" "$w"
  set +e
  "$w/s36" --mode i --boot text --image-dir "$IMAGE" --work-dir "$w" --out "$out" --seconds 1.0
  local rc=$?
  set -e
  cleanup_work "$w"
  return $rc
}

run_i_desktop() { # out
  local out=$1 w
  w=$(mktemp -d /tmp/s36-i-desktop-XXXXXX)
  mkdir -p "$w/share" "$w/.cache" "$w/.tmp"
  cp -c "$IMAGE/disk.img" "$w/disk.img"
  prepare_desktop_control "$w"
  build_s36 "$w/s36" "$w"
  set +e
  "$w/s36" --mode i --boot desktop --image-dir "$IMAGE" --work-dir "$w" --out "$out" \
    --control-dir "$w/control" --ssh-key "$w/control/id" --seconds 1.0
  local rc=$?
  set -e
  cleanup_work "$w"
  return $rc
}

patch_distro_autologin() { # work dir, out dir, binary
  local w=$1 out=$2 bin=$3
  mkdir -p "$w/inject-out"
  cp -c "$IMAGE/disk.img" "$w/disk.img"
  cp -c "$DISTRO" "$w/distro.raw"
  set +e
  "$bin" --mode inject --boot text --image-dir "$IMAGE" --work-dir "$w" --out "$w/inject-out" \
    --extra-disk "$w/distro.raw"
  local rc=$?
  set -e
  mkdir -p "$out/inject"
  cp "$w/inject-out/result.json" "$w/inject-out/serial.log" "$out/inject/" 2>/dev/null || true
  if [ "$rc" != 0 ]; then echo "s36: distribution autologin injection failed"; return 1; fi
  rm -f "$w/disk.img"
  mv "$w/distro.raw" "$w/disk.img"
  rm -f "$w/efi-vars" "$w/efi-vars.*"
  return 0
}

run_g_desktop() { # out
  local out=$1 w
  w=$(mktemp -d /tmp/s36-g-desktop-XXXXXX)
  mkdir -p "$w/share" "$w/.cache" "$w/.tmp"
  cp -c "$IMAGE/disk.img" "$w/disk.img"
  prepare_desktop_control "$w"
  build_s36 "$w/s36" "$w"
  set +e
  "$w/s36" --mode g --boot desktop --image-dir "$IMAGE" --work-dir "$w" --out "$out" \
    --control-dir "$w/control" --ssh-key "$w/control/id"
  local rc=$?
  set -e
  cp "$w/control/ready" "$w/control/ip.txt" "$out/" 2>/dev/null || true
  cleanup_work "$w"
  return $rc
}

run_g_distro() { # out
  local out=$1 w
  w=$(mktemp -d /tmp/s36-g-distro-XXXXXX)
  mkdir -p "$w/share" "$w/out" "$w/.cache" "$w/.tmp"
  build_s36 "$w/s36" "$w"
  patch_distro_autologin "$w" "$out" "$w/s36"
  set +e
  "$w/s36" --mode g --boot efi --image-dir "$IMAGE" --work-dir "$w" --out "$out"
  local rc=$?
  set -e
  cleanup_work "$w"
  return $rc
}

run_i_distro() { # out
  local out=$1 w
  w=$(mktemp -d /tmp/s36-i-distro-XXXXXX)
  mkdir -p "$w/share" "$w/out" "$w/.cache" "$w/.tmp"
  build_s36 "$w/s36" "$w"
  patch_distro_autologin "$w" "$out" "$w/s36"
  set +e
  "$w/s36" --mode i --boot efi --image-dir "$IMAGE" --work-dir "$w" --out "$out" --seconds 1.0
  local rc=$?
  set -e
  cleanup_work "$w"
  return $rc
}

case "$STEP" in
  i)
    OUT=${1:-"$DEFAULT_OUT"}
    WHICH=${2:-text}
    mkdir -p "$OUT"
    case "$WHICH" in
      text) run_i_text "$OUT/i-text" ;;
      efi) run_i_distro "$OUT/i-distro" ;;
      *) echo "unknown i image $WHICH"; exit 2 ;;
    esac
    ;;
  i-distro)
    OUT=${1:-"$DEFAULT_OUT"}
    mkdir -p "$OUT"
    run_i_distro "$OUT/i-distro"
    ;;
  g)
    WHICH=${1:?desktop or distro}; OUT=${2:-"$DEFAULT_OUT"}
    mkdir -p "$OUT"
    case "$WHICH" in
      desktop) run_g_desktop "$OUT/g-desktop" ;;
      distro) run_g_distro "$OUT/g-distro" ;;
      *) echo "unknown g image $WHICH"; exit 2 ;;
    esac
    ;;
  all)
    OUT=${1:-"$DEFAULT_OUT"}
    mkdir -p "$OUT"
    bash "$0" e "$OUT"
    bash "$0" j "$OUT"
    bash "$0" i "$OUT" text
    bash "$0" i "$OUT" efi
    bash "$0" g desktop "$OUT"
    bash "$0" g distro "$OUT"
    ;;
  *)
    echo "unknown step $STEP"; exit 2 ;;
esac
