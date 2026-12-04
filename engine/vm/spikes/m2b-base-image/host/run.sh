#!/bin/bash
# Host entry: start a temporary testhost and a 0.4.1 workspace backed by a
# /tmp staging copy; no package is installed in the workspace.
set -eu
ROOT=/Users/yiao/Documents/linux软件设计框架/sysemble
HERE="$ROOT/engine/vm/spikes/m2b-base-image"
STAGE=/tmp/m2b/stage
export SYSEMBLE_HOME=/tmp/m2b/home SYSEMBLE_NO_AUTOSTART=1 SYSEMBLE_SESSION=m2b
export SYSEMBLE_TEST_HELPER="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
export SYSEMBLE_VM_HELPER="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
export SYSEMBLE_VM_IMAGE_DIR="$ROOT/engine/vm/image/build"
export SYSEMBLE_TEST_IMAGE_ROOT=/tmp/m2b/image-root
export SYSEMBLE_TEST_DEFAULT_IMAGE=sysemble-vm:0.4.1
export SYSEMBLE_GUEST_TOOL="$ROOT/target/guest/aarch64/sysemble-guest"
rm -rf "$STAGE"; mkdir -p "$STAGE" /tmp/m2b/home /tmp/m2b/image-root /tmp/m2b/home/images
cp -R "$HERE/scripts" "$HERE/seed" "$STAGE"/
ln -sfn "$ROOT/engine/vm/image/build" /tmp/m2b/image-root/sysemble-vm:0.4.1
ln -sfn "$ROOT/engine/vm/image/build" /tmp/m2b/home/images/sysemble-vm:0.4.1
"$ROOT/target/debug/sysemble-testhost" --home /tmp/m2b/home --trust-client-actor > /tmp/m2b-host.log 2>&1 & HP=$!
for _ in $(seq 1 300); do grep -q '^ready ' /tmp/m2b-host.log && break; sleep .1; done
"$ROOT/target/debug/sysemble" env up --name m2b --repo "$STAGE" --repo-mode rw --cpus 2 --memory-mb 2048 --wait=300 --json > /tmp/m2b-up.json
"$ROOT/target/debug/sysemble" env exec m2b --timeout 900 -- sh -c 'cd /work; sh scripts/check-tools.sh; sh scripts/png-screendump.sh; sh scripts/config-disk-ssh.sh' > /tmp/m2b-run.log 2>&1
RC=$?
kill -TERM "$HP" 2>/dev/null || true
for _ in $(seq 1 100); do kill -0 "$HP" 2>/dev/null || break; sleep .1; done
kill -KILL "$HP" 2>/dev/null || true
exit "$RC"
