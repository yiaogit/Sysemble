#!/usr/bin/env bash
# Real-VM end-to-end checks for `sysemble env` (M0-4).
#
#   bash tools/e2e/env_real.sh [--sysemble <binary>] [--helper <binary>]
#                              [--image-dir <dir>] [--keep]
#
# The script never builds the CLI, the helper, or the image. It boots at most one
# VM at a time (2048 MiB), uses its own state root under /tmp/sysemble-e2e-*,
# and always stops the VM and removes its temporary tree, unless --keep was
# given and a check failed.
#
# Hosts that cannot run Virtualization.framework (non-arm64 macOS, unsupported
# or unsigned helper, missing image) print SKIP + reason and exit 0, so a git
# hook does not block pushes from other machines.
set -u
set -o pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
SYSEMBLE="$ROOT/target/debug/sysemble"
HELPER="$ROOT/engine/vm/macos/.build/release/sysemble-vm"
IMAGE_DIR="$ROOT/engine/vm/image/build"
KEEP=0

PASS=0
FAIL=0
ENV_JSON=""
HOST=""
PORT=""
USER=""
KEY=""
KNOWN_HOSTS=""
STATE_ROOT=""
TMP_ROOT=""
IMAGE_SHA=""
FIRST_IP=""
FIRST_MAC=""
DISK_INODE=""

usage() {
  cat <<'EOF'
Usage: bash tools/e2e/env_real.sh [options]

  --sysemble <path>   sysemble CLI binary (default: target/debug/sysemble)
  --helper <path>     sysemble-vm helper (default: engine/vm/macos/.build/release/sysemble-vm)
  --image-dir <dir>   image directory (default: engine/vm/image/build)
  --keep              keep the temporary tree instead of deleting it
  -h, --help          show this help

The script does not build the CLI, helper, or image. It may build the small
ssh_exec test driver via cargo if target/debug/examples/ssh_exec is absent.
On unsupported hosts it prints SKIP and exits 0.
EOF
}

die() {
  echo "error: $*" >&2
  exit 2
}

skip() {
  echo "SKIP $*"
  exit 0
}

pass() {
  PASS=$((PASS + 1))
  printf 'PASS %s %s\n' "$1" "$2"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL %s %s\n' "$1" "$2"
  if [ "$#" -ge 3 ] && [ -n "$3" ]; then
    printf '%s\n' "$3" | sed 's/^/    /'
  fi
}

summary() {
  printf '\nSUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
}

trim() {
  printf '%s' "$1" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//'
}

our_helpers() {
  [ -n "$STATE_ROOT" ] || return 0
  pgrep -f -- "state-dir $STATE_ROOT/dev" 2>/dev/null || true
}

kill_our_helpers() {
  [ -n "$STATE_ROOT" ] || return 1
  local pids
  pids=$(our_helpers)
  [ -n "$pids" ] || return 0
  local pid
  for pid in $pids; do
    kill -TERM "$pid" 2>/dev/null || true
  done
  local deadline
  deadline=$(( $(date +%s) + 5 ))
  while [ "$(date +%s)" -lt "$deadline" ]; do
    pids=$(our_helpers)
    [ -n "$pids" ] || return 0
    sleep 0.2
  done
  for pid in $pids; do
    kill -KILL "$pid" 2>/dev/null || true
  done
  return 0
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  set +u +e
  if [ -n "$STATE_ROOT" ] && [ -f "$STATE_ROOT/dev/env.json" ]; then
    SYSEMBLE_ENVS_DIR="$STATE_ROOT" SYSEMBLE_VM_HELPER="$HELPER" \
      "$SYSEMBLE" env down --name dev --json >/dev/null 2>&1 || true
  fi
  kill_our_helpers
  if [ "$KEEP" -eq 1 ] && [ -n "$TMP_ROOT" ]; then
    echo "KEEP: left temporary tree at $TMP_ROOT" >&2
  elif [ -n "$TMP_ROOT" ]; then
    rm -rf "$TMP_ROOT"
  fi
  exit "$rc"
}
trap cleanup EXIT INT TERM

while [ "$#" -gt 0 ]; do
  case "$1" in
    --sysemble)
      [ "$#" -ge 2 ] || die "--sysemble requires a value"
      SYSEMBLE=$2; shift 2 ;;
    --helper)
      [ "$#" -ge 2 ] || die "--helper requires a value"
      HELPER=$2; shift 2 ;;
    --image-dir)
      [ "$#" -ge 2 ] || die "--image-dir requires a value"
      IMAGE_DIR=$2; shift 2 ;;
    --keep)
      KEEP=1; shift ;;
    -h|--help)
      usage; exit 0 ;;
    *)
      die "unknown option: $1 (try --help)" ;;
  esac
done

# ---------------------------------------------------------------------------
# Host and artifact preconditions
# ---------------------------------------------------------------------------

[ "$(uname -s)" = "Darwin" ] || skip "not macOS"
[ "$(uname -m)" = "arm64" ] || skip "not Apple Silicon (uname -m = $(uname -m))"
command -v jq >/dev/null 2>&1 || die "jq is required (brew install jq)"

