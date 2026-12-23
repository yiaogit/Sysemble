#!/usr/bin/env bash
# S36 native-window experiments.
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
#   s36.sh show-geometry [out.json]    table-driven self-test for the show scaling rule
#   s36.sh update-rate [out-dir]       hidden-window IOSurface seed update-rate measurement
#       S36_U_PLAN=small,xlib,nc-xlib,vt-small  replaces the default 14-trial plan
#       S36_U_TRACE=1  also records the guest kernel's virtio_gpu command trace
#       (summarize the trace files with analyze_gpu_trace.py)
#   onscreen-load/onscreen_load.sh <show log dir> [seq]
#       steady guest loads while a "show desktop" window is on screen; the
#       per-second surface change counts are in that run's surface.jsonl
#
# ---- show: the on-screen half; to be run ONLY by a person at the console ----
#
#   (from the sysemble repository root)
#   bash engine/vm/spikes/s36-native-window/s36.sh show desktop
#   bash engine/vm/spikes/s36-native-window/s36.sh show distro
#   bash engine/vm/spikes/s36-native-window/s36.sh show desktop --regular
#   bash engine/vm/spikes/s36-native-window/s36.sh show desktop --log /tmp/s36-show-log
#   bash engine/vm/spikes/s36-native-window/s36.sh show desktop --dry-run
#
# The first command boots the 0.5.0 desktop image with a real window on screen.
# The window has a title bar, resize and close controls.  Use its menus:
#   Edit  -> Type the clipboard's text into the guest   (Cmd-Shift-V)
#   View  -> Enter Full Screen / Exit Full Screen       (Ctrl-Cmd-F)
#            Hide the window / Show the window
#            Send 30 timed keys   (one fixed x per second; times in timed-keys.jsonl)
#   App   -> Quit s36 show                              (Cmd-Q)
# The close button hides the window without quitting.  Ctrl-C in the terminal
# also quits.  The terminal prints the log directory and guest-input paths at
# startup; they remain after the temporary disk is removed.  --regular uses a
# Dock-visible regular application; the default is an accessory application
# activated while the window is on screen.  --dry-run parses arguments and
# creates the menu/window objects only: no VM, no window ordered in, no
# activation and no clipboard read.
#
# The show executable runs from a temporary S36Show.app bundle with bundle
# identifier dev.sysemble.spike.s36show, because interface-automation tools
# identify applications by bundle identifier rather than by executable path.
#
# Every invocation uses a fresh clone of the relevant disk under a private
# /tmp directory and deletes it and all other temporary files on exit.  No
# window is ordered in by the non-show commands; the host does not download
# anything: the images are engine/vm/image/build (desktop 0.5.0) and the
# S33-identical raw from target/e2e-cache/mp/debian-13-generic-arm64.raw.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
DISTRO="$ROOT/target/e2e-cache/mp/debian-13-generic-arm64.raw"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
DEFAULT_OUT="$ROOT/docs/experiments/2026-12-20-s36-s38-part-a"
STEP=${1:?step: e | j | i | g | i-distro | all | clean | show-geometry | show | update-rate}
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

build_show() { # app bundle of the show executable, temp cache root
  local app=$1 cache=$2
  local out="$app/Contents/MacOS/s36show"
  mkdir -p "$app/Contents/MacOS" "$cache/.cache" "$cache/.tmp"
  CLANG_MODULE_CACHE_PATH="$cache/.cache" TMPDIR="$cache/.tmp" \
    swiftc -O -parse-as-library -target arm64-apple-macos14.0 \
      -framework AppKit -framework Virtualization -framework IOSurface -framework CryptoKit \
      -o "$out" "$DIR/show_geometry.swift" \
      "$ROOT/engine/vm/spikes/s38-typed-paste/keyboard.swift" "$DIR/show.swift"
  cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>dev.sysemble.spike.s36show</string>
	<key>CFBundleName</key>
	<string>S36Show</string>
	<key>CFBundleDisplayName</key>
	<string>S36Show</string>
	<key>CFBundleExecutable</key>
	<string>s36show</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleVersion</key>
	<string>0</string>
	<key>CFBundleShortVersionString</key>
	<string>0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
PLIST
  codesign --force --sign - --entitlements "$ENT" "$app" >/dev/null
  codesign --verify --deep --strict "$app"
}

if [ "$STEP" = show-geometry ]; then
  REQUESTED=${1:-}
  WORK=$(mktemp -d /tmp/s36-show-geometry-XXXXXX)
  trap 'rm -rf "$WORK"' EXIT
  OUT=${REQUESTED:-"$WORK/show-geometry.json"}
  mkdir -p "$(dirname "$OUT")" "$WORK/.cache" "$WORK/.tmp"
  CLANG_MODULE_CACHE_PATH="$WORK/.cache" TMPDIR="$WORK/.tmp" \
    swiftc -O -parse-as-library -o "$WORK/show_geometry_test" \
      "$DIR/show_geometry.swift" "$DIR/show_geometry_test.swift"
  "$WORK/show_geometry_test" > "$OUT"
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("s36 show-geometry: passed=%d failed=%d"%(d["passed"],d["failed"])); raise SystemExit(0 if d["ok"] else 1)' "$OUT"
  exit 0
fi

