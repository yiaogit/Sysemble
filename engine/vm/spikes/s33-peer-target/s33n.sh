#!/usr/bin/env bash
# S33-N: build netfwd and s33n, then for each frame size bring up a clone of
# our own image with a "file handle" network card whose other end is netfwd,
# and from the host: log in over SSH through netfwd's socket file, move data
# both ways (speed and digests), four transfers at once; the guest then tries
# to get out in several ways (all of them should fail).
#
#   s33n.sh <out-root> [mtu ...]      (default: 1500 9000)
#
# Writes <out-root>/net-<mtu>/{result.json,host.txt,serial.log,netfwd.log,
# netfwd-stats.json} and <out-root>/net-summary.txt. Our own image is never
# written (each run uses a clone); the temporary directories are removed at
# the end. Nothing listens on a network port of the host: the only way in is
# a socket file in a temporary directory. The ssh client is told not to read
# or write anything under the user's home.
set -euo pipefail
DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$DIR/../../../.." && pwd)
IMAGE="$ROOT/engine/vm/image/build"
ENT="$ROOT/engine/vm/macos/sysemble-vm.entitlements"
OUT=${1:?out root}
shift
MTUS=${*:-1500 9000}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)

BIN=$(mktemp -d /tmp/s33n-bin-XXXXXX)
cleanup_bin() { rm -f "$BIN/netfwd" "$BIN/s33n"; rm -rf "$BIN/.cache" "$BIN/.tmp"; rmdir "$BIN" 2>/dev/null || true; }
trap cleanup_bin EXIT
mkdir -p "$BIN/.cache" "$BIN/.tmp"
cc -O2 -Wall -Wextra -o "$BIN/netfwd" "$DIR/netfwd.c"
CLANG_MODULE_CACHE_PATH="$BIN/.cache" TMPDIR="$BIN/.tmp" \
  swiftc -O -target arm64-apple-macos14.0 -framework Virtualization -o "$BIN/s33n" "$DIR/s33n.swift"
codesign --force --sign - --entitlements "$ENT" "$BIN/s33n"
echo "s33n built"

one() {
  local MTU=$1 R="$OUT/net-$1" W
  mkdir -p "$R"
  rm -f "$R/result.json" "$R/host.txt"
  W=$(mktemp -d /tmp/s33n-XXXXXX)
  mkdir -p "$W/share"
  cp -c "$IMAGE/disk.img" "$W/disk.img"
  ssh-keygen -q -t ed25519 -N '' -f "$W/id"
  cp "$W/id.pub" "$W/share/authorized_keys"
  cat > "$W/s" <<EOF
#!/bin/bash
exec ssh -F /dev/null -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null \\
  -o StrictHostKeyChecking=no -o BatchMode=yes -o IdentitiesOnly=yes -o IdentityAgent=none \\
  -o ControlMaster=no -o ControlPath=none -o LogLevel=ERROR -i $W/id \\
  -o "ProxyCommand=nc -U $W/n.sock" root@peer "\$@"
EOF
  chmod +x "$W/s"
  "$BIN/s33n" --image-dir "$IMAGE" --work-dir "$W" --out "$R" --netfwd "$BIN/netfwd" --mtu "$MTU" \
    2> "$R/s33n-stderr.txt" &
  local PID=$! i
  for i in $(seq 1 180); do
    [ -f "$W/ready" ] && break
    kill -0 "$PID" 2>/dev/null || break
    sleep 1
  done
  local HOST_RC=99
  if [ -f "$W/ready" ]; then
    HOST_RC=0
    bash "$DIR/guest/nettests.sh" "$W" > "$R/host.txt" 2>&1 || HOST_RC=$?
  else
    echo "not ready after ${i} s" > "$R/host.txt"
  fi
  # s33n reads the host side's exit code from the done file and counts it in
  # its own exit code.
  echo "$HOST_RC" > "$W/done"
  wait "$PID" || true
  cat "$R/host.txt"
  rm -f "$W/disk.img" "$W/efi-vars" "$W/id" "$W/id.pub" "$W/s" "$W/ready" "$W/done" "$W/n.sock"
  rm -rf "$W/share"
  rmdir "$W" 2>/dev/null || echo "left in $W: $(ls -A "$W")"
  echo "s33n mtu=$MTU exit=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1])).get('exit'))" "$R/result.json" 2>/dev/null || echo none) out=$R"
}

for M in $MTUS; do
  one "$M"
done

python3 - "$OUT" $MTUS > "$OUT/net-summary.txt" <<'PY'
import json, os, sys
root, mtus = sys.argv[1], sys.argv[2:]
for m in mtus:
    d = os.path.join(root, "net-" + m)
    try:
        r = json.load(open(os.path.join(d, "result.json")))
    except (OSError, ValueError):
        print("mtu %s: no result.json" % m)
        continue
    print("mtu %s: exit %s (host tests exit %s, every escape failed: %s); shell prompt %.1f s; ssh ready %.1f s; "
          "attachment mtu %s; socket buffers %s/%s"
          % (m, r.get("exit"), r.get("host_tests_exit"), r.get("escape_all_failed"), r.get("shell_prompt_s", -1),
             r.get("ready_s", -1), r.get("attachment_mtu"), r.get("socket_sndbuf"), r.get("socket_rcvbuf")))
    try:
        for line in open(os.path.join(d, "host.txt")):
            print("  " + line.rstrip())
    except OSError:
        print("  no host.txt")
    for k, v in sorted((r.get("escape") or {}).items()):
        print("  %s: exit %s, failed as expected %s" % (k, v.get("exit"), v.get("failed_as_expected")))
    n = r.get("netfwd") or {}
    keys = [k for k in sorted(n) if n[k] and k.startswith(("drop", "rto", "fast", "out_of", "zero", "frame_write",
                                                             "conns", "arp", "tcp_no", "max_frame", "dup_acks"))]
    print("  netfwd: " + ", ".join("%s=%s" % (k, n[k]) for k in keys))
    for note in r.get("notes", []):
        print("  note: " + note)
PY
cat "$OUT/net-summary.txt"