[ -x "$SYSEMBLE" ] || die "sysemble binary not found at $SYSEMBLE; build it with: cargo build -p sysemble-cli"
[ -x "$HELPER" ] || die "helper not found at $HELPER; build it with: bash engine/vm/macos/build.sh"
[ -d "$IMAGE_DIR" ] || skip "image directory not found: $IMAGE_DIR"
for file in disk.img vmlinuz initrd.img sysemble-vm.json; do
  [ -f "$IMAGE_DIR/$file" ] || skip "image is incomplete: missing $IMAGE_DIR/$file"
done
IMAGE_SHA=$(jq -r '.disk.sha256 // empty' "$IMAGE_DIR/sysemble-vm.json" 2>/dev/null || true)
[ -n "$IMAGE_SHA" ] || skip "image manifest has no disk.sha256: $IMAGE_DIR/sysemble-vm.json"

TMP_ROOT=$(mktemp -d /tmp/sysemble-e2e-XXXXXX) || die "cannot create /tmp/sysemble-e2e-*"
STATE_ROOT="$TMP_ROOT/state"
mkdir -p "$STATE_ROOT"

PROBE_JSON="$TMP_ROOT/probe.json"
if ! "$HELPER" probe --json >"$PROBE_JSON" 2>"$TMP_ROOT/probe.err"; then
  skip "helper probe failed: $(head -n 2 "$TMP_ROOT/probe.err" | tr '\n' ' ')"
fi
SUPPORTED=$(jq -r '.supported' "$PROBE_JSON" 2>/dev/null || echo unknown)
ENTITLED=$(jq -r '.entitled' "$PROBE_JSON" 2>/dev/null || echo false)
if [ "$SUPPORTED" != "true" ] || [ "$ENTITLED" != "true" ]; then
  skip "Virtualization.framework unavailable (supported=$SUPPORTED entitled=$ENTITLED): $(jq -r '.reason // empty' "$PROBE_JSON" 2>/dev/null)"
fi

export SYSEMBLE_ENVS_DIR="$STATE_ROOT"
export SYSEMBLE_VM_HELPER="$HELPER"

REPO="$TMP_ROOT/repo"
cp -R "$ROOT/examples/env-basic" "$REPO" || die "cannot copy examples/env-basic"
# Keep the real-VM checks inside the stated resource budget.
cat >>"$REPO/env.yaml" <<'EOF'

resources:
  memory_mb: 2048
EOF
ENV_FILE="$REPO/env.yaml"
ENV_NAME=dev
STATE_DIR="$STATE_ROOT/$ENV_NAME"
ENV_JSON="$TMP_ROOT/env.json"

# A fixed MAC keeps the host ARP cache valid across back-to-back E2E runs: the
# script deliberately starts each run with a fresh state root, so without this
# the second run would use a new random MAC for the same DHCP address and the
# stale ARP entry would black-hole SSH until it aged out. Product code still
# generates a random MAC for a genuinely new environment; this is a test seed.
E2E_MAC="02:e2:e0:00:00:01"
mkdir -p "$STATE_DIR"
jq -n --arg mac "$E2E_MAC" --arg sha "$IMAGE_SHA" --arg state_dir "$STATE_DIR" '{
  apiVersion: "sysemble/env/v1",
  name: "dev",
  id: "dev-e2e000",
  state: "stopped",
  runtime: "vm",
  spec: null,
  spec_sha256: null,
  env_file: "",
  env_sha256: "",
  repo: {host: "", guest: "/work", access: "rw", host_uid: 0, host_gid: 0},
  image: "sysemble-vm:0.3.0",
  image_dir: "",
  mac: $mac,
  base: {ref: "sysemble-vm:0.3.0", disk_sha256: $sha},
  ssh: {host: "", port: 22, user: "dev", key: "", known_hosts: "", command: ""},
  helper_pid: null,
  boot_id: null,
  started_at: null,
  state_dir: $state_dir,
  warnings: []
}' >"$STATE_DIR/env.json"

echo "sysemble: $SYSEMBLE"
echo "helper:   $HELPER"
echo "image:    $IMAGE_DIR"
echo "state:    $STATE_ROOT"
echo

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

sys() {
  "$SYSEMBLE" "$@"
}

load_conn() {
  HOST=$(jq -r '.ssh.host' "$ENV_JSON")
  PORT=$(jq -r '.ssh.port' "$ENV_JSON")
  USER=$(jq -r '.ssh.user' "$ENV_JSON")
  KEY=$(jq -r '.ssh.key' "$ENV_JSON")
  KNOWN_HOSTS=$(jq -r '.ssh.known_hosts' "$ENV_JSON")
}

