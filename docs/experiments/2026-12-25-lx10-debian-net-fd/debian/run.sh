#!/bin/bash
# run.sh <log name> <podman options> -- <control_test.py arguments>
# One machine at a time: the whole container runs under the lock.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
log="$here/$1.txt"; shift
options=()
while [ "$1" != "--" ]; do options+=("$1"); shift; done
shift
mkdir -p "$here/state"
status=0
flock /run/user/1000/sysemble-vm.lock timeout 1500 podman run --rm --init \
    --name sysemble-debian-trial --device /dev/kvm --userns=keep-id --user 1000:1000 \
    -v "$repo:$repo" -w "$repo/engine/vm/linux" \
    -e SYSEMBLE_VM_HELPER="$here/sysemble-vm" -e SYSEMBLE_VM_IMAGE_DIR="$repo/engine/vm/image/build" \
    -e SYSEMBLE_VM_TEST_DIR="$here/state" -e SYSEMBLE_VM_LOCK=/tmp/inner.lock -e PYTHONDONTWRITEBYTECODE=1 \
    "${options[@]}" localhost/sysemble-debian-trial python3 tests/control_test.py "$@" >"$log" 2>&1 || status=$?
echo "rc=$status" >>"$log"
