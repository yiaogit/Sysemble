#!/usr/bin/env bash
# Sysemble env-mode bootstrap smoke test (P2-a1 v3, extended for M0-1).
#
# Runs engine/vm/guest/sysemble-bootstrap inside a debian:trixie arm64 container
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
#
# The bootstrap is run with the non-VM test hooks:
#   SYSEMBLE_BOOTSTRAP_CONTROL_DIR=<temp>
#   SYSEMBLE_BOOTSTRAP_SKIP_MOUNT=1
#   SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL=1
#   SYSEMBLE_BOOTSTRAP_IP_PATTERN='e*'   (the container uses eth0, not en*)
#
# The container runs --privileged only so scenario 5 can mount/umount a tmpfs
# at /work (the C4 "is /work a mount point" branch).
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
PLATFORM="${SYSEMBLE_SMOKE_PLATFORM:-linux/arm64}"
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
  SYSEMBLE_SMOKE_PLATFORM   docker platform (default linux/arm64)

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
    SYSEMBLE_BOOTSTRAP_SKIP_MOUNT=1 \
    SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL=1 \
    SYSEMBLE_BOOTSTRAP_IP_PATTERN='e*' \
    bash "$BOOTSTRAP"
}

export DEBIAN_FRONTEND=noninteractive
log "installing the test dependencies"
if ! apt-get update -qq >/dev/null 2>&1; then
  fail "apt-get update succeeds"
  exit 1
fi
if ! apt-get install -y -qq --no-install-recommends \
  openssh-server openssh-client sudo iproute2 procps passwd ca-certificates >/dev/null 2>&1; then
  fail "apt-get install openssh-server+sudo succeeds"
  exit 1
fi
pass "test dependencies installed"

mkdir -p /run/sshd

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
  if ! docker run --rm --privileged --platform "$PLATFORM" \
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