guest() {
  # One remote shell command string; stdout is returned, stderr is written to
  # $TMP_ROOT/ssh.err for failure evidence. A 30 s watchdog bounds remote
  # commands too, not just the TCP connect.
  ssh -i "$KEY" \
    -o BatchMode=yes \
    -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o ConnectTimeout=10 \
    -p "$PORT" "$USER@$HOST" -- "$1" >"$TMP_ROOT/ssh.out" 2>"$TMP_ROOT/ssh.err" &
  local ssh_pid=$!
  local deadline
  deadline=$(( $(date +%s) + 30 ))
  while kill -0 "$ssh_pid" 2>/dev/null; do
    if [ "$(date +%s)" -ge "$deadline" ]; then
      kill -TERM "$ssh_pid" 2>/dev/null || true
      sleep 1
      kill -KILL "$ssh_pid" 2>/dev/null || true
      wait "$ssh_pid" 2>/dev/null || true
      return 124
    fi
    sleep 0.1
  done
  wait "$ssh_pid" 2>/dev/null
  local rc=$?
  cat "$TMP_ROOT/ssh.out"
  return "$rc"
}

guest_stdout() {
  guest "$1"
}

host_uid=$(id -u)
host_gid=$(id -g)
host_user=$(id -un)

find_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    command -v cargo
    return 0
  fi
  if [ -x "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" ]; then
    printf '%s\n' "${CARGO_HOME:-$HOME/.cargo}/bin/cargo"
    return 0
  fi
  if [ -x "$HOME/.cargo/bin/cargo" ]; then
    printf '%s\n' "$HOME/.cargo/bin/cargo"
    return 0
  fi
  return 1
}

# The P2-b CLI does not expose `exec`; use the sysemble-env example when it is
# already built, otherwise let cargo build/run it. This is the only build the
# script may trigger and it is only the test driver, not the product.
SSH_EXEC_BIN="$ROOT/target/debug/examples/ssh_exec"
SSH_EXEC=()
if [ -x "$SSH_EXEC_BIN" ]; then
  SSH_EXEC=("$SSH_EXEC_BIN")
elif CARGO_BIN=$(find_cargo); then
  SSH_EXEC=("$CARGO_BIN" run -q -p sysemble-env --example ssh_exec --)
fi

ssh_exec_cmd() {
  "${SSH_EXEC[@]}" \
    --host "$HOST" --port "$PORT" --user "$USER" \
    --key "$KEY" --known-hosts "$KNOWN_HOSTS" "$@"
}

# ---------------------------------------------------------------------------
# E01 up
# ---------------------------------------------------------------------------

up_start=$(date +%s)
if sys env up --env "$ENV_FILE" --image-dir "$IMAGE_DIR" --timeout 300 --json \
  >"$TMP_ROOT/e01.out" 2>"$TMP_ROOT/e01.err"; then
  up_seconds=$(( $(date +%s) - up_start ))
  cp "$TMP_ROOT/e01.out" "$ENV_JSON"
  load_conn
  FIRST_IP=$HOST
  FIRST_MAC=$(jq -r '.mac' "$ENV_JSON")
  pass E01 "env up reached SSH in ${up_seconds}s"
else
  rc=$?
  fail E01 "env up failed (rc=$rc)" "$(cat "$TMP_ROOT/e01.err")"
  summary
  exit 1
fi

# ---------------------------------------------------------------------------
# E02 status --json
# ---------------------------------------------------------------------------

if sys env status --name "$ENV_NAME" --json >"$TMP_ROOT/e02.out" 2>"$TMP_ROOT/e02.err"; then
  cp "$TMP_ROOT/e02.out" "$ENV_JSON"
  load_conn
  if jq -e --arg sha "$IMAGE_SHA" '
      .state == "running"
      and (.mac | type == "string" and test("^02:([0-9a-f]{2}:){4}[0-9a-f]{2}$"))
      and (.base.ref == "sysemble-vm:0.3.0")
      and (.base.disk_sha256 == $sha)
      and (.boot_id | type == "string" and length > 0)
      and (.spec == null)
      and (has("ports") | not)
      and (has("profile") | not)
    ' "$ENV_JSON" >/dev/null 2>&1; then
    pass E02 "status --json has mac/base/boot_id, no ports/profile; state=running"
  else
    fail E02 "status JSON does not match C6" "$(cat "$ENV_JSON")"
  fi
else
  fail E02 "env status failed (rc=$?)" "$(cat "$TMP_ROOT/e02.err")"
fi

# ---------------------------------------------------------------------------
# E03 C4 login directory table
# ---------------------------------------------------------------------------

pwd_plain=$(trim "$(guest_stdout 'pwd' 2>/dev/null || true)")
pwd_login=$(trim "$(guest_stdout 'bash -lc pwd' 2>/dev/null || true)")
pwd_interactive=$(trim "$(guest_stdout 'bash -lic pwd' 2>/dev/null || true)")
# C4's fourth row: a login shell with no command must land in /work. Send
# `pwd; exit` through a pty and match the exact line after stripping CR.
pwd_login_pty=$(printf 'pwd\nexit\n' | ssh -tt -i "$KEY" \
  -o BatchMode=yes \
  -o IdentitiesOnly=yes \
  -o StrictHostKeyChecking=yes \
  -o UserKnownHostsFile="$KNOWN_HOSTS" \
  -o ConnectTimeout=10 \
  -p "$PORT" "$USER@$HOST" 2>/dev/null \
  | tr -d '\r' | grep -x '/work' | head -n 1 || true)
