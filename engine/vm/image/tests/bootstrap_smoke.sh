#!/usr/bin/env bash
# Sysemble env-mode bootstrap smoke test (P2-a1 v3, M0-1, 0.4.0 M1-3).
#
# Runs engine/vm/guest/sysemble-bootstrap inside a debian:trixie container
# (no VM, no systemd, no virtiofs) against a temporary control directory:
#
#   scenario 1  happy path 501:20:dev -> dev user/gid, authorized_keys 0600,
#               sshd_config.d/sysemble.conf (no CARGO_TARGET_DIR,
#               PerSourcePenalties no), `sshd -t`, `sshd -T`,
#               /etc/sudoers.d/90-sysemble (0440, visudo -c, sudo -n true),
#               host_ed25519.pub, ip.txt, bootstrap.log, ready, no failed
#   scenario 2  idempotent second boot -> same uid/gid, stable host key, ready,
#               sudoers drop-in still one line at 0440, sudo still works
#   scenario 3  start sshd and `ssh dev@127.0.0.1 true` with the generated host
#               key as known_hosts
#   scenario 4  PerSourcePenalties off: 20 unauthorised TCP connections to the
#               container's non-loopback address, then an immediate key login
#               against that address must succeed
#   scenario 5  C4 login directory: ssh pwd / bash -lc pwd stay in /home/dev;
#               bash -lic pwd moves to /work only once /work is a mount point;
#               an interactive login without a command gets /work too
#   scenario 6  existing dev with a different uid -> failed with the contract's
#               "delete this environment's cloned disk and run env up again"
#   scenario 7  uid conflict (uid 1 is Debian's daemon) -> failed, non-zero
#   scenario 8  0:0:root -> failed, non-zero
#   scenario 9  malformed uid_gid (abc) -> failed, non-zero
#   scenario 10 a bad visudo (PATH-injected stub) -> failed, no ready, and the
#               previously installed good drop-in is untouched
#   scenario 11 valid `net` (K6) -> static .network written and validated
#               (Address/Gateway/DNS, DHCP=no, IPv6AcceptRA=no), ip.txt is the
#               static address without the prefix
#   scenario 12 invalid `net` (missing key, unknown key, duplicate key, no
#               prefix, non-IPv4, off-subnet gateway, bad prefix) -> failed,
#               no ready, "invalid net file" reason
#   scenario 13 no `net` -> no static config; a config left by scenario 11 is
#               removed, DHCP/ip.txt path still succeeds, no nft ruleset
#   scenario 14 sysemble.runner=1 -> /run/sysemble-runner.nft generated,
#               `nft -c -f` passes, contains "ip daddr <subnet> accept" and
#               "counter drop", and the table is loaded before sshd
#   scenario 15 runner mode with a failing `mount` and no repo share -> boot
#               succeeds quickly and logs the skip; the same setup without the
#               token tries the repo mount and fails (proves the skip)
#   scenario 16 sysemble.norepo=1 (K5 --no-repo) with a failing `mount`, no
#               repo share -> boot succeeds quickly, logs the skip, generates
#               no runner ruleset, loads no nft table
#   scenario 17 sysemble.egress=off -> host-gateway-only egress, UDP/TCP DNS
#               to the host dropped, loopback accepted, nft -c -f passes
#   scenario 18 egress=off + norepo together -> no wait, egress rules loaded
#   scenario 19 egress=off with an unknown host gateway -> strict loopback-only
#               rules loaded, failed written, no ready
#   scenario 20 runner with an unknown host gateway -> strict loopback-only
#               rules loaded, failed written, no ready
#   scenario 21 a failing nft -> failed, no ready, reason mentions nft -c -f
#   scenario 22 nft -c passes but nft -f fails -> failed, no ready, reason
#               mentions nft -f
#
# The bootstrap is run with the non-VM test hooks:
#   SYSEMBLE_BOOTSTRAP_CONTROL_DIR=<temp>
#   SYSEMBLE_BOOTSTRAP_SKIP_MOUNT=1
#   SYSEMBLE_BOOTSTRAP_SKIP_CONTROL_MOUNT (runner no-repo scenario)
#   SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL=1
#   SYSEMBLE_BOOTSTRAP_IP_PATTERN='eth*' (the container uses eth0, not en*)
#   SYSEMBLE_BOOTSTRAP_CMDLINE_FILE=<temp> (normal / sysemble.runner=1)
#   SYSEMBLE_BOOTSTRAP_NETWORK_DIR=<temp>
#   SYSEMBLE_BOOTSTRAP_RUNNER_NFT_FILE=<temp>
#   SYSEMBLE_BOOTSTRAP_EGRESS_NFT_FILE=<temp>
#   SYSEMBLE_BOOTSTRAP_HOST_GATEWAY=none (force the unknown-host fallback)
#   SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS (2 s in the no-repo scenario)
#
# The container runs --privileged so scenario 5 can mount/umount a tmpfs at
# /work (the C4 "is /work a mount point" branch), scenarios 11/13 can add and
# remove the test address on eth0, and scenarios 14/15 can load/delete the
# nftables table.
#
# Usage: engine/vm/image/tests/bootstrap_smoke.sh [--keep]
#
# Exit codes: 0 all assertions passed, 1 a smoke assertion failed, 2 usage /
# environment error. Every assertion prints SMOKE-PASS or SMOKE-FAIL.

set -uo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)
IMAGE_DIR=$(cd "$SCRIPT_DIR/.." && pwd -P)
REPO_ROOT=$(cd "$IMAGE_DIR/../../.." && pwd -P)
GUEST_DIR="$REPO_ROOT/engine/vm/guest"
BOOTSTRAP="$GUEST_DIR/sysemble-bootstrap"

BASE_IMAGE="${SYSEMBLE_SMOKE_IMAGE:-debian:trixie}"
# The container has the architecture the image has on this host.
case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) DEFAULT_PLATFORM="linux/amd64" ;;
  *) DEFAULT_PLATFORM="linux/arm64" ;;
esac
PLATFORM="${SYSEMBLE_SMOKE_PLATFORM:-$DEFAULT_PLATFORM}"
KEEP=0
WORK_DIR=""

