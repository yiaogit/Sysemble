#!/bin/bash
# S24: SSH-agent and HTTPS-credential forwarding into one workspace.
# This is the command sequence used for the experiment; it is not a test of
# product code and it changes nothing under the repository.  Run from a macOS
# host with the built CLI/testhost, the existing image and helper.  The
# workspace is removed at the end; D is left only if --keep is given.
set -u
ROOT=$(cd "$(dirname "$0")/../../../.." && pwd)
SP=$ROOT/engine/vm/spikes/s24-credentials
D=${1:-$(mktemp -d /tmp/s24.XXXXXX)}
KEEP=${2:-}
IMG=$ROOT/engine/vm/image/build
REF=$(python3 - "$IMG/sysemble-vm.json" <<'PY'
import json,sys
print(json.load(open(sys.argv[1]))["ref"])
PY
)
CLI=$ROOT/target/debug/sysemble
HOST=$ROOT/target/debug/sysemble-testhost
HELPER=$ROOT/engine/vm/macos/.build/release/sysemble-vm
mkdir -p "$D/home" "$D/repo" "$D/image-root" "$SP/raw"
ln -sfn "$IMG" "$D/image-root/${REF#*:}"
ln -sfn "$IMG" "$D/home/images/${REF#*:}"
export HOME=$D/home SYSEMBLE_HOME=$D/home SYSEMBLE_SESSION=s24
export SYSEMBLE_NO_AUTOSTART=1 SYSEMBLE_TEST_HELPER=$HELPER
export SYSEMBLE_TEST_IMAGE_ROOT=$D/image-root SYSEMBLE_TEST_DEFAULT_IMAGE=$REF
export SYSEMBLE_GUEST_TOOL=$ROOT/target/guest/aarch64/sysemble-guest
export SYSEMBLE_VM_HELPER=$HELPER SYSEMBLE_VM_IMAGE_DIR=$IMG
"$HOST" --home "$SYSEMBLE_HOME" --trust-client-actor >"$D/host.log" 2>&1 &
HOST_PID=$!
trap 'kill "$HOST_PID" 2>/dev/null; [ -n "${AGENT_PID:-}" ] && kill "$AGENT_PID" 2>/dev/null; [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null; [ "$KEEP" = --keep ] || rm -rf "$D"' EXIT
for _ in $(seq 1 600); do grep -q '^ready ' "$D/host.log" && break; sleep .1; done
"$CLI" env up --name s24 --repo "$D/repo" --wait=600
"$CLI" env exec s24 --timeout 20 -- sh -c 'ssh -V; git --version; python3 --version; command -v nc socat ssh-add || true'
H=$(printf s24 | shasum -a 256 | cut -c1-8)
SOCK=/tmp/sysemble-$(id -u)/$H
ssh -S "$SOCK" -O check x

ssh-keygen -t ed25519 -N '' -C s24-test -f "$D/k"
ssh-agent -D -a "$D/agent.sock" >"$D/agent.log" 2>&1 & AGENT_PID=$!
for _ in $(seq 1 100); do [ -S "$D/agent.sock" ] && break; sleep .05; done
SSH_AUTH_SOCK=$D/agent.sock ssh-add - <"$D/k"
rm -f "$D/k"
SSH_AUTH_SOCK=$D/agent.sock ssh-add -l
ssh -S "$SOCK" -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
"$CLI" env exec s24 --timeout 20 -- sh -c 'ls -l /tmp/s24-agent.sock; SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l'
cp "$D/k.pub" "$D/repo/k.pub"
"$CLI" env exec s24 --timeout 20 -- sh -c 'echo s24 >/work/m; SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-keygen -Y sign -f /work/k.pub -n s24 /work/m'
ssh-keygen -Y check-novalidate -n s24 -f "$D/k.pub" -s "$D/repo/m.sig" <"$D/repo/m"
"$CLI" env exec s24 --timeout 60 -- sh -c 'grep -rl --binary-files=without-match "PRIVATE KEY" /home /root /tmp /work /etc 2>/dev/null || true'
ssh -S "$SOCK" -O cancel -R /tmp/s24-agent.sock:$D/agent.sock x
"$CLI" env exec s24 --timeout 20 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l; echo "rc=$?"'
# A cancelled remote forward leaves the socket; delete it before re-forwarding.
"$CLI" env exec s24 --timeout 20 -- sh -c 'rm -f /tmp/s24-agent.sock'
ssh -S "$SOCK" -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
"$CLI" env exec s24 --timeout 20 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l'
ssh -S "$SOCK" -O cancel -R /tmp/s24-agent.sock:$D/agent.sock x

"$CLI" env exec s24 --timeout 30 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l & SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l & wait'
"$CLI" env down s24
"$CLI" env up --name s24 --repo "$D/repo" --wait=600
"$CLI" env exec s24 --timeout 20 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l; echo "rc=$?"'

python3 "$SP/cred_server.py" "$D/cred.sock" >"$D/cred.out" 2>"$D/cred.log" & SERVER_PID=$!
for _ in $(seq 1 100); do [ -S "$D/cred.sock" ] && break; sleep .05; done
ssh -S "$SOCK" -O forward -R /tmp/s24-cred.sock:$D/cred.sock x
cp "$SP/guest_helper.py" "$D/repo/s24-helper"
"$CLI" env exec s24 --timeout 20 -- sh -c 'chmod +x /work/s24-helper; printf "protocol=https\nhost=git.example.test\n\n" | git -c credential.helper=/work/s24-helper credential fill'
"$CLI" env exec s24 --timeout 20 -- sh -c 'printf "protocol=https\nhost=other.example.test\n\n" | GIT_TERMINAL_PROMPT=0 git -c credential.helper=/work/s24-helper credential fill; echo "rc=$?"'
"$CLI" env exec s24 --timeout 30 -- sh -c 'grep -rl --binary-files=without-match s24-fake-token-0123456789 /home /root /tmp /work /etc /var 2>/dev/null || true'
ssh -S "$SOCK" -O cancel -R /tmp/s24-cred.sock:$D/cred.sock x
"$CLI" env exec s24 --timeout 20 -- sh -c 'printf "protocol=https\nhost=git.example.test\n\n" | GIT_TERMINAL_PROMPT=0 git -c credential.helper=/work/s24-helper credential fill; echo "rc=$?"'

"$CLI" env exec s24 --timeout 20 -- env
"$CLI" env exec s24 --timeout 20 --env S24_MARKER=yes -- sh -c 'echo "S24_MARKER=$S24_MARKER"; echo "SSH_AUTH_SOCK=${SSH_AUTH_SOCK:-}"'
for i in 1 2 3 4 5; do
  "$CLI" env exec s24 --timeout 15 -- sh -c 'rm -f /tmp/s24-timing.sock' >/dev/null 2>&1
  t0=$(python3 -c 'import time; print(int(time.time()*1000))')
  ssh -S "$SOCK" -O forward -R /tmp/s24-timing.sock:$D/agent.sock x
  "$CLI" env exec s24 --timeout 20 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-timing.sock ssh-add -l'
  t1=$(python3 -c 'import time; print(int(time.time()*1000))')
  echo "forward_ms=$((t1-t0))"
  ssh -S "$SOCK" -O cancel -R /tmp/s24-timing.sock:$D/agent.sock x
done

"$CLI" env rm s24
kill "$SERVER_PID" "$AGENT_PID" "$HOST_PID" 2>/dev/null
wait "$SERVER_PID" "$AGENT_PID" "$HOST_PID" 2>/dev/null
if [ "$KEEP" != --keep ]; then rm -rf "$D"; fi