if [ "$pwd_plain" = "/home/dev" ] && [ "$pwd_login" = "/home/dev" ] \
  && [ "$pwd_interactive" = "/work" ] && [ "$pwd_login_pty" = "/work" ]; then
  pass E03 "pwd=/home/dev, bash -lc=/home/dev, bash -lic=/work, interactive login=/work"
else
  fail E03 "C4 login directory table mismatch" \
    "pwd=[$pwd_plain] bash -lc=[$pwd_login] bash -lic=[$pwd_interactive] interactive-login=[$pwd_login_pty] stderr=$(cat "$TMP_ROOT/ssh.err" 2>/dev/null)"
fi

# ---------------------------------------------------------------------------
# E04 identity mapping
# ---------------------------------------------------------------------------

who=$(trim "$(guest_stdout 'id -un' 2>/dev/null || true)")
guest_uid=$(trim "$(guest_stdout 'id -u' 2>/dev/null || true)")
guest_gid=$(trim "$(guest_stdout 'id -g' 2>/dev/null || true)")
if [ "$who" = "dev" ] && [ "$guest_uid" = "$host_uid" ] && [ "$guest_gid" = "$host_gid" ]; then
  pass E04 "whoami=dev, id -u=$guest_uid, id -g=$guest_gid (host $host_uid/$host_gid)"
else
  fail E04 "guest identity does not match the host user" \
    "whoami=[$who] uid=[$guest_uid] gid=[$guest_gid] host=$host_uid/$host_gid"
fi

# ---------------------------------------------------------------------------
# E05 virtiofs ownership in both directions
# ---------------------------------------------------------------------------

echo "host-owned" >"$REPO/host-owned.txt"
guest_owner=$(trim "$(guest_stdout "stat -c '%U' /work/host-owned.txt" 2>/dev/null || true)")
guest_stdout 'touch /work/guest-owned.txt' >/dev/null 2>&1 || true
host_owner=""
if [ -e "$REPO/guest-owned.txt" ]; then
  host_owner=$(stat -f '%Su' "$REPO/guest-owned.txt")
fi
if [ "$guest_owner" = "dev" ] && [ "$host_owner" = "$host_user" ]; then
  pass E05 "host file -> dev in guest; guest /work file -> $host_user on host"
else
  fail E05 "virtiofs ownership does not round-trip" \
    "guest sees host-owned.txt owner=[$guest_owner] (want dev); host sees guest-owned.txt owner=[$host_owner] (want $host_user)"
fi

# ---------------------------------------------------------------------------
# E06 sudo
# ---------------------------------------------------------------------------

sudo_ok=1
guest_stdout 'sudo -n true' >/dev/null 2>&1 || sudo_ok=0
sudo_uid=$(trim "$(guest_stdout 'sudo -n id -u' 2>/dev/null || true)")
if [ "$sudo_ok" -eq 1 ] && [ "$sudo_uid" = "0" ]; then
  pass E06 "sudo -n true works and sudo -n id -u is 0"
else
  fail E06 "passwordless sudo is not working" \
    "sudo -n true rc=$sudo_ok, sudo -n id -u=[$sudo_uid] stderr=$(cat "$TMP_ROOT/ssh.err" 2>/dev/null)"
fi

# ---------------------------------------------------------------------------
# E07/E08 no persistent sysemble process and no toolchain
# ---------------------------------------------------------------------------

sysemble_procs=""
if guest_stdout 'command -v pgrep >/dev/null 2>&1 && pgrep -a sysemble || true' \
  >"$TMP_ROOT/e07.out" 2>/dev/null; then
  sysemble_procs=$(trim "$(cat "$TMP_ROOT/e07.out")")
else
  sysemble_procs=$(trim "$(guest_stdout 'ps -eo args | grep -v grep | grep -w sysemble || true' 2>/dev/null || true)")
fi
if [ -z "$sysemble_procs" ]; then
  pass E07 "no persistent sysemble process in the guest"
else
  fail E07 "guest has a persistent sysemble process" "$sysemble_procs"
fi

toolchain=""
for tool in rustc cargo cc gcc; do
  found=$(trim "$(guest_stdout "command -v $tool" 2>/dev/null || true)")
  [ -z "$found" ] || toolchain="$toolchain $tool=$found"
done
if [ -z "$toolchain" ]; then
  pass E08 "no rustc, cargo, cc, or gcc in the guest"
else
  fail E08 "guest image unexpectedly contains a compiler toolchain" "$toolchain"
fi

# ---------------------------------------------------------------------------
# E09 examples/env-basic/hello.sh
# ---------------------------------------------------------------------------

hello=$(guest_stdout 'bash /work/hello.sh' 2>"$TMP_ROOT/e09.err" || true)
if printf '%s\n' "$hello" | grep -q '^hostname:' \
  && printf '%s\n' "$hello" | grep -q '^user:.*dev' \
  && printf '%s\n' "$hello" | grep -q '^/work:.*writable'; then
  pass E09 "bash /work/hello.sh reports hostname, dev, and writable /work"