usage() {
  cat <<EOF
Usage: engine/vm/image/tests/bootstrap_smoke.sh [--keep]

Runs the env-mode sysemble-bootstrap smoke test in a $BASE_IMAGE container
($PLATFORM). Needs a reachable Docker daemon and network for apt.

Options:
  --keep     keep the temporary control directory for inspection
  -h, --help show this help and exit 0

Environment:
  SYSEMBLE_SMOKE_IMAGE      base image (default debian:trixie)
  SYSEMBLE_SMOKE_PLATFORM   docker platform (default $DEFAULT_PLATFORM)

Exit codes: 0 all assertions passed, 1 assertion failed, 2 usage/environment.
EOF
}

log() {
  printf 'bootstrap-smoke: %s\n' "$*"
}

die() {
  printf 'bootstrap-smoke: error: %s\n' "$*" >&2
  exit 2
}

cleanup() {
  if [ -n "$WORK_DIR" ] && [ -d "$WORK_DIR" ] && [ "$KEEP" -eq 0 ]; then
    rm -rf "$WORK_DIR"
  fi
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --keep)
        KEEP=1
        shift
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        die "unknown argument: $1"
        ;;
    esac
  done
}

# The in-container half of the smoke test. Kept in a quoted heredoc so the host
# shell never expands the $ variables; it is written into the shared work dir.
write_container_script() {
  cat >"$WORK_DIR/smoke-in-container.sh" <<'CONTAINER_EOF'
#!/usr/bin/env bash
# In-container half of engine/vm/image/tests/bootstrap_smoke.sh.
set -u

BOOTSTRAP=/guest/sysemble-bootstrap
CONTROL=/smoke/control
TESTKEY=/smoke/testkey
NETWORK_DIR=/smoke/network
CMDLINE=/smoke/cmdline
RUNNER_NFT=/smoke/runner.nft
EGRESS_NFT=/smoke/egress.nft
FAILED=0

log() { printf 'smoke: %s\n' "$*"; }
pass() { printf 'SMOKE-PASS  %s\n' "$*"; }
fail() { printf 'SMOKE-FAIL  %s\n' "$*"; FAILED=1; }

check_eq() { # label expected actual
  if [ "$2" = "$3" ]; then
    pass "$1"
  else
    fail "$1 (expected [$2], got [$3])"
  fi
}

check_true() { # label command...
  local label=$1
  shift
  if "$@" >/dev/null 2>&1; then
    pass "$label"
  else
    fail "$label"
  fi
}

run_bootstrap() {
  SYSEMBLE_BOOTSTRAP_CONTROL_DIR="$CONTROL" \
    SYSEMBLE_BOOTSTRAP_SKIP_MOUNT="${SMOKE_SKIP_MOUNT:-1}" \
    SYSEMBLE_BOOTSTRAP_SKIP_CONTROL_MOUNT="${SMOKE_SKIP_CONTROL_MOUNT:-0}" \
    SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL="${SMOKE_SKIP_SYSTEMCTL:-1}" \
    SYSEMBLE_BOOTSTRAP_IP_PATTERN="${SMOKE_IP_PATTERN:-eth*}" \
    SYSEMBLE_BOOTSTRAP_CMDLINE_FILE="$CMDLINE" \
    SYSEMBLE_BOOTSTRAP_NETWORK_DIR="$NETWORK_DIR" \
    SYSEMBLE_BOOTSTRAP_RUNNER_NFT_FILE="$RUNNER_NFT" \
    SYSEMBLE_BOOTSTRAP_EGRESS_NFT_FILE="$EGRESS_NFT" \
    bash "$BOOTSTRAP"
}

export DEBIAN_FRONTEND=noninteractive
log "installing the test dependencies"
if ! apt-get update -qq >/dev/null 2>&1; then
  fail "apt-get update succeeds"
  exit 1
fi
if ! apt-get install -y -qq --no-install-recommends \
  openssh-server openssh-client sudo iproute2 procps passwd ca-certificates nftables iputils-arping >/dev/null 2>&1; then
  fail "apt-get install openssh-server+sudo succeeds"
  exit 1
fi
pass "test dependencies installed"

mkdir -p /run/sshd
mkdir -p "$NETWORK_DIR"
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"

# The real image installs this profile with in-container-build.sh; copy the
# guest source here so scenario 4 can exercise it through a real SSH login.
install -D -m 0644 /guest/sysemble-workdir.sh /etc/profile.d/sysemble-workdir.sh
check_true "login profile is installed 0644" \
  test "$(stat -c %a /etc/profile.d/sysemble-workdir.sh 2>/dev/null)" = "644"

# ---------------------------------------------------------------- scenario 1
log "scenario 1: happy path (501:20:dev)"
printf '501:20:dev\n' >"$CONTROL/uid_gid"
cp "$TESTKEY.pub" "$CONTROL/authorized_keys"
if run_bootstrap; then
  pass "bootstrap happy path exits 0"
else
  fail "bootstrap happy path exits 0"
fi

check_eq "dev uid is 501" "501" "$(id -u dev 2>/dev/null || echo missing)"
check_eq "dev gid is 20" "20" "$(id -g dev 2>/dev/null || echo missing)"
check_eq "dev home is /home/dev" "/home/dev" "$(getent passwd dev 2>/dev/null | cut -d: -f6)"
check_eq "dev shell is /bin/bash" "/bin/bash" "$(getent passwd dev 2>/dev/null | cut -d: -f7)"
check_eq "gid 20 is reused as the dialout group (not renamed)" "dialout" \
  "$(getent group 20 2>/dev/null | cut -d: -f1)"

AUTH=/home/dev/.ssh/authorized_keys
check_true "authorized_keys exists" test -f "$AUTH"
if [ -f "$AUTH" ]; then
  if cmp -s "$AUTH" "$CONTROL/authorized_keys"; then
    pass "authorized_keys content matches the control copy"
  else
    fail "authorized_keys content matches the control copy"
  fi
  check_eq "authorized_keys mode is 600" "600" "$(stat -c %a "$AUTH" 2>/dev/null)"
  check_eq "authorized_keys owner is 501:20" "501:20" "$(stat -c %u:%g "$AUTH" 2>/dev/null)"
fi
check_eq ".ssh mode is 700" "700" "$(stat -c %a /home/dev/.ssh 2>/dev/null)"
check_eq ".ssh owner is 501:20" "501:20" "$(stat -c %u:%g /home/dev/.ssh 2>/dev/null)"

CONF=/etc/ssh/sshd_config.d/sysemble.conf
check_true "sysemble.conf exists" test -f "$CONF"
if [ -f "$CONF" ]; then
  for needle in \
    'AllowUsers dev' \
    'PasswordAuthentication no' \
    'KbdInteractiveAuthentication no' \
    'PermitRootLogin no' \
    'PubkeyAuthentication yes' \
    'Port 22' \
    'PerSourcePenalties no'; do
    if grep -qx "$needle" "$CONF"; then
      pass "sysemble.conf has: $needle"
    else
      fail "sysemble.conf has: $needle"
    fi
  done
  # M0-1 C3.2: the CARGO_TARGET_DIR SetEnv item is gone.
  if grep -q 'CARGO_TARGET_DIR\|^SetEnv' "$CONF" 2>/dev/null; then
    fail "sysemble.conf has no CARGO_TARGET_DIR/SetEnv (got: $(grep 'CARGO_TARGET_DIR\|^SetEnv' "$CONF" 2>/dev/null | head -n 1))"
  else
    pass "sysemble.conf has no CARGO_TARGET_DIR/SetEnv"
  fi
fi
if /usr/sbin/sshd -t >/dev/null 2>&1; then
  pass "sshd -t passes"
else
  fail "sshd -t passes"
fi
# M0-1b: the effective value, not just the line in the drop-in.
if /usr/sbin/sshd -T 2>/dev/null | grep -qx 'persourcepenalties no'; then
  pass "sshd -T reports persourcepenalties no"
else
  fail "sshd -T reports persourcepenalties no (got: $(/usr/sbin/sshd -T 2>/dev/null | grep -i '^persourcepenalties ' | head -n 1))"
fi

# M0-1 C3.1: passwordless sudo for the env user.
SUDOERS=/etc/sudoers.d/90-sysemble
check_true "sudoers drop-in exists" test -f "$SUDOERS"
check_eq "sudoers drop-in mode is 440" "440" "$(stat -c %a "$SUDOERS" 2>/dev/null)"
check_eq "sudoers drop-in content is '<user> ALL=(ALL) NOPASSWD:ALL'" \
  "dev ALL=(ALL) NOPASSWD:ALL" "$(cat "$SUDOERS" 2>/dev/null || true)"
check_eq "sudoers drop-in has exactly one line" "1" \
  "$(wc -l <"$SUDOERS" 2>/dev/null | tr -d '[:space:]')"
check_true "visudo -c accepts the whole sudoers configuration" visudo -c
check_true "dev can run sudo -n true" runuser -u dev -- sudo -n true

check_true "host_ed25519.pub exists" test -s "$CONTROL/host_ed25519.pub"
case "$(cat "$CONTROL/host_ed25519.pub" 2>/dev/null || true)" in
  ssh-ed25519" "*)
    pass "host_ed25519.pub is an ssh-ed25519 key" ;;
  *)
    fail "host_ed25519.pub is an ssh-ed25519 key" ;;