if [ "$STEP" = show ]; then
  KIND=${1:?desktop or distro}
  shift
  REGULAR=0
  DRY=0
  LOG=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --regular) REGULAR=1; shift ;;
      --dry-run) DRY=1; shift ;;
      --log)
        [ $# -ge 2 ] || { echo "s36 show: --log needs a directory"; exit 2; }
        LOG=$2; shift 2 ;;
      *) echo "s36 show: unknown option $1"; exit 2 ;;
    esac
  done
  case "$KIND" in desktop|distro) ;; *) echo "s36 show: image must be desktop or distro"; exit 2 ;; esac
  if [ -z "$LOG" ]; then
    LOG=$(mktemp -d "${TMPDIR:-/tmp}/s36-show-log-XXXXXX")
    LOG_DEFAULTED=1
  else
    mkdir -p "$LOG"
    LOG=$(cd "$LOG" && pwd)
    LOG_DEFAULTED=0
  fi
  WORK=$(mktemp -d /tmp/s36-show-XXXXXX)
  SHOW_LOG="$LOG"
  SHOW_LOG_DEFAULTED="$LOG_DEFAULTED"
  SHOW_DRY="$DRY"
  show_cleanup() {
    rm -rf "$WORK"
    if [ "$SHOW_DRY" = 1 ] && [ "$SHOW_LOG_DEFAULTED" = 1 ]; then rm -rf "$SHOW_LOG"; fi
  }
  trap show_cleanup EXIT
  mkdir -p "$WORK/.cache" "$WORK/.tmp" "$WORK/share/out"
  SHOW_APP="$WORK/S36Show.app"
  SHOW_BIN="$SHOW_APP/Contents/MacOS/s36show"
  build_show "$SHOW_APP" "$WORK"
  if [ "$DRY" = 1 ]; then
    "$SHOW_BIN" --kind "$KIND" --dry-run --log "$LOG" --work-dir "$WORK" --image-dir "$IMAGE"
    exit $?
  fi
  if [ "$KIND" = desktop ]; then
    cp -c "$IMAGE/disk.img" "$WORK/disk.img"
    prepare_desktop_control "$WORK"
    cp "$ROOT/engine/vm/spikes/s38-typed-paste/guest/rawio.py" "$WORK/control/rawio.py"
    cp "$ROOT/engine/vm/spikes/s38-typed-paste/guest/rawio.py" "$WORK/share/rawio.py"
    chmod 755 "$WORK" "$WORK/control" "$WORK/share" "$WORK/share/out"
    chmod 777 "$WORK/control/out" "$WORK/share/out" 2>/dev/null || true
    mkdir -p "$WORK/control/out"
    chmod 777 "$WORK/control/out"
    chmod 644 "$WORK/control/rawio.py" "$WORK/share/rawio.py"
    set +e
    if [ "$REGULAR" = 1 ]; then
      "$SHOW_BIN" --kind desktop --log "$LOG" --work-dir "$WORK" --image-dir "$IMAGE" \
        --control-dir "$WORK/control" --ssh-key "$WORK/control/id" --regular
    else
      "$SHOW_BIN" --kind desktop --log "$LOG" --work-dir "$WORK" --image-dir "$IMAGE" \
        --control-dir "$WORK/control" --ssh-key "$WORK/control/id"
    fi
    RC=$?
    set -e
    exit $RC
  fi
  cp "$ROOT/engine/vm/spikes/s38-typed-paste/guest/rawio.py" "$WORK/share/rawio.py"
  chmod 755 "$WORK" "$WORK/share" "$WORK/share/out"
  chmod 777 "$WORK/share/out"
  chmod 644 "$WORK/share/rawio.py"
  build_s36 "$WORK/s36" "$WORK"
  set +e
  patch_distro_autologin "$WORK" "$LOG" "$WORK/s36"
  INJECT_RC=$?
  set -e
  if [ "$INJECT_RC" != 0 ]; then exit "$INJECT_RC"; fi
  set +e
  if [ "$REGULAR" = 1 ]; then
    "$SHOW_BIN" --kind distro --log "$LOG" --work-dir "$WORK" --image-dir "$IMAGE" --regular
  else
    "$SHOW_BIN" --kind distro --log "$LOG" --work-dir "$WORK" --image-dir "$IMAGE"
  fi
  RC=$?
  set -e
  exit $RC
fi

if [ "$STEP" = update-rate ]; then
  OUT=${1:-"$ROOT/target/spike-logs/2026-12-22-part-b/update-rate"}
  mkdir -p "$OUT"
  OUT=$(cd "$OUT" && pwd)
  WORK=$(mktemp -d /tmp/s36-update-rate-XXXXXX)
  trap 'rm -rf "$WORK"' EXIT
  mkdir -p "$WORK/share" "$WORK/.cache" "$WORK/.tmp" "$WORK/control/out"
  cp -c "$IMAGE/disk.img" "$WORK/disk.img"
  prepare_desktop_control "$WORK"
  chmod 755 "$WORK" "$WORK/control" "$WORK/share"
  chmod 777 "$WORK/control/out"
  build_s36 "$WORK/s36" "$WORK"
  set +e
  "$WORK/s36" --mode u --boot desktop --image-dir "$IMAGE" --work-dir "$WORK" \
    --out "$OUT" --control-dir "$WORK/control" --ssh-key "$WORK/control/id"
  RC=$?
  set -e
  mkdir -p "$OUT/control-out"
  cp -R "$WORK/control/out/." "$OUT/control-out/" 2>/dev/null || true
  cp "$WORK/control/ready" "$WORK/control/ip.txt" "$OUT/" 2>/dev/null || true
  if [ "$RC" = 0 ]; then
    python3 "$DIR/analyze_update_rate.py" "$OUT"
    RC=$?
  fi
  exit $RC
fi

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