else
  fail E09 "hello.sh output is not as documented" \
    "stdout=[$hello] stderr=$(cat "$TMP_ROOT/e09.err" 2>/dev/null) ssh-stderr=$(cat "$TMP_ROOT/ssh.err" 2>/dev/null)"
fi

# ---------------------------------------------------------------------------
# E10 L8 timeout: ignore TERM, local timeout 2 s, remote process must die
# ---------------------------------------------------------------------------

e10_ok=0
e10_detail=""
if [ "${#SSH_EXEC[@]}" -eq 0 ]; then
  e10_detail="cannot run SshExecBackend: neither $SSH_EXEC_BIN nor cargo is available"
else
  # The marker proves the remote command actually started. Without it a
  # connection-level timeout would also return 4 and leave no process, which
  # would be a false pass.
  e10_marker="/tmp/sysemble-e2e-e10-$$-$RANDOM"
  e10_start=$(date +%s)
  ssh_exec_cmd --timeout-secs 2 -- sh -c "trap \"\" TERM; touch $e10_marker; exec sleep 300" \
    >"$TMP_ROOT/e10.out" 2>"$TMP_ROOT/e10.err"
  e10_rc=$?
  e10_elapsed=$(( $(date +%s) - e10_start ))
  e10_marker_seen=$(trim "$(guest_stdout "test -f $e10_marker && echo present || echo missing" 2>/dev/null || true)")
  sleep 5
  e10_left=$(guest_stdout 'pgrep -a -x sleep || true' 2>/dev/null || true)
  e10_left=$(printf '%s\n' "$e10_left" | grep ' 300' || true)
  if [ "$e10_rc" -eq 4 ] && [ "$e10_elapsed" -le 10 ] \
    && [ "$e10_marker_seen" = "present" ] && [ -z "$e10_left" ]; then
    e10_ok=1
  else
    e10_detail="rc=$e10_rc elapsed=${e10_elapsed}s marker=[$e10_marker_seen] leftovers=[$e10_left] stderr=$(tail -n 5 "$TMP_ROOT/e10.err")"
  fi
fi
if [ "$e10_ok" -eq 1 ]; then
  pass E10 "local timeout returned 4 in ${e10_elapsed}s, marker present, no sleep 300 survived"
else
  fail E10 "L8 timeout did not run and terminate the remote command" "$e10_detail"
fi

# ---------------------------------------------------------------------------
# E11 L8 disconnect: wait for the remote sleep, then kill the local ssh
# ---------------------------------------------------------------------------

e11_ok=0
e11_detail=""
if [ "${#SSH_EXEC[@]}" -eq 0 ]; then
  e11_detail="cannot run SshExecBackend: neither $SSH_EXEC_BIN nor cargo is available"
else
  e11_marker="/tmp/sysemble-e2e-e11-$$-$RANDOM"
  ssh_exec_cmd --timeout-secs 120 -- sh -c "trap \"\" TERM; touch $e11_marker; exec sleep 300" \
    >"$TMP_ROOT/e11.out" 2>"$TMP_ROOT/e11.err" &
  e11_pid=$!

  # Do not kill the local ssh until the guest has actually started the command.
  e11_remote_pid=""
  e11_marker_seen="missing"
  e11_deadline=$(( $(date +%s) + 20 ))
  while [ "$(date +%s)" -lt "$e11_deadline" ]; do
    e11_marker_seen=$(trim "$(guest_stdout "test -f $e11_marker && echo present || echo missing" 2>/dev/null || true)")
    e11_sleep_line=$(guest_stdout 'pgrep -a -x sleep || true' 2>/dev/null || true)
    e11_remote_pid=$(printf '%s\n' "$e11_sleep_line" | awk '$NF == "300" { print $1; exit }')
    [ -n "$e11_remote_pid" ] && [ "$e11_marker_seen" = "present" ] && break
    e11_remote_pid=""
    sleep 0.2
  done

  if [ -z "$e11_remote_pid" ]; then
    e11_detail="remote sleep 300 did not appear within 20s (marker=[$e11_marker_seen])"
    e11_ssh=$(pgrep -f -- "UserKnownHostsFile=$KNOWN_HOSTS" 2>/dev/null | head -n 1 || true)
    [ -n "$e11_ssh" ] && kill -TERM "$e11_ssh" 2>/dev/null || true
    kill -TERM "$e11_pid" 2>/dev/null || true
    wait "$e11_pid" 2>/dev/null || true
  else
    e11_ssh=$(pgrep -f -- "UserKnownHostsFile=$KNOWN_HOSTS" 2>/dev/null | head -n 1 || true)
    if [ -z "$e11_ssh" ]; then
      e11_detail="could not find the local ssh process for $KNOWN_HOSTS (remote pid $e11_remote_pid)"
      kill -TERM "$e11_pid" 2>/dev/null || true
      wait "$e11_pid" 2>/dev/null || true
    else
      kill -TERM "$e11_ssh" 2>/dev/null || true
      e11_deadline=$(( $(date +%s) + 10 ))
      while kill -0 "$e11_pid" 2>/dev/null && [ "$(date +%s)" -lt "$e11_deadline" ]; do
        sleep 0.2
      done
      kill -TERM "$e11_pid" 2>/dev/null || true
      wait "$e11_pid" 2>/dev/null || true
      sleep 6
      e11_remote_alive=$(trim "$(guest_stdout "kill -0 $e11_remote_pid 2>/dev/null && echo alive || echo gone" 2>/dev/null || true)")
      e11_sleep=$(guest_stdout 'pgrep -a -x sleep || true' 2>/dev/null || true)
      e11_sleep=$(printf '%s\n' "$e11_sleep" | grep ' 300' || true)
      e11_timeout=$(guest_stdout 'pgrep -a -x timeout || true' 2>/dev/null || true)
      if [ "$e11_remote_alive" = "gone" ] && [ -z "$e11_sleep" ] && [ -z "$e11_timeout" ]; then
        e11_ok=1
      else
        e11_detail="remote pid $e11_remote_pid: alive=[$e11_remote_alive] leftover sleep=[$e11_sleep] timeout=[$e11_timeout]"
      fi
    fi
  fi