esac
check_true "ready exists" test -f "$CONTROL/ready"
case "$(cat "$CONTROL/ready" 2>/dev/null || true)" in
  [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]Z" "ready)
    pass "ready is '<UTC ISO8601> ready'" ;;
  *)
    fail "ready is '<UTC ISO8601> ready' (got [$(cat "$CONTROL/ready" 2>/dev/null || true)])" ;;
esac
check_true "failed does not exist after success" test ! -e "$CONTROL/failed"
case "$(cat "$CONTROL/ip.txt" 2>/dev/null || true)" in
  [0-9]*.[0-9]*.[0-9]*.[0-9]*)
    pass "ip.txt is an IPv4 address" ;;
  *)
    fail "ip.txt is an IPv4 address" ;;
esac
case "$(cat "$CONTROL/ip.txt" 2>/dev/null || true)" in
  */*)
    fail "ip.txt has no /prefix suffix" ;;
  *)
    pass "ip.txt has no /prefix suffix" ;;
esac
check_true "bootstrap.log exists" test -s "$CONTROL/bootstrap.log"
if grep -q 'sysemble-bootstrap:' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "bootstrap.log uses the sysemble-bootstrap: prefix"
else
  fail "bootstrap.log uses the sysemble-bootstrap: prefix"
fi

# ---------------------------------------------------------------- scenario 2
log "scenario 2: idempotent second run"
HOSTKEY_BEFORE=$(cat "$CONTROL/host_ed25519.pub" 2>/dev/null || true)
if run_bootstrap; then
  pass "bootstrap second run exits 0"
else
  fail "bootstrap second run exits 0"
fi
check_eq "dev uid is still 501 after the second run" "501" "$(id -u dev 2>/dev/null || echo missing)"
check_eq "dev gid is still 20 after the second run" "20" "$(id -g dev 2>/dev/null || echo missing)"
check_true "ready exists after the second run" test -f "$CONTROL/ready"
check_true "failed does not exist after the second run" test ! -e "$CONTROL/failed"
check_eq "the host key is stable across runs" "$HOSTKEY_BEFORE" \
  "$(cat "$CONTROL/host_ed25519.pub" 2>/dev/null || true)"
check_eq "sudoers drop-in is still mode 440 after the second boot" "440" \
  "$(stat -c %a "$SUDOERS" 2>/dev/null)"
check_eq "sudoers drop-in still has exactly one line after the second boot" "1" \
  "$(wc -l <"$SUDOERS" 2>/dev/null | tr -d '[:space:]')"
check_eq "sudoers drop-in content is unchanged after the second boot" \
  "dev ALL=(ALL) NOPASSWD:ALL" "$(cat "$SUDOERS" 2>/dev/null || true)"
check_true "dev can still run sudo -n true after the second boot" \
  runuser -u dev -- sudo -n true

# ---------------------------------------------------------------- scenario 3
log "scenario 3: start sshd and log in with the test key"
/usr/sbin/sshd >/dev/null 2>&1 || true
LISTENING=0
i=0
while [ "$i" -lt 40 ]; do
  if ss -ltn 2>/dev/null | grep -q ':22 '; then
    LISTENING=1
    break
  fi
  sleep 0.5
  i=$((i + 1))
done
check_eq "sshd listens on port 22" "1" "$LISTENING"
printf '127.0.0.1 %s\n' "$(cat "$CONTROL/host_ed25519.pub" 2>/dev/null || true)" >/smoke/known_hosts
if ssh -i "$TESTKEY" -p 22 -o BatchMode=yes -o ConnectTimeout=10 \
  -o UserKnownHostsFile=/smoke/known_hosts -o StrictHostKeyChecking=yes \
  dev@127.0.0.1 true >/dev/null 2>&1; then
  pass "ssh dev@127.0.0.1 true succeeds"
else
  fail "ssh dev@127.0.0.1 true succeeds"
fi
check_eq "ssh whoami is dev" "dev" \
  "$(ssh -i "$TESTKEY" -p 22 -o BatchMode=yes -o ConnectTimeout=10 \
    -o UserKnownHostsFile=/smoke/known_hosts -o StrictHostKeyChecking=yes \
    dev@127.0.0.1 whoami 2>/dev/null || true)"

# SSH_OPTS is intentionally word-split by ssh_run.
# shellcheck disable=SC2086
SSH_OPTS="-i $TESTKEY -p 22 -o BatchMode=yes -o ConnectTimeout=10 -o UserKnownHostsFile=/smoke/known_hosts -o StrictHostKeyChecking=yes"
ssh_run() { ssh $SSH_OPTS dev@127.0.0.1 "$@"; }

# ---------------------------------------------------------------- scenario 4
log "scenario 4: PerSourcePenalties off (20 no-auth connections, then a key login)"
# Use the container's non-loopback address so the test stays meaningful even if
# a future OpenSSH exempts loopback by default: both the burst and the login
# come from this source address, like the host gateway in front of the guest.
TARGET_IP=$(ip -4 -o addr show scope global 2>/dev/null |
  awk 'NR == 1 { print $4 }' | cut -d/ -f1)
case "$TARGET_IP" in
  "" | 127.* | ::1)
    fail "penalty test needs a non-loopback source address (got '${TARGET_IP:-none}')"
    TARGET_IP=127.0.0.1
    ;;
  *)
    pass "penalty test uses the non-loopback address $TARGET_IP"
    ;;
esac
printf '%s %s\n' "$TARGET_IP" \
  "$(cat "$CONTROL/host_ed25519.pub" 2>/dev/null || true)" >>/smoke/known_hosts
BURST_OK=0
i=0
while [ "$i" -lt 20 ]; do
  if timeout 1 bash -c "exec 3<>/dev/tcp/$TARGET_IP/22" 2>/dev/null; then
    BURST_OK=$((BURST_OK + 1))
  fi
  i=$((i + 1))
done
check_eq "20 no-auth connections reached sshd" "20" "$BURST_OK"
if ssh -i "$TESTKEY" -p 22 -o BatchMode=yes -o ConnectTimeout=10 \
  -o UserKnownHostsFile=/smoke/known_hosts -o StrictHostKeyChecking=yes \
  "dev@$TARGET_IP" true >/dev/null 2>&1; then
  pass "key login succeeds immediately after 20 no-auth connections"
else
  fail "key login succeeds immediately after 20 no-auth connections"
fi

# ---------------------------------------------------------------- scenario 5
log "scenario 5: C4 login directory"
check_true "/work is not a mount point before the test" sh -c '! mountpoint -q /work'
check_eq "ssh ... pwd stays in /home/dev" "/home/dev" \
  "$(ssh_run pwd 2>/dev/null || true)"
check_eq "bash -lc pwd stays in /home/dev" "/home/dev" \
  "$(ssh_run 'bash -lc pwd' 2>/dev/null || true)"
check_eq "bash -lic pwd stays put when /work is not a mount point" "/home/dev" \
  "$(ssh_run 'bash -lic pwd' 2>/dev/null || true)"

mount -t tmpfs -o mode=0755 tmpfs /work
check_true "/work is a mount point now" mountpoint -q /work
check_eq "bash -lic pwd cd's to /work when /work is a mount point" "/work" \
  "$(ssh_run 'bash -lic pwd' 2>/dev/null || true)"
check_eq "bash -lc pwd still stays in /home/dev with /work mounted" "/home/dev" \
  "$(ssh_run 'bash -lc pwd' 2>/dev/null || true)"
INTERACTIVE_OUT=$(printf 'pwd\nexit\n' |
  ssh -tt -i "$TESTKEY" -p 22 -o ConnectTimeout=10 \
    -o UserKnownHostsFile=/smoke/known_hosts -o StrictHostKeyChecking=yes \
    dev@127.0.0.1 2>/dev/null | tr -d '\r' || true)
if printf '%s\n' "$INTERACTIVE_OUT" | grep -qx '/work'; then
  pass "an interactive login without a command starts in /work"
else
  fail "an interactive login without a command starts in /work" \
    "ssh output: $(printf '%s' "$INTERACTIVE_OUT" | tr '\n' ' ')"
fi
umount /work
check_true "/work is no longer a mount point after umount" sh -c '! mountpoint -q /work'

# ---------------------------------------------------------------- scenario 6
log "scenario 6: existing dev with a different uid (502:20:dev)"
printf '502:20:dev\n' >"$CONTROL/uid_gid"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "uid/gid mismatch exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "uid/gid mismatch writes failed" test -f "$CONTROL/failed"
check_true "uid/gid mismatch writes no ready" test ! -e "$CONTROL/ready"
if grep -qF "delete this environment's cloned disk and run env up again" "$CONTROL/failed" 2>/dev/null; then
  pass "failed contains the contract's cloned-disk sentence"
else
  fail "failed contains the contract's cloned-disk sentence (got [$(cat "$CONTROL/failed" 2>/dev/null || true)])"
fi

# ---------------------------------------------------------------- scenario 7
log "scenario 7: uid conflict (uid 1 is Debian's daemon)"
printf '1:20:other\n' >"$CONTROL/uid_gid"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "uid conflict exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "uid conflict writes failed" test -f "$CONTROL/failed"
check_true "uid conflict writes no ready" test ! -e "$CONTROL/ready"
if grep -q 'is already used by user' "$CONTROL/failed" 2>/dev/null; then
  pass "failed reason mentions the uid conflict"
else
  fail "failed reason mentions the uid conflict (got [$(cat "$CONTROL/failed" 2>/dev/null || true)])"
fi

# ---------------------------------------------------------------- scenario 8
log "scenario 8: invalid uid_gid 0:0:root"
printf '0:0:root\n' >"$CONTROL/uid_gid"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "0:0:root exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "0:0:root writes failed" test -f "$CONTROL/failed"
check_true "0:0:root writes no ready" test ! -e "$CONTROL/ready"

# ---------------------------------------------------------------- scenario 9
log "scenario 9: malformed uid_gid (abc)"
printf 'abc\n' >"$CONTROL/uid_gid"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "abc exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "abc writes failed" test -f "$CONTROL/failed"
check_true "abc writes no ready" test ! -e "$CONTROL/ready"

# ---------------------------------------------------------------- scenario 10
log "scenario 10: visudo rejects the drop-in (PATH-injected failing stub)"
printf '501:20:dev\n' >"$CONTROL/uid_gid"
mkdir -p /smoke/fakebin
printf '#!/bin/sh\nexit 1\n' >/smoke/fakebin/visudo
chmod 0755 /smoke/fakebin/visudo
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin:$PATH"
  export PATH
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "failing visudo exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "failing visudo writes failed" test -f "$CONTROL/failed"
check_true "failing visudo writes no ready" test ! -e "$CONTROL/ready"
if grep -q 'visudo -cf' "$CONTROL/failed" 2>/dev/null; then
  pass "failed reason mentions visudo -cf"
else
  fail "failed reason mentions visudo -cf (got [$(cat "$CONTROL/failed" 2>/dev/null || true)])"
fi
check_eq "the good sudoers drop-in is untouched after the failed run" \
  "dev ALL=(ALL) NOPASSWD:ALL" "$(cat "$SUDOERS" 2>/dev/null || true)"
check_eq "the good sudoers drop-in is still mode 440" "440" \
  "$(stat -c %a "$SUDOERS" 2>/dev/null)"

# --------------------------------------------------------------- scenario 11
log "scenario 11: static net control file (K6)"
IFACE=$(ip -4 route show default 2>/dev/null | awk '{print $5; exit}')
[ -n "$IFACE" ] || IFACE=$(ip -4 -o addr show scope global 2>/dev/null |
  awk 'NR == 1 { print $2 }' | cut -d@ -f1 | cut -d: -f1)
case "$IFACE" in
  "") fail "static net: cannot determine the container interface" ; IFACE=eth0 ;;
  *) pass "static net: using interface $IFACE" ;;
esac
STATIC_CONF="$NETWORK_DIR/10-sysemble-static.network"
rm -rf "$NETWORK_DIR"
mkdir -p "$NETWORK_DIR"
rm -f "$CONTROL/net" "$CONTROL/ready" "$CONTROL/failed"
check_true "the static test address is not yet on $IFACE" \
  sh -c "! ip -4 -o addr show dev '$IFACE' | grep -q '192.168.64.200/'"
if ip addr add 192.168.64.200/24 dev "$IFACE" 2>/dev/null; then
  pass "added 192.168.64.200/24 to $IFACE for the test"
else
  fail "added 192.168.64.200/24 to $IFACE for the test"
fi
printf 'address=192.168.64.200/24\ngateway=192.168.64.1\ndns=192.168.64.1\n' \
  >"$CONTROL/net"
BOOTSTRAP_RC=0
SYSEMBLE_BOOTSTRAP_NETWORK_APPLY=0 run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "static net boot exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "static net boot writes ready" test -f "$CONTROL/ready"
check_true "static net boot writes no failed" test ! -e "$CONTROL/failed"
check_true "static net boot writes the .network file" test -f "$STATIC_CONF"
check_eq "static .network matches $IFACE" "$IFACE" \
  "$(sed -n 's/^Name=//p' "$STATIC_CONF" 2>/dev/null | head -n 1)"
check_true "static .network Address= line" \
  grep -qx 'Address=192.168.64.200/24' "$STATIC_CONF"
check_true "static .network Gateway= line" \
  grep -qx 'Gateway=192.168.64.1' "$STATIC_CONF"
check_true "static .network DNS= line" grep -qx 'DNS=192.168.64.1' "$STATIC_CONF"
check_true "static .network disables DHCP" grep -qx 'DHCP=no' "$STATIC_CONF"
check_true "static .network disables IPv6 RAs" grep -qx 'IPv6AcceptRA=no' "$STATIC_CONF"
check_true "static .network disables link-local addresses" grep -qx 'LinkLocalAddressing=no' "$STATIC_CONF"
check_eq "ip.txt is the static address (no prefix)" "192.168.64.200" \
  "$(cat "$CONTROL/ip.txt" 2>/dev/null || true)"
check_eq "static config is only the one file" "1" \
  "$(find "$NETWORK_DIR" -maxdepth 1 -name '*.network' | wc -l | tr -d ' ')"
if grep -q 'broadcasting the static address' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "static net broadcasts the configured address"
else
  fail "static net broadcasts the configured address"
fi
ip addr del 192.168.64.200/24 dev "$IFACE" 2>/dev/null || true

# --------------------------------------------------------------- scenario 12
log "scenario 12: invalid net control files (K6)"
run_invalid_net() {
  local label=$1 content=$2 rc=0
  printf '%b' "$content" >"$CONTROL/net"
  rm -f "$CONTROL/ready" "$CONTROL/failed"
  run_bootstrap >/dev/null 2>&1 || rc=$?
  check_true "$label exits non-zero" test "$rc" -ne 0
  check_true "$label writes failed" test -f "$CONTROL/failed"
  check_true "$label writes no ready" test ! -e "$CONTROL/ready"
  if grep -q 'invalid net file' "$CONTROL/failed" 2>/dev/null; then
    pass "$label reports 'invalid net file'"
  else
    fail "$label reports 'invalid net file' (got [$(cat "$CONTROL/failed" 2>/dev/null || true)])"
  fi
}
run_invalid_net "net missing dns" \
  'address=192.168.64.200/24\ngateway=192.168.64.1\n'
run_invalid_net "net with an unknown key" \
  'address=192.168.64.200/24\ngateway=192.168.64.1\ndns=192.168.64.1\nmtu=1500\n'
run_invalid_net "net with a duplicate address" \
  'address=192.168.64.200/24\naddress=192.168.64.201/24\ngateway=192.168.64.1\ndns=192.168.64.1\n'
run_invalid_net "net address without a prefix" \
  'address=192.168.64.200\ngateway=192.168.64.1\ndns=192.168.64.1\n'
run_invalid_net "net address not IPv4" \
  'address=not-an-ip/24\ngateway=192.168.64.1\ndns=192.168.64.1\n'
run_invalid_net "net gateway outside the subnet" \
  'address=192.168.64.200/24\ngateway=192.168.65.1\ndns=192.168.64.1\n'
run_invalid_net "net with an invalid prefix" \
  'address=192.168.64.200/33\ngateway=192.168.64.1\ndns=192.168.64.1\n'
rm -f "$CONTROL/net"

# --------------------------------------------------------------- scenario 13
log "scenario 13: no net keeps DHCP and clears a previous static config"
check_true "the previous static config still exists before the no-net boot" \
  test -f "$STATIC_CONF"
rm -f "$CONTROL/ready" "$CONTROL/failed"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "no-net boot exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "no-net boot writes ready" test -f "$CONTROL/ready"
check_true "no-net boot writes no failed" test ! -e "$CONTROL/failed"
check_true "no-net boot removes the previous static config" test ! -e "$STATIC_CONF"
if grep -qx '192.168.64.200' "$CONTROL/ip.txt" 2>/dev/null; then
  fail "no-net ip.txt is not the static address"
else
  pass "no-net ip.txt is not the static address"
fi
rm -rf "$NETWORK_DIR"
mkdir -p "$NETWORK_DIR"
rm -f "$CONTROL/ready" "$CONTROL/failed"
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "no-net boot on a clean dir exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "no-net boot creates no static config" test ! -e "$STATIC_CONF"
check_true "no runner ruleset without sysemble.runner=1" test ! -e "$RUNNER_NFT"
check_true "no egress ruleset without sysemble.egress=off" test ! -e "$EGRESS_NFT"
if nft list table inet sysemble_egress >/dev/null 2>&1; then
  fail "no egress nft table without sysemble.egress=off"
else
  pass "no egress nft table without sysemble.egress=off"
fi

# --------------------------------------------------------------- scenario 14
log "scenario 14: runner mode writes and loads the nftables rule (K9)"
printf 'console=hvc0 sysemble.mode=env sysemble.runner=1\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$RUNNER_NFT"
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "runner boot exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "runner boot writes ready" test -f "$CONTROL/ready"
check_true "runner boot writes no failed" test ! -e "$CONTROL/failed"
check_true "runner boot writes the ruleset" test -s "$RUNNER_NFT"
if nft -c -f "$RUNNER_NFT" >/dev/null 2>&1; then
  pass "runner ruleset passes nft -c -f"
else
  fail "runner ruleset passes nft -c -f"
fi
if grep -Eq '^[[:space:]]*ip saddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ tcp dport 22 accept$' "$RUNNER_NFT"; then
  pass "runner ruleset accepts host-to-22 only"
else
  fail "runner ruleset accepts host-to-22 only"
fi
if grep -Eq '^[[:space:]]*ip daddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ ct state established,related accept$' "$RUNNER_NFT"; then
  pass "runner ruleset allows established replies to the host"
else
  fail "runner ruleset allows established replies to the host"
fi
if grep -Eq '^[[:space:]]*ip daddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+/[0-9]+ accept$' "$RUNNER_NFT"; then
  fail "runner ruleset has no whole-subnet accept"
else
  pass "runner ruleset has no whole-subnet accept"
fi
if grep -Eq '^[[:space:]]*counter drop$' "$RUNNER_NFT"; then
  pass "runner ruleset drops the remaining traffic"
else
  fail "runner ruleset drops the remaining traffic"
fi
if nft list table inet sysemble_runner 2>/dev/null | grep -q 'drop'; then
  pass "runner ruleset is loaded (nft list table)"
else
  fail "runner ruleset is loaded (nft list table)"
fi
if timeout 4 bash -c 'exec 3<>/dev/tcp/1.1.1.1/80' >/dev/null 2>&1; then
  fail "runner ruleset drops external IP TCP"
else
  pass "runner ruleset drops external IP TCP"
fi
if grep -q 'runner active' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "bootstrap.log records the loaded runner rule"
else
  fail "bootstrap.log records the loaded runner rule"
fi
if grep -q 'runner mode: skipping the repo share' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "runner mode logs the skipped repo share"
else
  fail "runner mode logs the skipped repo share"
fi
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"

# --------------------------------------------------------------- scenario 15
log "scenario 15: runner mode does not wait for a missing repo share"
mkdir -p /smoke/fakebin-mount
printf '#!/bin/sh\nexit 1\n' >/smoke/fakebin-mount/mount
chmod 0755 /smoke/fakebin-mount/mount
printf 'console=hvc0 sysemble.mode=env sysemble.runner=1\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed"
START_SECONDS=$SECONDS
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-mount:$PATH"
  export PATH
  SMOKE_SKIP_MOUNT=0
  SMOKE_SKIP_CONTROL_MOUNT=1
  SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS=2
  export SMOKE_SKIP_MOUNT SMOKE_SKIP_CONTROL_MOUNT SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
ELAPSED=$((SECONDS - START_SECONDS))
check_true "runner without a repo share exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "runner without a repo share writes ready" test -f "$CONTROL/ready"
check_true "runner without a repo share does not wait" test "$ELAPSED" -lt 10
if grep -q 'runner mode: skipping the repo share' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "runner without a repo share logs the skip"
else
  fail "runner without a repo share logs the skip"
fi
nft delete table inet sysemble_runner >/dev/null 2>&1 || true

# The same setup without the token must try the repo mount and fail, proving
# that the runner branch above really skipped it.
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed"
START_SECONDS=$SECONDS
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-mount:$PATH"
  export PATH
  SMOKE_SKIP_MOUNT=0
  SMOKE_SKIP_CONTROL_MOUNT=1
  SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS=2
  export SMOKE_SKIP_MOUNT SMOKE_SKIP_CONTROL_MOUNT SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
ELAPSED=$((SECONDS - START_SECONDS))
check_true "without the runner token the repo mount is attempted" test "$BOOTSTRAP_RC" -ne 0
check_true "without the runner token the attempt finishes under the timeout budget" test "$ELAPSED" -lt 10
if grep -q "timed out after 2s mounting virtiofs tag 'sysemble-repo'" "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "without the runner token the fake mount was really used"
else
  fail "without the runner token the fake mount was really used"
fi

# --------------------------------------------------------------- scenario 16
log "scenario 16: sysemble.norepo=1 skips /work and loads no outbound rule"
printf 'console=hvc0 sysemble.mode=env sysemble.norepo=1\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$RUNNER_NFT"
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
START_SECONDS=$SECONDS
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-mount:$PATH"
  export PATH
  SMOKE_SKIP_MOUNT=0
  SMOKE_SKIP_CONTROL_MOUNT=1
  SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS=2
  export SMOKE_SKIP_MOUNT SMOKE_SKIP_CONTROL_MOUNT SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
ELAPSED=$((SECONDS - START_SECONDS))
check_true "norepo without a repo share exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "norepo without a repo share writes ready" test -f "$CONTROL/ready"
check_true "norepo without a repo share writes no failed" test ! -e "$CONTROL/failed"
check_true "norepo without a repo share does not wait" test "$ELAPSED" -lt 10
check_true "norepo leaves /work as a plain directory" sh -c '! mountpoint -q /work'
if grep -q 'norepo mode: skipping the repo share' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "norepo without a repo share logs the skip"
else
  fail "norepo without a repo share logs the skip"
fi
if grep -q 'runner outbound rule loaded' "$CONTROL/bootstrap.log" 2>/dev/null; then
  fail "norepo loaded no outbound rule"
else
  pass "norepo loaded no outbound rule"
fi
check_true "norepo generated no runner ruleset file" test ! -e "$RUNNER_NFT"
check_true "norepo generated no egress ruleset file" test ! -e "$EGRESS_NFT"
if nft list table inet sysemble_runner >/dev/null 2>&1; then
  fail "norepo loaded no nft table"
else
  pass "norepo loaded no nft table"
fi
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"

# --------------------------------------------------------------- scenario 17
log "scenario 17: sysemble.egress=off (K14/K16)"
printf 'console=hvc0 sysemble.mode=env sysemble.egress=off\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$EGRESS_NFT"
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
BOOTSTRAP_RC=0
run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "egress=off boot exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "egress=off boot writes ready" test -f "$CONTROL/ready"
check_true "egress=off boot writes no failed" test ! -e "$CONTROL/failed"
check_true "egress=off boot writes the ruleset" test -s "$EGRESS_NFT"
if nft -c -f "$EGRESS_NFT" >/dev/null 2>&1; then
  pass "egress=off ruleset passes nft -c -f"
else
  fail "egress=off ruleset passes nft -c -f"
fi
if grep -Eq '^[[:space:]]*ip daddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ udp dport 53 drop$' "$EGRESS_NFT"; then
  pass "egress=off drops UDP DNS to the host"
else
  fail "egress=off drops UDP DNS to the host"
fi
if grep -Eq '^[[:space:]]*ip daddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ tcp dport 53 drop$' "$EGRESS_NFT"; then
  pass "egress=off drops TCP DNS to the host"
else
  fail "egress=off drops TCP DNS to the host"
fi
if grep -Eq '^[[:space:]]*ip daddr [0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ accept$' "$EGRESS_NFT"; then
  pass "egress=off accepts the host gateway"
else
  fail "egress=off accepts the host gateway"
fi
if nft list table inet sysemble_egress 2>/dev/null | grep -q 'drop'; then
  pass "egress=off ruleset is loaded"
else
  fail "egress=off ruleset is loaded"
fi
if timeout 4 bash -c 'exec 3<>/dev/tcp/1.1.1.1/80' >/dev/null 2>&1; then
  fail "egress=off ruleset drops external IP TCP"
else
  pass "egress=off ruleset drops external IP TCP"
fi
if grep -q 'egress=off active' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "bootstrap.log records egress=off"
else
  fail "bootstrap.log records egress=off"
fi
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
rm -f "$EGRESS_NFT"

# --------------------------------------------------------------- scenario 18
log "scenario 18: egress=off + norepo together"
printf 'console=hvc0 sysemble.mode=env sysemble.norepo=1 sysemble.egress=off\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$EGRESS_NFT"
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
START_SECONDS=$SECONDS
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-mount:$PATH"
  export PATH
  SMOKE_SKIP_MOUNT=0
  SMOKE_SKIP_CONTROL_MOUNT=1
  SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS=2
  export SMOKE_SKIP_MOUNT SMOKE_SKIP_CONTROL_MOUNT SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
ELAPSED=$((SECONDS - START_SECONDS))
check_true "egress=off+norepo exits 0" test "$BOOTSTRAP_RC" -eq 0
check_true "egress=off+norepo writes ready" test -f "$CONTROL/ready"
check_true "egress=off+norepo does not wait" test "$ELAPSED" -lt 10
if grep -q 'norepo mode: skipping the repo share' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "egress=off+norepo still skips the repo share"
else
  fail "egress=off+norepo still skips the repo share"
fi
if grep -q 'egress=off active' "$CONTROL/bootstrap.log" 2>/dev/null; then
  pass "egress=off+norepo still loads egress rules"
else
  fail "egress=off+norepo still loads egress rules"
fi
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
rm -f "$EGRESS_NFT"

# --------------------------------------------------------------- scenario 19
log "scenario 19: egress=off with an unknown host gateway uses strict rules"
printf 'console=hvc0 sysemble.mode=env sysemble.egress=off\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$EGRESS_NFT"
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
BOOTSTRAP_RC=0
SYSEMBLE_BOOTSTRAP_HOST_GATEWAY=none run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "egress=off unknown host exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "egress=off unknown host writes failed" test -f "$CONTROL/failed"
check_true "egress=off unknown host writes no ready" test ! -e "$CONTROL/ready"
check_true "egress=off unknown host still writes strict rules" test -s "$EGRESS_NFT"
if grep -q 'ip daddr' "$EGRESS_NFT"; then
  fail "egress=off unknown host has no host accept"
else
  pass "egress=off unknown host has no host accept"
fi
if grep -q 'oifname "lo" accept' "$EGRESS_NFT"; then
  pass "egress=off unknown host keeps loopback"
else
  fail "egress=off unknown host keeps loopback"
fi
if nft list table inet sysemble_egress 2>/dev/null | grep -q 'drop'; then
  pass "egress=off unknown host loaded strict rules"
else
  fail "egress=off unknown host loaded strict rules"
fi
nft delete table inet sysemble_egress >/dev/null 2>&1 || true
rm -f "$EGRESS_NFT"

# --------------------------------------------------------------- scenario 20
log "scenario 20: runner with an unknown host gateway uses strict rules"
printf 'console=hvc0 sysemble.mode=env sysemble.runner=1\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$RUNNER_NFT"
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
BOOTSTRAP_RC=0
SYSEMBLE_BOOTSTRAP_HOST_GATEWAY=none run_bootstrap >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "runner unknown host exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "runner unknown host writes failed" test -f "$CONTROL/failed"
check_true "runner unknown host writes no ready" test ! -e "$CONTROL/ready"
check_true "runner unknown host still writes strict rules" test -s "$RUNNER_NFT"
if grep -Eq '^[[:space:]]*ip (saddr|daddr) ' "$RUNNER_NFT"; then
  fail "runner unknown host has no host address rules"
else
  pass "runner unknown host has no host address rules"
fi
if nft list table inet sysemble_runner 2>/dev/null | grep -q 'drop'; then
  pass "runner unknown host loaded strict rules"
else
  fail "runner unknown host loaded strict rules"
fi
nft delete table inet sysemble_runner >/dev/null 2>&1 || true
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"

# --------------------------------------------------------------- scenario 21
log "scenario 21: an nft load failure fails the bootstrap"
mkdir -p /smoke/fakebin-nft
printf '#!/bin/sh\nexit 1\n' >/smoke/fakebin-nft/nft
chmod 0755 /smoke/fakebin-nft/nft
printf 'console=hvc0 sysemble.mode=env sysemble.egress=off\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$EGRESS_NFT"
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-nft:$PATH"
  export PATH
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "failing nft exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "failing nft writes failed" test -f "$CONTROL/failed"
check_true "failing nft writes no ready" test ! -e "$CONTROL/ready"
if grep -q 'nft -c -f' "$CONTROL/failed" 2>/dev/null; then
  pass "failing nft reason mentions nft -c -f"
else
  fail "failing nft reason mentions nft -c -f"
fi
rm -f "$EGRESS_NFT"

# --------------------------------------------------------------- scenario 22
log "scenario 22: an nft -f load failure (after a passing nft -c) fails the bootstrap"
mkdir -p /smoke/fakebin-nft-load
printf '#!/bin/sh\ncase "$1" in\n  -c) exit 0 ;;\n  -f) exit 1 ;;\n  *) exit 0 ;;\nesac\n' \
  >/smoke/fakebin-nft-load/nft
chmod 0755 /smoke/fakebin-nft-load/nft
printf 'console=hvc0 sysemble.mode=env sysemble.egress=off\n' >"$CMDLINE"
rm -f "$CONTROL/ready" "$CONTROL/failed" "$CONTROL/bootstrap.log" "$EGRESS_NFT"
BOOTSTRAP_RC=0
(
  PATH="/smoke/fakebin-nft-load:$PATH"
  export PATH
  run_bootstrap
) >/dev/null 2>&1 || BOOTSTRAP_RC=$?
check_true "failing nft -f exits non-zero" test "$BOOTSTRAP_RC" -ne 0
check_true "failing nft -f writes failed" test -f "$CONTROL/failed"
check_true "failing nft -f writes no ready" test ! -e "$CONTROL/ready"
if grep -q 'nft -f' "$CONTROL/failed" 2>/dev/null; then
  pass "failing nft -f reason mentions nft -f"
else
  fail "failing nft -f reason mentions nft -f"
fi
rm -f "$EGRESS_NFT"
printf 'console=hvc0 sysemble.mode=env\n' >"$CMDLINE"

if [ "$FAILED" -ne 0 ]; then
  log "FAILED"
  exit 1
fi
log "all assertions passed"
exit 0
CONTAINER_EOF
}

main() {
  parse_args "$@"

  [ -f "$BOOTSTRAP" ] || die "bootstrap not found: $BOOTSTRAP"
  command -v docker >/dev/null 2>&1 ||
    die "docker CLI not found on PATH (start Docker Desktop and retry)"
  docker info >/dev/null 2>&1 ||
    die "docker daemon is not reachable (start Docker Desktop and retry)"
  command -v ssh-keygen >/dev/null 2>&1 ||
    die "ssh-keygen not found on the host"

  WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-bootstrap-smoke.XXXXXX") ||
    die "cannot create a temporary directory"
  trap cleanup EXIT

  mkdir -p "$WORK_DIR/control" || die "cannot create $WORK_DIR/control"
  log "workspace: $WORK_DIR"
  ssh-keygen -q -t ed25519 -N "" -C "sysemble-smoke" -f "$WORK_DIR/testkey" ||
    die "ssh-keygen could not generate the test key"
  printf '501:20:dev\n' >"$WORK_DIR/control/uid_gid" ||
    die "cannot write the test uid_gid"
  cp "$WORK_DIR/testkey.pub" "$WORK_DIR/control/authorized_keys" ||
    die "cannot write the test authorized_keys"

  write_container_script

  log "running $BASE_IMAGE ($PLATFORM) container"
  # --privileged only lets scenario 4 mount/umount a tmpfs at /work.
  # The bridge network is Docker's default; podman without root needs to be told,
  # or the container's interface carries the host's name instead of eth0.
  if ! docker run --rm --privileged --network bridge --platform "$PLATFORM" \
    -v "$GUEST_DIR":/guest:ro \
    -v "$WORK_DIR":/smoke \
    "$BASE_IMAGE" \
    bash /smoke/smoke-in-container.sh; then
    log "container smoke test FAILED"
    exit 1
  fi
  log "container smoke test PASSED"
  exit 0
}

main "$@"