fi
if [ "$e11_ok" -eq 1 ]; then
  pass E11 "remote sleep 300 was running; killing local ssh removed it"
else
  fail E11 "L8 disconnect did not terminate the running remote command" "$e11_detail"
fi

# ---------------------------------------------------------------------------
# E12 down, helper gone, disk kept, idempotent
# ---------------------------------------------------------------------------

guest_stdout 'echo persisted > /home/dev/e2e-persist' >/dev/null 2>&1 || true
DISK_INODE=$(stat -f '%i' "$STATE_DIR/vm-disk.img" 2>/dev/null || true)

e12_ok=1
e12_detail=""
if sys env down --name "$ENV_NAME" --json >"$TMP_ROOT/e12.out" 2>"$TMP_ROOT/e12.err"; then
  cp "$TMP_ROOT/e12.out" "$ENV_JSON"
  load_conn
  state=$(jq -r '.state' "$ENV_JSON" 2>/dev/null)
  [ "$state" = "stopped" ] || { e12_ok=0; e12_detail="state=$state"; }
else
  e12_ok=0
  e12_detail="first down failed: $(cat "$TMP_ROOT/e12.err")"
fi
sleep 1
if [ -n "$(our_helpers)" ]; then
  e12_ok=0
  e12_detail="$e12_detail; helper still running: $(our_helpers | tr '\n' ' ')"
fi
[ -f "$STATE_DIR/vm-disk.img" ] || { e12_ok=0; e12_detail="$e12_detail; vm-disk.img is gone"; }
if ! sys env down --name "$ENV_NAME" --json >"$TMP_ROOT/e12b.out" 2>"$TMP_ROOT/e12b.err"; then
  e12_ok=0
  e12_detail="$e12_detail; second down failed: $(cat "$TMP_ROOT/e12b.err")"
fi
if [ "$e12_ok" -eq 1 ]; then
  pass E12 "down stopped the helper, kept vm-disk.img, and is idempotent"
else
  fail E12 "down contract mismatch" "$e12_detail"
fi

# ---------------------------------------------------------------------------
# E13 second up: same IP/MAC/disk, home file persisted
# ---------------------------------------------------------------------------

if sys env up --env "$ENV_FILE" --image-dir "$IMAGE_DIR" --timeout 300 --json \
  >"$TMP_ROOT/e13.out" 2>"$TMP_ROOT/e13.err"; then
  cp "$TMP_ROOT/e13.out" "$ENV_JSON"
  load_conn
  second_ip=$HOST
  second_mac=$(jq -r '.mac' "$ENV_JSON")
  persist=$(guest_stdout 'cat /home/dev/e2e-persist' 2>/dev/null || true)
  persist=$(trim "$persist")
  disk_inode_after=$(stat -f '%i' "$STATE_DIR/vm-disk.img" 2>/dev/null || true)
  if [ "$second_ip" = "$FIRST_IP" ] && [ "$second_mac" = "$FIRST_MAC" ] \
    && [ "$persist" = "persisted" ] && [ "$disk_inode_after" = "$DISK_INODE" ]; then
    pass E13 "second up kept $second_ip / $second_mac and /home/dev/e2e-persist"
  else
    fail E13 "second up did not preserve IP/MAC/disk/home" \
      "first=$FIRST_IP/$FIRST_MAC second=$second_ip/$second_mac persist=[$persist] inode=$DISK_INODE->$disk_inode_after"
  fi
else
  fail E13 "second env up failed (rc=$?)" "$(cat "$TMP_ROOT/e13.err")"
fi

# ---------------------------------------------------------------------------
# E16 L11: ip.txt inside the host bridge subnet
# ---------------------------------------------------------------------------

ip_file=$(trim "$(cat "$STATE_DIR/control/ip.txt" 2>/dev/null || true)")
bridge=$(/sbin/ifconfig 2>/dev/null | awk '
  /^[A-Za-z0-9]+:/ { iface=$1 }
  { if (iface ~ /^bridge/ && $1 == "inet") { print $2, $4; exit } }
')
if [ -z "$bridge" ]; then
  bridge="192.168.64.1 0xffffff00"
fi
set -- $bridge
bridge_ip=$1
bridge_mask=$2
mask_hex=${bridge_mask#0x}
mask_dec=$((16#$mask_hex))
prefix=0
m=$mask_dec
while [ "$m" -ne 0 ]; do
  prefix=$((prefix + 1))
  m=$(( (m << 1) & 0xffffffff ))
done
ip_to_int() {
  IFS=. read -r a b c d <<<"$1"
  echo $(( (a << 24) | (b << 16) | (c << 8) | d ))
}
ip_int=$(ip_to_int "$ip_file")
bridge_int=$(ip_to_int "$bridge_ip")
network=$(( bridge_int & mask_dec ))
guest_network=$(( ip_int & mask_dec ))
if [ -n "$ip_file" ] && [ "$network" -eq "$guest_network" ]; then
  pass E16 "ip.txt=$ip_file is inside host bridge $bridge_ip/$prefix"
else
  fail E16 "ip.txt is not inside the host bridge subnet" \
    "ip.txt=[$ip_file] bridge=$bridge_ip/$prefix (network=$network guest=$guest_network)"
fi

# ---------------------------------------------------------------------------
# E17 guest sshd has per-source penalties disabled
# ---------------------------------------------------------------------------

penalty_line=$(trim "$(guest_stdout 'sudo -n sshd -T 2>/dev/null | grep -i persourcepenalties' 2>/dev/null || true)")
if printf '%s\n' "$penalty_line" | grep -Eiq '^[[:space:]]*persourcepenalties[[:space:]]+no[[:space:]]*$'; then
  pass E17 "sshd -T reports: $penalty_line"
else
  fail E17 "guest sshd does not disable per-source penalties" \
    "sshd -T filtered line=[$penalty_line] (expected 'persourcepenalties no')"
fi

# ---------------------------------------------------------------------------
# E14 L1 interrupt: SIGINT during readiness, status/down/re-up
# ---------------------------------------------------------------------------

e14_ok=1
e14_detail=""

sys env down --name "$ENV_NAME" --json >/dev/null 2>&1 || true
# Keep env.json: it carries the persistent MAC, and deleting it would make the
# interrupted up generate a fresh MAC and defeat the L4/IP-stability checks.
# `down` cleared helper_pid, so a non-null pid means the new up has written its
# starting record (the L1 invariant).
sleep 2
# Job control gives the background `env up` its own process group and the
# default SIGINT disposition (a plain non-interactive background job ignores
# SIGINT, so `kill -INT` would be a no-op).
set -m
"$SYSEMBLE" env up --env "$ENV_FILE" --image-dir "$IMAGE_DIR" --timeout 300 --json \
  >"$TMP_ROOT/e14-up.out" 2>"$TMP_ROOT/e14-up.err" &
e14_up_pid=$!
set +m

e14_deadline=$(( $(date +%s) + 15 ))
e14_started=0
while [ "$(date +%s)" -lt "$e14_deadline" ]; do
  if [ -f "$STATE_DIR/env.json" ]; then
    e14_new_pid=$(jq -r '.helper_pid // empty' "$STATE_DIR/env.json" 2>/dev/null || true)
    if [ -n "$e14_new_pid" ]; then
      e14_started=1
      break
    fi
  fi
  sleep 0.2
done
if [ "$e14_started" -ne 1 ]; then
  e14_ok=0
  e14_detail="the new env up did not write a starting env.json within 15s"
  kill -TERM "$e14_up_pid" 2>/dev/null || true
  wait "$e14_up_pid" 2>/dev/null || true
elif ! kill -0 "$e14_up_pid" 2>/dev/null; then
  e14_ok=0
  e14_detail="env up finished before it could be interrupted (env.json existed)"
else
  # Send SIGINT only. The process must exit by itself with 130; a TERM here
  # would mask whether SIGINT was actually handled by the product.
  kill -INT "$e14_up_pid" 2>/dev/null || true
  e14_wait_deadline=$(( $(date +%s) + 15 ))
  while kill -0 "$e14_up_pid" 2>/dev/null && [ "$(date +%s)" -lt "$e14_wait_deadline" ]; do
    sleep 0.2
  done
  if kill -0 "$e14_up_pid" 2>/dev/null; then
    e14_ok=0
    e14_detail="env up did not exit within 15s of SIGINT (still running); TERM/KILL used only for cleanup"
    kill -TERM "$e14_up_pid" 2>/dev/null || true
    sleep 1
    kill -KILL "$e14_up_pid" 2>/dev/null || true
    wait "$e14_up_pid" 2>/dev/null || true
  else
    wait "$e14_up_pid" 2>/dev/null
    e14_rc=$?
    if [ "$e14_rc" -ne 130 ]; then
      e14_ok=0
      e14_detail="env up exited with $e14_rc after SIGINT, expected 130"
    fi
  fi

  if sys env status --name "$ENV_NAME" --json >"$TMP_ROOT/e14-status.out" 2>"$TMP_ROOT/e14-status.err"; then
    cp "$TMP_ROOT/e14-status.out" "$ENV_JSON"
  else
    status_rc=$?
    if [ "$status_rc" -ne 3 ]; then
      e14_ok=0
      e14_detail="$e14_detail; status after interrupt failed rc=$status_rc: $(cat "$TMP_ROOT/e14-status.err")"
    else
      cp "$TMP_ROOT/e14-status.out" "$ENV_JSON"
    fi
  fi
  interrupted_state=$(jq -r '.state' "$ENV_JSON" 2>/dev/null || true)
  # At this point the manager has written env.json state=starting (before it
  # waits for readiness) and the helper has written state.json state=starting
  # (before/while booting). The interrupt is sent immediately after that first
  # record appears, so `starting` is the only correct state.
  if [ "$interrupted_state" != "starting" ]; then
    e14_ok=0
    e14_detail="$e14_detail; status after interrupt reported state=[$interrupted_state], expected starting"
  fi

  if ! sys env down --name "$ENV_NAME" --json >"$TMP_ROOT/e14-down.out" 2>"$TMP_ROOT/e14-down.err"; then
    e14_ok=0
    e14_detail="$e14_detail; down after interrupt failed: $(cat "$TMP_ROOT/e14-down.err")"
  fi
  sleep 1
  if [ -n "$(our_helpers)" ]; then
    e14_ok=0
    e14_detail="$e14_detail; helper survived down: $(our_helpers | tr '\n' ' ')"
  fi

  if sys env up --env "$ENV_FILE" --image-dir "$IMAGE_DIR" --timeout 300 --json \
    >"$TMP_ROOT/e14-reup.out" 2>"$TMP_ROOT/e14-reup.err"; then
    cp "$TMP_ROOT/e14-reup.out" "$ENV_JSON"
    helper_count=$(our_helpers | wc -l | tr -d ' ')
    if [ "$helper_count" != "1" ]; then
      e14_ok=0
      e14_detail="$e14_detail; expected exactly one helper after re-up, got $helper_count"
    fi
  else
    e14_ok=0
    e14_detail="$e14_detail; re-up failed: $(cat "$TMP_ROOT/e14-reup.err")"
  fi
  [ -n "$e14_detail" ] || e14_detail="SIGINT exit 130, status=starting, down stopped it, re-up has one helper"
fi
if [ "$e14_ok" -eq 1 ]; then
  pass E14 "SIGINT exit 130; status=starting; down stopped it; re-up started one helper"
else
  fail E14 "L1 interrupt recovery failed" "$e14_detail"
fi

# ---------------------------------------------------------------------------
# E15 L3 changed base.disk_sha256 is rejected before launch
# ---------------------------------------------------------------------------

e15_ok=1
e15_detail=""
sys env down --name "$ENV_NAME" --json >/dev/null 2>&1 || true
e15_helpers_before=$(our_helpers)
if [ -n "$e15_helpers_before" ]; then
  e15_ok=0
  e15_detail="helper still running before E15: $(printf '%s' "$e15_helpers_before" | tr '\n' ' ')"
fi
if [ -f "$STATE_DIR/env.json" ]; then
  jq '.base.disk_sha256 = "0000000000000000000000000000000000000000000000000000000000000000"' \
    "$STATE_DIR/env.json" >"$TMP_ROOT/e15-env.json" 2>/dev/null \
    && mv "$TMP_ROOT/e15-env.json" "$STATE_DIR/env.json" || {
      e15_ok=0
      e15_detail="$e15_detail; cannot rewrite env.json"
    }
  if sys env up --env "$ENV_FILE" --image-dir "$IMAGE_DIR" --timeout 300 --json \
    >"$TMP_ROOT/e15.out" 2>"$TMP_ROOT/e15.err"; then
    e15_ok=0
    e15_detail="$e15_detail; env up accepted a changed base.disk_sha256 (expected non-zero exit)"
  else
    e15_rc=$?
    if [ "$e15_rc" -eq 0 ]; then
      e15_ok=0
      e15_detail="$e15_detail; env up exited 0 for the changed image"
    fi
    if ! grep -q 'delete this environment' "$TMP_ROOT/e15.err"; then
      e15_ok=0
      e15_detail="$e15_detail; error does not explain how to recover: $(cat "$TMP_ROOT/e15.err")"
    fi
    if ! grep -q 'rm -rf' "$TMP_ROOT/e15.err"; then
      e15_ok=0
      e15_detail="$e15_detail; error does not mention rm -rf: $(cat "$TMP_ROOT/e15.err")"
    fi
    sleep 1
    e15_helpers_after=$(our_helpers)
    if [ -n "$e15_helpers_after" ]; then
      e15_ok=0
      e15_detail="$e15_detail; a helper was launched for the changed image: $(printf '%s' "$e15_helpers_after" | tr '\n' ' ')"
    fi
  fi
else
  e15_ok=0
  e15_detail="$e15_detail; no env.json to edit"
fi
if [ "$e15_ok" -eq 1 ]; then
  pass E15 "changed base.disk_sha256 rejected (non-zero), recovery text present, no new helper"
else
  fail E15 "L3 changed-image guard failed" "$e15_detail"
fi

summary
if [ "$FAIL" -ne 0 ]; then
  exit 1
fi
exit 0
