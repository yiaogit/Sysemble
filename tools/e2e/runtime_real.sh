#!/usr/bin/env bash
# Real-VM end-to-end checks for the M1 runtime (K1-K14) and, after them, the
# M2 segment (R100-R124, tools/e2e/lib/m2_segment.sh) and the M3 segment
# (R200-R224, tools/e2e/lib/m3_segment.sh) and the M4 segment
# (R300-R322, tools/e2e/lib/m4_segment.sh) and the MH segment
# (R400-R406, tools/e2e/lib/mh_segment.sh) and the MP segment: peer targets,
# first and second package (R500-R524, tools/e2e/lib/mp_segment.sh;
# docs/plan/MP-contract.md, docs/plan/MP2-contract.md), with it the verdicts
# that go into a peer target (R530-R539, tools/e2e/lib/mp2b_segment.sh;
# docs/plan/MP2b-contract.md), and the MV segment:
# the native window (R600-R621, tools/e2e/lib/mv_segment.sh;
# docs/plan/MV-contract.md), and the OF segment: offline, images and
# checkpoints carried away, replays (R800-R819, tools/e2e/lib/of_segment.sh;
# docs/design/0034-offline-and-replay.md), and the PRB segment: the checker
# machine's look from outside (R820-R829, tools/e2e/lib/prb_segment.sh;
# docs/design/0035-assert-probe.md), and the NW segment: port forwards, a
# peer target that reaches out, sound (R850-R859,
# tools/e2e/lib/nw_segment.sh; docs/design/0029-network-and-devices.md), and
# the VS segment: a machine kept with its memory (R700-R709,
# tools/e2e/lib/vs_segment.sh; docs/design/0028-suspend-resume.md), which
# needs the Mac's screen unlocked and skips itself otherwise, and the IN
# segment: a system installed from a disc, local images (R860-R869,
# tools/e2e/lib/in_segment.sh; docs/design/0031-install-and-disks.md), and the
# AU segment: a system's disk read by a machine of its own, and every TCP port
# of a running one (R870-R879, tools/e2e/lib/au_segment.sh;
# docs/design/0038-audit.md).
#
# This script deliberately uses the REAL helper, the REAL base image and REAL
# SSH. It is not a CI test. Every check is reported as PASS / FAIL / SKIP; a
# failing check must not stop independent checks. See target/reports/M1-15.md.
#
# Usage:
#   bash tools/e2e/runtime_real.sh [--keep] [--image-dir <dir>] [--only R05,R12]
#                                  [--long] [--no-m2] [--m2-only]
#                                  [--no-m3] [--m3-only]
#                                  [--no-m4] [--m4-only] [--on-screen]
#   bash tools/e2e/runtime_real.sh --smoke
#
# Host prerequisites: Apple Silicon macOS, the built helper, the base image,
# target/debug/sysemble and target/debug/sysemble-testhost. The script
# may build the CLI/testhost with cargo; it never builds the helper or image.
# It never touches ~/Library/Application Support/Sysemble.
#
# Or x86_64 Linux with KVM (docs/design/0037-linux-host.md), with the same
# things built for it. There the same checks run but for the segments OF and
# VS, which run only when asked for. What differs between the hosts is in
# tools/e2e/lib/host.sh.

set -u
set -o pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/timeout_guard.sh
. "$ROOT/tools/e2e/lib/timeout_guard.sh"
# shellcheck source=tools/e2e/lib/assertions.sh
. "$ROOT/tools/e2e/lib/assertions.sh"
# shellcheck source=tools/e2e/lib/m2_segment.sh
. "$ROOT/tools/e2e/lib/m2_segment.sh"
# shellcheck source=tools/e2e/lib/m3_segment.sh
. "$ROOT/tools/e2e/lib/m3_segment.sh"
# shellcheck source=tools/e2e/lib/m4_segment.sh
. "$ROOT/tools/e2e/lib/m4_segment.sh"
# shellcheck source=tools/e2e/lib/mh_segment.sh
. "$ROOT/tools/e2e/lib/mh_segment.sh"
# shellcheck source=tools/e2e/lib/mp_segment.sh
. "$ROOT/tools/e2e/lib/mp_segment.sh"
# shellcheck source=tools/e2e/lib/mp2b_segment.sh
. "$ROOT/tools/e2e/lib/mp2b_segment.sh"
# shellcheck source=tools/e2e/lib/mv_segment.sh
. "$ROOT/tools/e2e/lib/mv_segment.sh"
# shellcheck source=tools/e2e/lib/ev_segment.sh
. "$ROOT/tools/e2e/lib/ev_segment.sh"
# shellcheck source=tools/e2e/lib/bl_segment.sh
. "$ROOT/tools/e2e/lib/bl_segment.sh"
# shellcheck source=tools/e2e/lib/sb_segment.sh
. "$ROOT/tools/e2e/lib/sb_segment.sh"
# shellcheck source=tools/e2e/lib/of_segment.sh
. "$ROOT/tools/e2e/lib/of_segment.sh"
# shellcheck source=tools/e2e/lib/cl_segment.sh
. "$ROOT/tools/e2e/lib/cl_segment.sh"
# shellcheck source=tools/e2e/lib/prb_segment.sh
. "$ROOT/tools/e2e/lib/prb_segment.sh"
# shellcheck source=tools/e2e/lib/nw_segment.sh
. "$ROOT/tools/e2e/lib/nw_segment.sh"
# shellcheck source=tools/e2e/lib/vs_segment.sh
. "$ROOT/tools/e2e/lib/vs_segment.sh"
# shellcheck source=tools/e2e/lib/in_segment.sh
. "$ROOT/tools/e2e/lib/in_segment.sh"
# shellcheck source=tools/e2e/lib/au_segment.sh
. "$ROOT/tools/e2e/lib/au_segment.sh"
TMP=""
IMAGE_DIR="$ROOT/engine/vm/image/build"
KEEP=0
LONG=0
PROJECT=0
ONLY=""
ONLY_SET=0
NO_M2=0
M2_ONLY=0
NO_M3=0
M3_ONLY=0
NO_M4=0
M4_ONLY=0
ON_SCREEN=0
TRUST=1
HOST_PID=""
HOST_OPTIONS=""
CLI_SEQ=0
PASS=0
FAIL=0
SKIP=0
FAILED_IDS=""
SOCKET=""
UP_OK=0
ADDR=""
MAC=""
BOOT_ID=""
HELPER_PID=""
UP_MS=0
HOST_UID=""
HOST_GID=""
IMAGE_REF=""
IMAGE_SHA=""
GUEST_TOOL=""

# The smoke tier, what the pre-push hook runs: `--smoke` is `--only` with this
# list, and one more summary line. Aimed at ten minutes on the reference Mac;
# the full suite runs nightly (tools/e2e/nightly.sh). Two segments of their
# own setup (R500, R600) are all it can afford, so each check covers as much
# as one can:
#   R01-R04  host, runtime, doctor, a workspace up (they run with any --only)
#   R518     sealed verdicts, one that passes and one that fails, evidence
#            verified; the peer machine needs no emulation, unlike R111/R113
#   R605     a workspace with a display and no window: checkpoint, frame
#   R606     takeover by the user and handback
#   R607     a peer target up and down, never shown
#   R608     checkpoint and restore: the file is back, so are desktop and frame
# None depends on a check that is not listed. tools/hooks/tests/pre_push_test.sh
# fails when an id here is no longer one of the suite's.
SMOKE_IDS="R01,R02,R03,R04,R518,R605,R606,R607,R608"
SMOKE=0
PASSED_IDS=","

usage() {
  cat <<'EOF'
Usage: bash tools/e2e/runtime_real.sh [options]

  --keep              keep the temporary tree on exit
  --tmp <dir>         use this empty directory instead of mktemp
  --image-dir <dir>   image directory (default: engine/vm/image/build)
  --only LIST         comma-separated check ids to run (e.g. R05,R12)
  --smoke             run the smoke tier: a fixed --only list (SMOKE_IDS in this
                      script), then a line beginning with SMOKE; not together
                      with --only, --long, --on-screen or --m2/m3/m4-only
  --long              run the 20-minute job (default: 90-second job), the
                      long M2 checks (empty disk, 20 power cuts, 3 repeats)
                      and the long M3 checks (scenario, matrix, bisection,
                      history, a verdict under two images)
  --no-m2             skip the M2 segment (R100-R124)
  --m2-only           run only the M2 segment
  --no-m3             skip the M3 segment (R200-R226)
  --m3-only           run only the M3 segment
  --no-m4             skip the M4 segment (R300-R321)
  --m4-only           run only the M4 segment
  --on-screen         run the checks that open a window (R610-R621): they need
                      a graphical session and a person who does what each line
                      beginning with DO or ASK says, within
                      SYSEMBLE_E2E_PERSON_WAIT seconds (default 300); one alone:
                      --on-screen --only R613
  --project           clone, build and test a small real C project (needs network)
  -h, --help          show this help

The script uses a fresh mktemp directory as SYSEMBLE_HOME by default. It never
touches ~/Library/Application Support/Sysemble.

On an x86_64 Linux host the same checks run but for the segments OF and VS,
which run only when --only asks for them. The temporary directory is made in
/var/tmp there. With --tmp, choose a file system that can
clone files (Btrfs, XFS): on another one every checkpoint copies the disk.

Two checks compare against the previous image: R451 (the modules a workspace
without a display loads) and, with --long, R226 (the inputs of a verdict).
That image is a build product kept under target/images/ (the segments name
its version), or at SYSEMBLE_E2E_OLD_IMAGE_DIR; where it is missing R451 does
the rest and says the lists were not compared, and R226 is skipped.
EOF
}

die() { printf 'error: %s\n' "$*" >&2; exit 2; }
pass() { PASS=$((PASS + 1)); PASSED_IDS="$PASSED_IDS$ID,"; printf 'PASS %-3s %s\n' "$ID" "$*"; }
fail() { FAIL=$((FAIL + 1)); FAILED_IDS="$FAILED_IDS $ID"; printf 'FAIL %-3s %s\n' "$ID" "$*"; }
skip() { SKIP=$((SKIP + 1)); printf 'SKIP %-3s %s\n' "$ID" "$*"; }

check() { # id description function
  ID=$1
  if [ "$M2_ONLY" -eq 1 ]; then
    case "$1" in R1[0-9][0-9]) ;; *) return 0 ;; esac
  fi
  if [ "$M3_ONLY" -eq 1 ]; then
    case "$1" in R2[0-9][0-9]) ;; *) return 0 ;; esac
  fi
  if [ "$M4_ONLY" -eq 1 ]; then
    case "$1" in R3[0-9][0-9]) ;; *) return 0 ;; esac
  fi
  if [ "$ONLY_SET" -eq 1 ]; then
    if [[ ",$ONLY," == *",$1,"* ]]; then
      :
    elif [[ ",$ONLY," == *",MH,"* && "$1" =~ ^R4[0-9][0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",R44x,"* && "$1" =~ ^R44[0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",MP,"* && "$1" =~ ^R5[0-9][0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",MV,"* && "$1" =~ ^R6[0-9][0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",BL,"* && "$1" =~ ^R79[0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",PRB,"* && "$1" =~ ^R82[0-9]$ ]]; then
      :
    elif [[ ",$ONLY," == *",AU,"* && "$1" =~ ^R87[0-9]$ ]]; then
      :
    else
      case "$1" in
        R01|R02|R03|R04) ;; # setup always runs
        *) return 0 ;;
      esac
    fi
  fi
  shift 2
  "$@"
}

now_ms() { python3 -c 'import time; print(int(time.time()*1000))'; }

start() { NOW_MS=$(now_ms); }
elapsed_ms() { printf '%s' "$(( $(now_ms) - NOW_MS ))"; }

# ---------------------------------------------------------------------------
# Arguments and preconditions
# ---------------------------------------------------------------------------

while [ "$#" -gt 0 ]; do
  case "$1" in
    --keep) KEEP=1; shift ;;
    --tmp)
      [ "$#" -ge 2 ] || die "--tmp needs a value"
      TMP=$2; shift 2 ;;
    --smoke) SMOKE=1; shift ;;
    --long) LONG=1; shift ;;
    --no-m2) NO_M2=1; shift ;;
    --m2-only) M2_ONLY=1; shift ;;
    --no-m3) NO_M3=1; shift ;;
    --m3-only) M3_ONLY=1; shift ;;
    --no-m4) NO_M4=1; shift ;;
    --m4-only) M4_ONLY=1; shift ;;
    --on-screen) ON_SCREEN=1; shift ;;
    --project) PROJECT=1; shift ;;
    --image-dir)
      [ "$#" -ge 2 ] || die "--image-dir needs a value"
      IMAGE_DIR=$2; shift 2 ;;
    --only)
      [ "$#" -ge 2 ] || die "--only needs a value"
      ONLY=$2; ONLY_SET=1; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
done
if [ "$SMOKE" -eq 1 ]; then
  [ "$((ONLY_SET + LONG + ON_SCREEN + M2_ONLY + M3_ONLY + M4_ONLY))" -eq 0 ] \
    || die "--smoke is a fixed list: not with --only, --long, --on-screen or --m2/m3/m4-only"
  ONLY=$SMOKE_IDS
  ONLY_SET=1
fi

host_supported || exit 0
command -v jq >/dev/null 2>&1 || die "jq is required"
command -v python3 >/dev/null 2>&1 || die "python3 is required"

use_toolchain "$ROOT"

CLI="${E2E_CLI:-$ROOT/target/debug/sysemble}"
HOST="${E2E_TESTHOST:-$ROOT/target/debug/sysemble-testhost}"
HELPER="${E2E_HELPER:-$ROOT/$HOST_HELPER}"
GUEST_TOOL="${E2E_GUEST_TOOL:-$ROOT/target/guest/$GUEST_ARCH/sysemble-guest}"

[ -x "$HELPER" ] || { printf 'SKIP helper not built: %s\n' "$HELPER"; exit 0; }
[ -d "$IMAGE_DIR" ] || { printf 'SKIP image directory not found: %s\n' "$IMAGE_DIR"; exit 0; }
[ -f "$IMAGE_DIR/sysemble-vm.json" ] || { printf 'SKIP image manifest not found\n'; exit 0; }

IMAGE_REF=$(jq -r '.ref // empty' "$IMAGE_DIR/sysemble-vm.json" 2>/dev/null || true)
IMAGE_SHA=$(jq -r '.disk.sha256 // empty' "$IMAGE_DIR/sysemble-vm.json" 2>/dev/null || true)
[ -n "$IMAGE_REF" ] || { printf 'SKIP image manifest has no ref\n'; exit 0; }
[ -n "$IMAGE_SHA" ] || { printf 'SKIP image manifest has no disk.sha256\n'; exit 0; }

# Always built: a binary left over from an earlier build would test old code
# while the run reports on the new (the build is quick when nothing changed).
# Only the default paths are built; a binary given in E2E_CLI or E2E_TESTHOST
# is used as it is.
if [ -z "${E2E_CLI:-}" ] || [ -z "${E2E_TESTHOST:-}" ]; then
  printf 'building sysemble-cli and sysemble-testhost ...\n'
  ( cd "$ROOT" && "$HOST_CARGO" build -q -p sysemble-cli -p sysemble-testhost ) || {
    printf 'SKIP cargo build failed\n'
    exit 0
  }
fi
[ -x "$CLI" ] && [ -x "$HOST" ] || { printf 'SKIP sysemble-cli or sysemble-testhost not built\n'; exit 0; }

# The guest tool is built separately (tools/build-guest.sh, in a container).
# One older than its sources would make every target check test old driver
# code against a new host: refuse to run rather than report on that.
if [ -x "$GUEST_TOOL" ] && [ -z "${E2E_GUEST_TOOL:-}" ]; then
  newer=$(find "$ROOT/crates/sysemble-guest" "$ROOT/Cargo.lock" -newer "$GUEST_TOOL" -type f \( -name '*.rs' -o -name 'Cargo.toml' -o -name 'Cargo.lock' \) 2>/dev/null | head -n 3)
  if [ -n "$newer" ]; then
    printf 'FAIL R00 the guest tool %s is older than its sources (%s); rebuild it with tools/build-guest.sh\n' "$GUEST_TOOL" "$(printf '%s' "$newer" | sed "s#$ROOT/##" | tr '\n' ' ')"
    printf '\nSUMMARY 0 passed, 1 failed, 0 skipped\nFAILED: R00\n'
    exit 1
  fi
fi

# The host must be free: this script is the only VM user during its run.
if vm_helpers >/dev/null; then
  printf 'another sysemble-vm is running; waiting up to 20s ...\n'
  for _ in $(seq 1 20); do
    vm_helpers >/dev/null || break
    sleep 1
  done
  if vm_helpers >/dev/null; then
    printf 'SKIP another sysemble-vm is still running\n'
    exit 0
  fi
fi

if [ -z "$TMP" ]; then
  TMP=$(mktemp -d "$HOST_TMP/sysemble-runtime-real.XXXXXX") || die "cannot create a temporary directory"
else
  if [ -e "$TMP" ] && [ -n "$(ls -A "$TMP" 2>/dev/null)" ]; then
    die "--tmp must be empty or not exist: $TMP"
  fi
  mkdir -p "$TMP" || die "cannot create $TMP"
fi
HOST_LOG="$TMP/host.log"
mkdir -p "$TMP/home" "$TMP/image-root" "$TMP/repo" "$TMP/evidence"
VERSION=${IMAGE_REF#*:}
ln -s "$IMAGE_DIR" "$TMP/image-root/$VERSION"
printf 'hello from the temporary repo\n' >"$TMP/repo/hello.txt"
git -C "$TMP/repo" init -q 2>/dev/null || true
git -C "$TMP/repo" add hello.txt 2>/dev/null || true
git -C "$TMP/repo" -c user.name=e2e -c user.email=e2e@example.invalid commit -qm initial 2>/dev/null || true

export SYSEMBLE_HOME="$TMP/home"
export SYSEMBLE_NO_AUTOSTART=1
export SYSEMBLE_SESSION="m1"
# The suite's text checks were written against the Chinese output; English,
# the default since protocol 8, is checked where it matters (R26) with
# `--lang en`.
export SYSEMBLE_LANG=zh
export SYSEMBLE_TEST_HELPER="$HELPER"
export SYSEMBLE_TEST_IMAGE_ROOT="$TMP/image-root"
export SYSEMBLE_TEST_DEFAULT_IMAGE="$IMAGE_REF"
# The baselines the app ships (M4 contract Q8), for the M4 segment's R322.
export SYSEMBLE_TEST_BASELINES="$ROOT/apps/desktop/baselines"
export SYSEMBLE_GUEST_TOOL="$GUEST_TOOL"
export SYSEMBLE_VM_HELPER="$HELPER"
export SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR"
mkdir -p "$SYSEMBLE_HOME/images"
ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION"
SOCKET="$SYSEMBLE_HOME/run/api.sock"

host_start_at() { # home log default-image image-root
  local home=$1 log=$2 default=$3 root=$4
  : >"$log"
  env SYSEMBLE_TEST_DEFAULT_IMAGE="$default" SYSEMBLE_TEST_IMAGE_ROOT="$root" \
    "$HOST" --home "$home" --trust-client-actor >"$log" 2>&1 &
  HOST_PID=$!
  for _ in $(seq 1 600); do
    grep -q '^ready ' "$log" 2>/dev/null && return 0
    kill -0 "$HOST_PID" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

host_start() { # [trusted=1] [budget-count]
  local trust=${1:-1}
  local budget=${2:-}
  : >"$HOST_LOG"
  # HOST_OPTIONS: more of the test host's options, for a segment that needs them.
  # shellcheck disable=SC2086
  if [ "$trust" -eq 1 ]; then
    if [ -n "$budget" ]; then
      SYSEMBLE_TEST_BUDGET_COUNT="$budget" "$HOST" --home "$SYSEMBLE_HOME" --trust-client-actor $HOST_OPTIONS >"$HOST_LOG" 2>&1 &
    else
      "$HOST" --home "$SYSEMBLE_HOME" --trust-client-actor $HOST_OPTIONS >"$HOST_LOG" 2>&1 &
    fi
  else
    if [ -n "$budget" ]; then
      SYSEMBLE_TEST_BUDGET_COUNT="$budget" "$HOST" --home "$SYSEMBLE_HOME" $HOST_OPTIONS >"$HOST_LOG" 2>&1 &
    else
      "$HOST" --home "$SYSEMBLE_HOME" $HOST_OPTIONS >"$HOST_LOG" 2>&1 &
    fi
  fi
  HOST_PID=$!
  for _ in $(seq 1 600); do
    grep -q '^ready ' "$HOST_LOG" 2>/dev/null && return 0
    kill -0 "$HOST_PID" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

wait_no_vm() {
  for _ in $(seq 1 150); do
    vm_helpers >/dev/null || return 0
    sleep 0.1
  done
  return 1
}

host_stop() {
  if [ -n "${HOST_PID:-}" ] && kill -0 "$HOST_PID" 2>/dev/null; then
    kill -TERM "$HOST_PID" 2>/dev/null || true
    for _ in $(seq 1 150); do
      kill -0 "$HOST_PID" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL "$HOST_PID" 2>/dev/null || true
    wait "$HOST_PID" 2>/dev/null || true
  fi
  HOST_PID=""
  wait_no_vm || true
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  stop_all_e2e_watchdogs
  host_stop
  # Evidence is stored read-only, in the home of every segment; a run that
  # was interrupted did not reach the segments' own ends.
  own_tree_writable "$TMP"
  if [ "$KEEP" -eq 1 ]; then
    printf '\nkept: %s\n' "$TMP"
  else
    rm -rf "$TMP"
  fi
  exit "$rc"
}
trap cleanup EXIT INT TERM

run_cli() { # default bounded client; explicit operations use run_cli_timeout
  run_cli_timeout 120 "$@"
}

run_cli_as() { # session args...
  local session=$1
  shift
  run_cli_timeout_as "$session" 120 "$@"
}

run_cli_timeout() { # seconds args...
  local seconds=$1
  shift
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  ERR="$TMP/evidence/cli-$CLI_SEQ.err"
  ( cd "$TMP/repo" && "$CLI" "$@" ) >"$OUT" 2>"$ERR" &
  local pid=$!
  wait_bounded_pid "$seconds" "$pid"
}

run_cli_timeout_as() { # session seconds args...
  local session=$1 seconds=$2
  shift 2
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  ERR="$TMP/evidence/cli-$CLI_SEQ.err"
  ( cd "$TMP/repo" && SYSEMBLE_SESSION="$session" "$CLI" "$@" ) >"$OUT" 2>"$ERR" &
  local pid=$!
  wait_bounded_pid "$seconds" "$pid"
}

cli_json_timeout() { # out err seconds args...
  local out=$1 err=$2 seconds=$3
  shift 3
  ( cd "$TMP/repo" && SYSEMBLE_SESSION=m1 "$CLI" "$@" ) >"$out" 2>"$err" &
  local pid=$!
  wait_bounded_pid "$seconds" "$pid"
  local rc=$RC
  if [ "$rc" -eq 137 ] || [ "$rc" -eq 143 ]; then
    printf '{"error":{"code":"SYSEMBLE_TIMEOUT","message":"e2e client timeout"},"ok":false}\n' >"$out"
    printf 'e2e: client timeout after %ss\n' "$seconds" >"$err"
    rc=75
  fi
  return "$rc"
}

jqr() { jq -r "$1" "$2" 2>/dev/null; }
jqb() { jq -e "$1" "${2:-$OUT}" >/dev/null 2>&1; }
socket_call() { # method params session [actor]
  python3 "$ROOT/tools/e2e/lib/socket_request.py" "$SOCKET" "$@"
}

guest_pgrep_marker() { # addr key known marker
  local addr=$1 key=$2 known=$3 marker=$4 pattern
  pattern="[${marker:0:1}]${marker:1}"
  guest_ssh "$known" -i "$key" -o BatchMode=yes -o ConnectTimeout=3 -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
    "dev@$addr" 'sh -s' 2>/dev/null <<EOF
pgrep -f -- '$pattern' || true
EOF
}

guest_pgrep_dev() { # marker
  guest_pgrep_marker "$ADDR" "$SYSEMBLE_HOME/workspaces/dev/ssh/id_ed25519" \
    "$SYSEMBLE_HOME/workspaces/dev/ssh/known_hosts" "$1"
}

guest_exec_records() { # addr key known
  local addr=$1 key=$2 known=$3 runtime_key="$SYSEMBLE_HOME/keys/runtime_ed25519"
  local attempt out
  for attempt in "$runtime_key" "$key"; do
    [ -f "$attempt" ] || continue
    out=$(guest_ssh "$known" -i "$attempt" -o BatchMode=yes -o ConnectTimeout=3 -o StrictHostKeyChecking=yes \
      -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
      "dev@$addr" 'sudo find /run/sysemble-exec -maxdepth 1 -type f -printf "%f\n"; echo __E2E_RECORDS_OK__' 2>/dev/null) || continue
    case "$out" in
      *__E2E_RECORDS_OK__*)
        printf '%s\n' "$out" | grep -v '__E2E_RECORDS_OK__' | sed '/^$/d'
        return 0
        ;;
    esac
  done
  return 1
}

wait_guest_records_empty() { # addr key known
  local deadline=$(( $(date +%s) + 5 ))
  while [ "$(date +%s)" -le "$deadline" ]; do
    [ -z "$(guest_exec_records "$1" "$2" "$3")" ] && return 0
    sleep 0.1
  done
  return 1
}

# ---------------------------------------------------------------------------
# R01-R04 host, version, doctor, up
# ---------------------------------------------------------------------------

r50() {
  require_up || return 0
  local seconds=90 label="90s"
  if [ "$LONG" -eq 1 ]; then seconds=1200; label="20min"; fi
  run_cli env exec --detach --json -- sh -c "sleep $seconds; echo long-done"
  local job; job=$(jqr '.data.job' "$OUT")
  local problems="" duration=""
  [ -n "$job" ] || problems="$problems no-job"
  # The detach CLI process must have exited; wait for the task from a fresh CLI.
  run_cli_timeout $((seconds + 90)) job wait --timeout $((seconds + 60)) "$job" --json
  [ "$RC" -eq 0 ] || problems="$problems wait-rc:$RC"
  jqb '.ok == true and .data.exit_code == 0' "$OUT" || problems="$problems wait-envelope"
  if [ "$RC" -ne 0 ]; then
    run_cli_timeout 15 job cancel "$job" --json >/dev/null 2>&1 || true
  else
    run_cli_timeout 20 job status "$job" --json
    [ "$(jqr '.data.state' "$OUT")" = "succeeded" ] || problems="$problems status"
    local created finished min_seconds max_seconds
    created=$(jqr '.data.created_at' "$OUT")
    finished=$(jqr '.data.finished_at' "$OUT")
    if [ "$LONG" -eq 0 ]; then
      min_seconds=85; max_seconds=150
    else
      min_seconds=1150; max_seconds=1350
    fi
    if duration=$(job_duration_in_range "$created" "$finished" "$min_seconds" "$max_seconds"); then
      :
    else
      problems="$problems duration:${duration:-?}s($created..$finished, expected ${min_seconds}-${max_seconds}s)"
    fi
    run_cli_timeout 20 job logs "$job" --json
    jqb '.data.stdout | contains("long-done")' "$OUT" || problems="$problems logs"
  fi
  if [ -z "$problems" ]; then
    pass "long job ($label): detached CLI exited, job succeeded${duration:+, duration ${duration}s}, status and logs readable"
  else
    fail "long job problems:$problems"
  fi
}

r52() {
  require_up || return 0
  local src="${E2E_PROJECT_SRC:-}" commit="" project_cmd
  if [ -n "$src" ] && [ -d "$src" ]; then
    commit=$(git -C "$src" rev-parse HEAD 2>/dev/null || echo unknown)
    rm -rf "$TMP/repo/cjson"
    cp -R "$src" "$TMP/repo/cjson"
    project_cmd='cmake -S /work/cjson -B /tmp/cjson-build -DENABLE_CJSON_TEST=On >/dev/null && cmake --build /tmp/cjson-build -j2 >/dev/null && ctest --test-dir /tmp/cjson-build --output-on-failure'
  else
    project_cmd='rm -rf /tmp/cjson && git clone --depth 1 https://github.com/DaveGamble/cJSON.git /tmp/cjson && cmake -S /tmp/cjson -B /tmp/cjson-build -DENABLE_CJSON_TEST=On >/dev/null && cmake --build /tmp/cjson-build -j2 >/dev/null && ctest --test-dir /tmp/cjson-build --output-on-failure'
  fi
  cat >"$TMP/repo/project_test.sh" <<SCRIPT
#!/bin/sh
set -e
if ! sudo apt-get update -qq; then echo NETWORK-FAIL; exit 42; fi
if ! sudo apt-get install -y -qq build-essential git cmake ca-certificates; then echo NETWORK-FAIL; exit 42; fi
$project_cmd
SCRIPT
  chmod 755 "$TMP/repo/project_test.sh"
  run_cli_timeout 600 env exec --json -- sh /work/project_test.sh
  if [ "$RC" -eq 42 ]; then
    skip "project test could not reach the network (apt failed)"
  elif [ "$RC" -eq 0 ]; then
    pass "project test: cJSON ${commit:-guest-clone} built and ctest passed"
  else
    fail "project test failed (rc=$RC): $(head -c 500 "$OUT" | tr '\n' ' ')"
  fi
}

r49() {
  host_stop
  local long_home="$TMP/Library/Application Support/Sysemble/Profiles/Default Profile With Spaces/Home"
  [ "${#long_home}" -ge 120 ] || long_home="$long_home/Additional Long Segment"
  local save_home=$SYSEMBLE_HOME save_log=$HOST_LOG save_socket=$SOCKET
  SYSEMBLE_HOME=$long_home
  HOST_LOG="$TMP/long-host.log"
  mkdir -p "$long_home/images"
  ln -sfn "$IMAGE_DIR" "$long_home/images/$VERSION"
  local problems=""
  if ! host_start 1; then
    fail "long-home host did not start: $(tail -c 300 "$HOST_LOG" | tr '\n' ' ')"
    SYSEMBLE_HOME=$save_home
    HOST_LOG=$save_log
    SOCKET=$save_socket
    return 0
  fi
  SOCKET=$(awk '/^ready /{print $2; exit}' "$HOST_LOG")
  local sockdir="/tmp/sysemble-$(id -u)"
  local api_file="$long_home/run/api.sock.path" api_socket="" ssh_sock=""
  local socks_before socks_after sock path_len
  socks_before=$(find "$sockdir" -maxdepth 1 -type s 2>/dev/null | sort || true)
  run_cli doctor --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems doctor-rc:$RC"
  local normal_len=$(( ${#long_home} + 13 ))
  [ "$normal_len" -ge 100 ] || problems="$problems test-home-not-long-enough:$normal_len"
  if [ ! -f "$api_file" ]; then
    problems="$problems no-api-sock-path-file"
  else
    api_socket=$(tr -d '\n' <"$api_file")
    [ -n "$api_socket" ] || problems="$problems empty-api-sock-path"
    case "$api_socket" in
      "/tmp/sysemble-$(id -u)/"*) ;;
      *) problems="$problems api-sock-not-in-short-dir:$api_socket" ;;
    esac
    basename "$api_socket" | grep -Eq '^api-[0-9a-f]{8}\.sock$' || problems="$problems api-sock-name:$(basename "$api_socket")"
    api_len=$(printf '%s' "$api_socket" | wc -c | tr -d ' ')
    [ "$api_len" -lt 100 ] || problems="$problems api-sock-too-long:$api_len"
    [ -S "$api_socket" ] || problems="$problems api-sock-not-listening:$api_socket"
    local api_mode; api_mode=$(file_mode "$api_file" 2>/dev/null || echo missing)
    [ "$api_mode" = "600" ] || problems="$problems api-sock-path-mode:$api_mode"
  fi
  run_cli_timeout 330 env up --name long --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems up-rc:$RC"
  else
    run_cli env exec long --json -- sh -c 'printf long-ok'
    [ "$RC" -eq 0 ] && jqb '.data.stdout | contains("long-ok")' "$OUT" || problems="$problems exec"
    local perms; perms=$(file_mode "$sockdir" 2>/dev/null || echo missing)
    [ "$perms" = "700" ] || problems="$problems socket-dir-perms:$perms"
    [ ! -L "$sockdir" ] || problems="$problems socket-dir-symlink"
    socks_after=$(find "$sockdir" -maxdepth 1 -type s 2>/dev/null | sort || true)
    ssh_sock=$(comm -13 <(printf '%s\n' "$socks_before") <(printf '%s\n' "$socks_after") | grep -E '/[0-9a-f]{8}$' | sed -n '1p')
    [ -n "$ssh_sock" ] || problems="$problems no-ssh-control-socket"
    if [ -n "$ssh_sock" ]; then
      path_len=$(printf '%s' "$ssh_sock" | wc -c | tr -d ' ')
      [ "$path_len" -le 60 ] || problems="$problems ssh-control-socket-too-long:$path_len"
    fi
    run_cli_timeout 30 env down long --json
    [ "$RC" -eq 0 ] || problems="$problems down-rc:$RC"
    for _ in $(seq 1 60); do
      [ ! -e "$ssh_sock" ] && break
      sleep 0.5
    done
    [ ! -e "$ssh_sock" ] || problems="$problems ssh-control-socket-lingered"
  fi
  host_stop
  if [ -n "$api_socket" ]; then
    for _ in $(seq 1 60); do
      [ ! -e "$api_socket" ] && break
      sleep 0.2
    done
    [ ! -e "$api_socket" ] || problems="$problems api-socket-lingered"
  fi
  SYSEMBLE_HOME=$save_home
  HOST_LOG=$save_log
  SOCKET=$save_socket
  if [ -z "$problems" ]; then
    pass "long SYSEMBLE_HOME (${#long_home} chars, spaces): doctor/up/exec/down work; run/api.sock.path points to a <100-byte /tmp/sysemble-<uid>/api-<8hex>.sock; SSH socket short and gone"
  else
    fail "long-home problems:$problems"
  fi
}

r01() {
  if host_start 1; then
    if grep -q '^ready ' "$HOST_LOG" && [ -S "$SOCKET" ]; then
      pass "host ready at $SOCKET"
    else
      fail "host printed ready but socket is missing: $HOST_LOG"
    fi
  else
    fail "testhost did not become ready: $(tail -n 5 "$HOST_LOG" 2>/dev/null | tr '\n' ' ')"
  fi
}

r02() {
  run_cli version
  if [ "$RC" -eq 0 ] && grep -q 'runtime:' "$OUT" && ! grep -q 'runtime: not running' "$OUT"; then
    pass "version sees the running runtime: $(grep 'runtime:' "$OUT" | head -n 1)"
  else
    fail "version does not see the runtime (rc=$RC): $(cat "$OUT" "$ERR" | tr '\n' ' ')"
  fi
}

r03() {
  run_cli doctor --json
  if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; then
    pass "doctor: runtime half returned ok"
  elif grep -q 'not implemented' "$OUT" "$ERR" 2>/dev/null; then
    skip "doctor runtime half is not implemented yet"
  else
    fail "doctor failed (rc=$RC): $(head -c 600 "$OUT" "$ERR" 2>/dev/null | tr '\n' ' ')"
  fi
}

r04() {
  start
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  UP_MS=$(elapsed_ms)
  if [ "$RC" -eq 0 ] && jqb '.ok == true and .data.result.state == "ready" and .data.result.ready == true' "$OUT"; then
    UP_OK=1
    ADDR=$(jqr '.data.result.address' "$OUT")
    MAC=$(jqr '.data.result.mac' "$OUT")
    BOOT_ID=$(jqr '.data.result.helper.boot_id' "$OUT")
    HELPER_PID=$(jqr '.data.result.helper.pid' "$OUT")
    pass "env up ready in ${UP_MS} ms (address=$ADDR mac=$MAC pid=$HELPER_PID)"
  else
    UP_OK=0
    fail "env up failed (rc=$RC, ${UP_MS} ms): $(head -c 800 "$OUT" "$ERR" 2>/dev/null | tr '\n' ' ')"
  fi
}

r48() {
  local missing="$TMP/definitely-missing-repo"
  rm -rf "$missing"
  local problems="" helpers_before helpers_after
  helpers_before=$(vm_helpers | wc -l | tr -d ' ')
  run_cli env up --name bad --repo "$missing" --cpus 2 --memory-mb 2048 --wait=60 --json
  if [ "$RC" -eq 0 ] || ! jqb '.ok == false' "$OUT"; then
    problems="$problems failure-envelope-rc:$RC"
  fi
  run_cli env status bad --json
  if [ "$RC" -eq 0 ]; then
    [ "$(jqr '.data.state' "$OUT")" = "failed" ] || problems="$problems record-state:$(jqr '.data.state' "$OUT")"
    jq -e '((.data.warnings // []) | join(" ")) | test("repo|missing|helper"; "i")' "$OUT" >/dev/null 2>&1 \
      || problems="$problems no-failure-reason"
  else
    problems="$problems no-failed-record-rc:$RC"
  fi
  helpers_after=$(vm_helpers | wc -l | tr -d ' ')
  [ "$helpers_after" -le "$helpers_before" ] || problems="$problems helper-residue"
  mkdir -p "$TMP/repo-bad"
  run_cli env up --name bad --repo "$TMP/repo-bad" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems retry-rc:$RC"
  fi
  run_cli env down bad --json >/dev/null 2>&1 || true
  run_cli env rm bad --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "env up --wait failure: non-zero/ok:false, failed record with reason, no helper; corrected retry and rm work"
  else
    fail "env up failure problems:$problems"
  fi
}

# ---------------------------------------------------------------------------
# R05-R11 workspace layout, network, idempotency, status, down/up
# ---------------------------------------------------------------------------

workspace_dir() { printf '%s/workspaces/dev' "$SYSEMBLE_HOME"; }
ws_field() { jq -r "$1" "$(workspace_dir)/workspace.json" 2>/dev/null; }
state_field() { jq -r "$1" "$(workspace_dir)/state.json" 2>/dev/null; }

require_up() {
  if [ "$UP_OK" -ne 1 ]; then
    skip "depends on R04 env up"
    return 1
  fi
  return 0
}

r57() {
  local yaml_dir="$TMP/repo/yaml-workspace" yaml="$TMP/repo/yaml-workspace/env.yaml"
  rm -rf "$yaml_dir"; mkdir -p "$yaml_dir"
  cat >"$yaml" <<'YAML'
apiVersion: sysemble/env/v1
name: yaml-workspace
runtime: vm
resources:
  cpus: 2
  memory_mb: 2048
repo:
  path: .
YAML
  local problems=""
  run_cli_timeout 330 env up --file "$yaml" --wait=300 --json
  local name; name=$(jqr '.data.result.name // empty' "$OUT")
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems up-rc:$RC name:$name"
  else
    run_cli_timeout 30 env down "$name" --json
    [ "$RC" -eq 0 ] || problems="$problems down-rc:$RC"
    run_cli_timeout 30 env rm "$name" --json >/dev/null 2>&1 || true
  fi
  if [ -z "$problems" ]; then
    pass "env up --file env.yaml: YAML repo/image resolution reached ready and was cleaned up ($name)"
  else
    fail "env up --file env.yaml problems:$problems: $(head -c 500 "$OUT" | tr '\n' ' ')"
  fi
}

r05() {
  require_up || return 0
  local w; w=$(workspace_dir)
  local problems=""
  for f in workspace.json state.json ownership.json vm-disk.img control/host_ed25519.pub; do
    [ -e "$w/$f" ] || problems="$problems missing:$f"
  done
  [ -L "$w/vm-disk.img" ] && problems="$problems vm-disk-is-symlink"
  local size blocks alloc
  size=$(file_bytes "$w/vm-disk.img" 2>/dev/null || echo 0)
  blocks=$(file_blocks "$w/vm-disk.img" 2>/dev/null || echo 0)
  alloc=$((blocks * 512))
  [ "$size" = "12884901888" ] || problems="$problems disk-size:$size"
  [ "$alloc" -lt 1610612736 ] || problems="$problems disk-allocated:$alloc"
  jqb '.name == "dev" and .state == "ready" and .cpus == 2 and .memory_mb == 2048' "$w/workspace.json" || problems="$problems workspace-fields"
  jqb ".address == \"$ADDR\" and .mac == \"$MAC\" and .session == \"m1\"" "$w/workspace.json" || problems="$problems workspace-address"
  jqb '.state == "running" and .paused == false and .ready == true' "$w/state.json" || problems="$problems state-fields"
  jqb '.owner == "agent"' "$w/ownership.json" || problems="$problems ownership"
  jqb ".leases.dev == \"$ADDR\"" "$SYSEMBLE_HOME/net/leases.json" || problems="$problems lease"
  [ "$(ws_field '.host_public_key')" = "$(cat "$w/control/host_ed25519.pub" 2>/dev/null | tr -d '\n')" ] || problems="$problems host-key"
  pgrep -P "$HOST_PID" -f 'sysemble-vm' 2>/dev/null | grep -qx "$HELPER_PID" || problems="$problems helper-parent"
  if [ -z "$problems" ]; then
    pass "K2 layout, sparse disk ($alloc bytes allocated), records, lease, host key, helper parent"
  else
    fail "K2 layout problems:$problems"
  fi
}

r06() {
  require_up || return 0
  local problems=""
  case "$ADDR" in 192.168.64.2[0-4][0-9]) ;; *) problems="$problems address-outside-.200-.249:$ADDR" ;; esac
  run_cli env exec --json -- sh -c 'ip -4 -o addr show scope global; echo ---; ip route; echo ---; pgrep -a dhclient || true'
  if [ "$RC" -ne 0 ]; then
    problems="$problems guest-ip-command-rc:$RC"
  else
    local ips; ips=$(jqr '.data.stdout' "$OUT" | sed -n '1,/^---$/p' | sed '$d')
    local count; count=$(printf '%s\n' "$ips" | grep -c 'inet ' || true)
    [ "$count" -eq 1 ] || problems="$problems global-address-count:$count"
    printf '%s\n' "$ips" | grep -q "inet $ADDR/" || problems="$problems guest-address-mismatch"
    printf '%s\n' "$ips" | grep -qi 'dhclient\|dhcp' && problems="$problems dhcp-process"
  fi
  if [ -z "$problems" ]; then
    pass "guest has one global address ($ADDR), no DHCP client"
  else
    fail "network problems:$problems"
  fi
}

r07() {
  require_up || return 0
  local old_boot old_pid
  old_boot=$(state_field '.boot_id'); old_pid=$(state_field '.pid')
  run_cli env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=120 --json
  local new_boot new_pid
  new_boot=$(jqr '.data.result.helper.boot_id' "$OUT"); new_pid=$(jqr '.data.result.helper.pid' "$OUT")
  if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$new_boot" = "$old_boot" ] && [ "$new_pid" = "$old_pid" ]; then
    pass "second env up is idempotent (boot_id and helper pid unchanged)"
  else
    fail "second env up not idempotent (rc=$RC boot=$old_boot/$new_boot pid=$old_pid/$new_pid)"
  fi
}

r08() {
  require_up || return 0
  local old_boot; old_boot=$(state_field '.boot_id')
  run_cli env up --name dev --repo "$TMP/repo" --cpus 4 --memory-mb 2048 --wait=120 --json
  local now_boot; now_boot=$(state_field '.boot_id')
  if [ "$RC" -ne 0 ] && jqb '.ok == false' "$OUT" && [ "$now_boot" = "$old_boot" ]; then
    pass "changed configuration rejected (rc=$RC), boot_id unchanged"
  else
    fail "changed configuration not rejected correctly (rc=$RC, boot=$old_boot/$now_boot)"
  fi
}

r09() {
  require_up || return 0
  local problems="" inspect_os="" inspect_uptime=""
  run_cli env status dev --json
  [ "$RC" -eq 0 ] && jqb ".data.name == \"dev\" and .data.state == \"ready\" and .data.address == \"$ADDR\"" "$OUT" || problems="$problems status"
  run_cli env list --json
  [ "$RC" -eq 0 ] && jqb '.data.envs | any(.name == "dev" and .state == "ready")' "$OUT" || problems="$problems list"
  run_cli env inspect dev --json
  if [ "$RC" -eq 0 ]; then
    jqb '.data.system.arch == "'"$GUEST_ARCH"'" and (.data.listening | any(.port == 22))' "$OUT" || problems="$problems inspect"
    inspect_os=$(jqr '.data.system.os' "$OUT")
    inspect_uptime=$(jqr '.data.uptime_s' "$OUT")
  else
    problems="$problems inspect-rc:$RC"
  fi
  # E02: status fields. Runtime state "ready" corresponds to M0 "running".
  run_cli env status dev --json
  if [ "$RC" -eq 0 ]; then
    jq -e --arg ref "$IMAGE_REF" --arg sha "$IMAGE_SHA" '
      .data.state == "ready" and .data.ready == true
      and (.data.mac | type == "string" and test("^02:([0-9a-f]{2}:){4}[0-9a-f]{2}$"))
      and .data.base.ref == $ref and .data.base.disk_sha256 == $sha
      and (.data.helper.boot_id | type == "string" and length > 0)
      and (has("spec") | not) and (has("ports") | not) and (has("profile") | not)' "$OUT" >/dev/null 2>&1 \
      || problems="$problems status-fields"
  else
    problems="$problems status-fields-rc:$RC"
  fi
  if [ -z "$problems" ]; then
    pass "status/list/inspect work ($inspect_os, uptime ${inspect_uptime}s)"
  else
    fail "status/list/inspect problems:$problems"
  fi
}

r58() {
  require_up || return 0
  local addr key known problems="" pwd_plain pwd_login pwd_interactive pwd_pty
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  run_cli env exec --json -- pwd
  pwd_plain=$(jqr '.data.stdout' "$OUT" | tr -d '\r\n')
  run_cli env exec --json -- bash -lc pwd
  pwd_login=$(jqr '.data.stdout' "$OUT" | tr -d '\r\n')
  run_cli env exec --json -- bash -lic pwd
  pwd_interactive=$(jqr '.data.stdout' "$OUT" | tr -d '\r\n')
  # On a terminal that can do it, bash writes ESC[?2004l in front of a command's
  # output, on the same line. ssh hands over the caller's TERM, so it is fixed
  # here: what is asked is the directory, not the terminal.
  pwd_pty=$(printf 'pwd\nexit\n' | TERM=dumb guest_ssh "$known" -tt -i "$key" -o BatchMode=yes -o ConnectTimeout=10 \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
    "dev@$addr" 2>/dev/null | tr -d '\r' | grep -x '/work' | head -n 1 || true)
  [ "$pwd_plain" = "/home/dev" ] || problems="$problems pwd:$pwd_plain"
  [ "$pwd_login" = "/home/dev" ] || problems="$problems login:$pwd_login"
  [ "$pwd_interactive" = "/work" ] || problems="$problems interactive:$pwd_interactive"
  [ "$pwd_pty" = "/work" ] || problems="$problems pty:$pwd_pty"
  if [ -z "$problems" ]; then
    pass "login dirs: pwd=/home/dev, bash -lc=/home/dev, bash -lic=/work, pty=/work"
  else
    fail "login dirs problems:$problems"
  fi
}

r59() {
  require_up || return 0
  local out who uid gid host_uid host_gid
  run_cli env exec --json -- sh -c 'id -un; id -u; id -g'
  out=$(jqr '.data.stdout' "$OUT")
  who=$(printf '%s\n' "$out" | sed -n '1p' | tr -d '\r')
  uid=$(printf '%s\n' "$out" | sed -n '2p' | tr -d '\r')
  gid=$(printf '%s\n' "$out" | sed -n '3p' | tr -d '\r')
  host_uid=$(id -u); host_gid=$(id -g)
  if [ "$who" = "dev" ] && [ "$uid" = "$host_uid" ] && [ "$gid" = "$host_gid" ]; then
    pass "guest identity: dev uid=$uid gid=$gid equals host $host_uid/$host_gid"
  else
    fail "guest identity mismatch: who=[$who] uid=[$uid] gid=[$gid] host=$host_uid/$host_gid"
  fi
}

r60() {
  require_up || return 0
  local problems=""
  run_cli env exec --json -- sudo -n true
  [ "$RC" -eq 0 ] || problems="$problems sudo-true-rc:$RC"
  run_cli env exec --json -- sudo -n id -u
  [ "$RC" -eq 0 ] || problems="$problems sudo-id-rc:$RC"
  [ "$(jqr '.data.stdout' "$OUT" | tr -d '\r\n')" = "0" ] || problems="$problems sudo-id:$(jqr '.data.stdout' "$OUT")"
  if [ -z "$problems" ]; then
    pass "passwordless sudo: sudo -n true ok, sudo -n id -u = 0"
  else
    fail "sudo problems:$problems"
  fi
}

r61() {
  require_up || return 0
  local addr key known procs
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  procs=$(guest_pgrep_marker "$addr" "$key" "$known" "sysemble")
  if [ -z "$procs" ]; then
    pass "guest has no persistent sysemble process while idle"
  else
    fail "guest has persistent sysemble process: $procs"
  fi
}

r62() {
  require_up || return 0
  run_cli env exec --json -- sh -c 'for t in rustc cargo cc gcc; do p=$(command -v "$t" 2>/dev/null || true); [ -z "$p" ] || echo "$t=$p"; done'
  local found; found=$(jqr '.data.stdout' "$OUT")
  if [ "$RC" -eq 0 ] && [ -z "$found" ]; then
    pass "guest has no rustc/cargo/cc/gcc before any project install"
  else
    fail "guest toolchain found: [$found] rc=$RC"
  fi
}

r63() {
  require_up || return 0
  cp "$ROOT/examples/env-basic/hello.sh" "$TMP/repo/hello.sh"
  chmod 755 "$TMP/repo/hello.sh"
  run_cli env exec --json -- bash /work/hello.sh
  local out; out=$(jqr '.data.stdout' "$OUT")
  if [ "$RC" -eq 0 ] \
    && printf '%s\n' "$out" | grep -q '^hostname:' \
    && printf '%s\n' "$out" | grep -q '^user:.*dev' \
    && printf '%s\n' "$out" | grep -q '^/work:.*writable'; then
    pass "examples/env-basic/hello.sh: hostname, dev, writable /work"
  else
    fail "hello.sh output mismatch rc=$RC: $(printf '%s' "$out" | head -c 500)"
  fi
}

r64() {
  require_up || return 0
  local problems="" up_pid rc out
  run_cli_timeout 30 env down sigint --json >/dev/null 2>&1 || true
  run_cli_timeout 30 env rm sigint --json >/dev/null 2>&1 || true
  # The CLI is started with SIGINT at its default, as it is for someone at a
  # terminal. A script started in the background (`... &` from another
  # non-interactive shell) has SIGINT ignored on entry, `set -m` cannot undo
  # that, and the CLI would inherit it: the signal below would then test
  # nothing (M2-9 saw exactly this: the CLI ran to ready and exited 0).
  # Python itself ignores SIGPIPE and SIGXFSZ; those go back to default too.
  set -m
  SYSEMBLE_SESSION=m1 python3 -c 'import os, signal, sys
for s in (signal.SIGINT, signal.SIGPIPE, signal.SIGXFSZ):
    signal.signal(s, signal.SIG_DFL)
os.execv(sys.argv[1], sys.argv[1:])' "$CLI" env up --name sigint --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json \
    >"$TMP/evidence/sigint-up.out" 2>"$TMP/evidence/sigint-up.err" &
  up_pid=$!
  set +m
  local deadline=$(( $(date +%s) + 15 )) started=0
  while [ "$(date +%s)" -le "$deadline" ]; do
    if vm_helpers sigint >/dev/null; then started=1; break; fi
    sleep 0.1
  done
  if [ "$started" -ne 1 ]; then
    problems="$problems up-not-started"
    kill -TERM "$up_pid" 2>/dev/null || true
    wait "$up_pid" 2>/dev/null || true
  else
    kill -INT "$up_pid" 2>/dev/null || true
    deadline=$(( $(date +%s) + 15 ))
    while kill -0 "$up_pid" 2>/dev/null && [ "$(date +%s)" -le "$deadline" ]; do sleep 0.1; done
    if kill -0 "$up_pid" 2>/dev/null; then
      problems="$problems up-did-not-exit"
      kill -TERM "$up_pid" 2>/dev/null || true; sleep 1; kill -KILL "$up_pid" 2>/dev/null || true
      wait "$up_pid" 2>/dev/null || true
    else
      wait "$up_pid" 2>/dev/null; rc=$?
      [ "$rc" -eq 130 ] || problems="$problems up-rc:$rc"
    fi
    local state="" status_rc
    deadline=$(( $(date +%s) + 120 ))
    while [ "$(date +%s)" -le "$deadline" ]; do
      run_cli_timeout 10 env status sigint --json
      status_rc=$RC
      if [ "$status_rc" -eq 0 ]; then
        state=$(jqr '.data.state' "$OUT")
        case "$state" in ready|failed|stopped) break ;; esac
      else
        # K16: read-only status must answer even while the helper is briefly
        # unresponsive; a non-zero status poll is a hard failure.
        state="status-rc:$status_rc"
        problems="$problems status-rc:$status_rc"
        break
      fi
      sleep 0.2
    done
    if [ "$state" != "ready" ]; then
      problems="$problems status-not-ready:$state"
      cp "$SYSEMBLE_HOME/workspaces/sigint/workspace.json" "$TMP/evidence/sigint-workspace.json" 2>/dev/null || true
      local sig_job=""
      for f in "$SYSEMBLE_HOME"/jobs/*/job.json; do
        [ -f "$f" ] || continue
        jq -e '.env == "sigint" and .kind == "env.up"' "$f" >/dev/null 2>&1 || continue
        sig_job=$(jq -r '.job' "$f"); break
      done
      if [ -n "$sig_job" ]; then
        run_cli_timeout 20 job status "$sig_job" --json
        cp "$OUT" "$TMP/evidence/sigint-job-status.json" 2>/dev/null || true
      fi
    fi
    local down_ok=0 down_code="" down_busy=0
    deadline=$(( $(date +%s) + 60 ))
    while [ "$(date +%s)" -le "$deadline" ]; do
      run_cli_timeout 30 env down sigint --json
      if [ "$RC" -eq 0 ]; then down_ok=1; break; fi
      down_code=$(jqr '.error.code' "$OUT")
      [ "$down_code" = "SYSEMBLE_BUSY" ] || break
      local busy_msg; busy_msg=$(jqr '.error.message' "$OUT")
      printf '%s' "$busy_msg" | grep -Eq 'j[a-z0-9]{10}' || problems="$problems busy-no-job-id"
      printf '%s' "$busy_msg" | grep -qi 'job cancel' || problems="$problems busy-no-job-cancel"
      down_busy=$((down_busy + 1))
      sleep 0.2
    done
    printf 'sigint observation: exit=130 status=%s down_busy_retries=%d down_rc=%s code=%s\n' "$state" "$down_busy" "$RC" "$down_code" >>"$TMP/evidence/sigint-observation.txt"
    [ "$down_ok" -eq 1 ] || problems="$problems down-rc:$RC/$down_code"
    deadline=$(( $(date +%s) + 5 ))
    while vm_helpers sigint >/dev/null && [ "$(date +%s)" -le "$deadline" ]; do sleep 0.1; done
    vm_helpers sigint >/dev/null && problems="$problems helper-survived-down"
    run_cli_timeout 330 env up --name sigint --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
    if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; then
      local count; count=$(vm_helpers sigint | wc -l | tr -d ' ')
      [ "$count" = "1" ] || problems="$problems reup-helper-count:$count"
    else
      problems="$problems reup-rc:$RC"
    fi
    run_cli_timeout 30 env down sigint --json >/dev/null 2>&1 || true
    run_cli_timeout 30 env rm sigint --json >/dev/null 2>&1 || true
  fi
  if [ -z "$problems" ]; then
    pass "SIGINT during readiness: CLI exit 130; status consistent; down; re-up ready; no extra sigint helper"
  else
    fail "SIGINT readiness problems:$problems"
  fi
}

r66() {
  require_up || return 0
  local ipfile="$SYSEMBLE_HOME/workspaces/dev/control/ip.txt" ip bridge bip mask prefix dec net guest
  ip=$(cat "$ipfile" 2>/dev/null | tr -d '\r\n')
  bridge=$(host_bridge)
  [ -n "$bridge" ] || bridge="192.168.64.1 0xffffff00"
  bip=$(printf '%s' "$bridge" | awk '{print $1}')
  mask=$(printf '%s' "$bridge" | awk '{print $2}')
  dec=$((16#${mask#0x}))
  prefix=0; local m=$dec
  while [ "$m" -ne 0 ]; do prefix=$((prefix+1)); m=$(( (m << 1) & 0xffffffff )); done
  ip_int() { IFS=. read -r a b c d <<<"$1"; echo $(( (a<<24)|(b<<16)|(c<<8)|d )); }
  net=$(( $(ip_int "$bip") & dec )); guest=$(( $(ip_int "$ip") & dec ))
  if [ -n "$ip" ] && [ "$net" -eq "$guest" ]; then
    pass "control/ip.txt=$ip is inside $HOST_NET $bip/$prefix"
  else
    fail "control/ip.txt outside bridge: ip=[$ip] bridge=$bip/$prefix net=$net guest=$guest"
  fi
}

r67() {
  require_up || return 0
  run_cli env exec --json -- sh -c 'sudo -n sshd -T 2>/dev/null | grep -i persourcepenalties'
  local line; line=$(jqr '.data.stdout' "$OUT")
  if [ "$RC" -eq 0 ] && printf '%s\n' "$line" | grep -Eiq '^[[:space:]]*persourcepenalties[[:space:]]+no[[:space:]]*$'; then
    pass "guest sshd -T reports persourcepenalties no"
  else
    fail "guest sshd persourcepenalties mismatch rc=$RC line=[$line]"
  fi
}

r10() {
  require_up || return 0
  run_cli env exec --json -- sh -c 'printf persist > /home/dev/persist'
  local disk="$SYSEMBLE_HOME/workspaces/dev/vm-disk.img" inode_before inode_after
  inode_before=$(file_inode "$disk" 2>/dev/null || echo missing)
  start
  run_cli_timeout 30 env down dev --json
  local down_ms; down_ms=$(elapsed_ms)
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems down-rc:$RC"
  [ "$(state_field '.shutdown_graceful')" = "true" ] || problems="$problems shutdown-not-graceful"
  vm_helpers >/dev/null && problems="$problems helper-still-running"
  [ -f "$disk" ] || problems="$problems vm-disk-missing"
  inode_after=$(file_inode "$disk" 2>/dev/null || echo missing)
  [ "$inode_after" = "$inode_before" ] || problems="$problems disk-inode:$inode_before/$inode_after"
  run_cli_timeout 30 env down dev --json
  [ "$RC" -eq 0 ] || problems="$problems second-down-rc:$RC"
  if [ -z "$problems" ]; then
    pass "env down stopped the guest gracefully in ${down_ms} ms; second down is idempotent"
  else
    fail "env down problems:$problems"
  fi
}

r11() {
  require_up || return 0
  local old_boot; old_boot=$(state_field '.boot_id')
  local disk="$SYSEMBLE_HOME/workspaces/dev/vm-disk.img" inode_before inode_after
  inode_before=$(file_inode "$disk" 2>/dev/null || echo missing)
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  inode_after=$(file_inode "$disk" 2>/dev/null || echo missing)
  local new_boot; new_boot=$(jqr '.data.result.helper.boot_id' "$OUT")
  local new_addr; new_addr=$(jqr '.data.result.address' "$OUT")
  local new_mac; new_mac=$(jqr '.data.result.mac' "$OUT")
  run_cli env exec --json -- sh -c 'cat /home/dev/persist'
  local persisted; persisted=$(jqr '.data.stdout' "$OUT")
  if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$new_boot" != "$old_boot" ] && [ "$new_addr" = "$ADDR" ] && [ "$new_mac" = "$MAC" ] && [ "$persisted" = "persist" ] && [ "$inode_after" = "$inode_before" ]; then
    pass "env up after down kept address=$ADDR mac=$MAC, /home data and vm-disk.img inode; new boot_id"
  else
    fail "restart changed identity/disk/home (rc=$RC boot=$old_boot/$new_boot addr=$new_addr mac=$new_mac persist=$persisted inode=$inode_before/$inode_after)"
  fi
}

# ---------------------------------------------------------------------------
# R12-R19 exec / run / time
# ---------------------------------------------------------------------------

r12() {
  require_up || return 0
  local problems=""
  run_cli env exec --json -- true
  [ "$RC" -eq 0 ] && jqr '.data.exit_code' "$OUT" | grep -qx 0 || problems="$problems exit0"
  run_cli env exec --json -- sh -c 'echo out; echo err >&2; exit 3'
  [ "$RC" -eq 3 ] || problems="$problems exit3-rc:$RC"
  [ "$(jqr '.data.stdout' "$OUT")" = "out" ] || problems="$problems stdout-separation"
  [ "$(jqr '.data.stderr' "$OUT")" = "err" ] || problems="$problems stderr-separation"
  run_cli env exec --json -- sh -c 'kill -TERM $$'
  [ "$RC" -eq 143 ] || problems="$problems signal-rc:$RC"
  if [ -z "$problems" ]; then
    pass "exec: exit 0 and 3, stdout/stderr separate, signal exit 143"
  else
    fail "exec exit/streams problems:$problems"
  fi
}

r13() {
  require_up || return 0
  local problems=""
  run_cli env exec --json -- sh -c 'printf "[%s]" "$@"' sh 'a b' 'q"uote' '$HOME' 'line1
line2' ''
  [ "$RC" -eq 0 ] || problems="$problems argv-rc:$RC"
  local got; got=$(jqr '.data.stdout' "$OUT")
  local want=$'[a b][q"uote][$HOME][line1\nline2][]'
  [ "$got" = "$want" ] || problems="$problems argv-got:[$got]"
  run_cli env exec --json --env FOO=bar -- sh -c 'printf "%s" "$FOO"'
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.stdout' "$OUT")" = "bar" ] || problems="$problems env-var"
  run_cli env exec --json -- sh -c 'printf "%s/%s" "$(pwd)" "$(id -un)"'
  [ "$(jqr '.data.stdout' "$OUT")" = "/home/dev/dev" ] || problems="$problems cwd-user:$(jqr '.data.stdout' "$OUT")"
  if [ -z "$problems" ]; then
    pass "exec preserves spaces/quotes/\$/newline/empty args, --env, cwd=/home/dev, user=dev"
  else
    fail "exec argv/env/cwd problems:$problems"
  fi
}

r14() {
  require_up || return 0
  local problems="" expected="$TMP/evidence/expected-big-a" expected_err="$TMP/evidence/expected-big-b" expected_raw="$TMP/evidence/expected-raw"
  yes A | head -c 5242880 >"$expected"
  yes B | head -c 5242880 >"$expected_err"
  printf '\377\376abc' >"$expected_raw"

  run_cli env exec --json -- sh -c 'yes A | head -c 5242880 > /tmp/big-a; sha256sum /tmp/big-a'
  local guest_hash; guest_hash=$(jqr '.data.stdout' "$OUT" | sed 's/ .*//')
  run_cli env exec -- cat /tmp/big-a
  local host_hash; host_hash=$($SHA256 "$OUT" | awk '{print $1}')
  [ "$RC" -eq 0 ] || problems="$problems stdout-rc:$RC"
  cmp -s "$OUT" "$expected" || problems="$problems stdout-not-byte-identical"
  [ "$guest_hash" = "$host_hash" ] || problems="$problems stdout-hash:$guest_hash/$host_hash"

  run_cli env exec --json -- sh -c 'yes B | head -c 5242880 > /tmp/big-b; sha256sum /tmp/big-b'
  local guest_err_hash; guest_err_hash=$(jqr '.data.stdout' "$OUT" | sed 's/ .*//')
  run_cli env exec -- sh -c 'cat /tmp/big-b >&2'
  local host_err_hash; host_err_hash=$($SHA256 "$ERR" | awk '{print $1}')
  [ "$RC" -eq 0 ] || problems="$problems stderr-rc:$RC"
  cmp -s "$ERR" "$expected_err" || problems="$problems stderr-not-byte-identical"
  [ "$guest_err_hash" = "$host_err_hash" ] || problems="$problems stderr-hash:$guest_err_hash/$host_err_hash"

  run_cli env exec -- sh -c "printf '\377\376abc' > /tmp/raw"
  run_cli env exec -- sh -c 'cat /tmp/raw'
  [ "$RC" -eq 0 ] || problems="$problems raw-rc:$RC"
  cmp -s "$OUT" "$expected_raw" || problems="$problems non-utf8-or-newline-mismatch"
  if [ -z "$problems" ]; then
    pass "non-JSON exec: 5 MiB stdout and 5 MiB stderr byte-identical to guest files; non-UTF-8/no-newline sample exact"
  else
    fail "non-JSON full output problems:$problems"
  fi
}

r40() {
  require_up || return 0
  local problems="" tail_out tail_err
  run_cli env exec --json -- cat /tmp/big-a
  [ "$RC" -eq 0 ] || problems="$problems stdout-rc:$RC"
  local big_json=$OUT
  local len drop; len=$(jq -j '.data.stdout' "$big_json" | wc -c | tr -d ' '); drop=$(jqr '.data.stdout_dropped_bytes' "$big_json")
  local host_tail; host_tail=$(jq -j '.data.stdout' "$big_json" 2>/dev/null | $SHA256 | awk '{print $1}')
  run_cli env exec -- sh -c 'tail -c 262144 /tmp/big-a | sha256sum'
  tail_out=$(awk 'NR==1{print $1}' "$OUT")
  [ "$len" = "262144" ] || problems="$problems stdout-length:$len"
  [ "$drop" = "4980736" ] || problems="$problems stdout-drop:$drop"
  [ -n "$tail_out" ] && [ "$tail_out" = "$host_tail" ] || problems="$problems stdout-tail-hash"

  run_cli env exec --json -- sh -c 'cat /tmp/big-b >&2'
  len=$(jq -j '.data.stderr' "$OUT" | wc -c | tr -d ' '); drop=$(jqr '.data.stderr_dropped_bytes' "$OUT")
  # The guest file is on stdout; recompute the intended stderr tail from the known B stream.
  tail_err=$(yes B | head -c 262144 | $SHA256 | awk '{print $1}')
  host_tail=$(jq -j '.data.stderr' "$OUT" 2>/dev/null | $SHA256 | awk '{print $1}')
  [ "$len" = "262144" ] || problems="$problems stderr-length:$len"
  [ "$drop" = "4980736" ] || problems="$problems stderr-drop:$drop"
  [ "$tail_err" = "$host_tail" ] || problems="$problems stderr-tail-hash"
  if [ -z "$problems" ]; then
    pass "JSON exec: each stream keeps the last 256 KiB and reports 4,980,736 dropped bytes; tails match"
  else
    fail "JSON truncation problems:$problems"
  fi
}

r15() {
  require_up || return 0
  start
  local marker="m1e15f-r15-$$"
  run_cli_timeout 10 env exec --timeout 2 --json -- sh -c "sleep 60; : # $marker"
  local timeout_ms; timeout_ms=$(elapsed_ms)
  local problems=""
  [ "$RC" -eq 70 ] || problems="$problems rc:$RC"
  [ "$timeout_ms" -le 5000 ] || problems="$problems slow-timeout:${timeout_ms}ms"
  jqb '.error.code == "SYSEMBLE_TIMEOUT"' "$OUT" || problems="$problems error-code"
  local pids=""
  for _ in $(seq 1 20); do
    pids=$(guest_pgrep_dev "$marker")
    [ -z "$pids" ] && break
    sleep 0.1
  done
  [ -z "$pids" ] || problems="$problems process-still-running:$pids"
  if [ -z "$problems" ]; then
    pass "exec timeout returned SYSEMBLE_TIMEOUT in ${timeout_ms} ms and killed sleep 60"
  else
    fail "exec timeout problems:$problems"
  fi
}

disconnect_case() { # name marker argv...
  local name=$1 marker=$2; shift 2
  local problems=""
  run_cli env up --name "$name" --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT"; then
    fail "$name: env up failed (rc=$RC)"
    return 0
  fi
  local log="$TMP/evidence/disconnect-$name.log"
  ( cd "$TMP/repo" && exec "$CLI" env exec "$name" --json -- "$@" ) >"$log" 2>&1 &
  local cpid=$!
  sleep 1
  kill -9 "$cpid" 2>/dev/null || true
  wait "$cpid" 2>/dev/null || true
  local cut="$SYSEMBLE_HOME/workspaces/$name"
  local addr key known seen=0
  addr=$(jq -r '.address // empty' "$cut/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$cut/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$cut/workspace.json" 2>/dev/null)
  local deadline=$(( $(date +%s) + 20 ))
  while [ "$(date +%s)" -lt "$deadline" ]; do
    local direct=""
    if [ -n "$addr" ] && [ -n "$key" ] && [ -n "$known" ]; then
      direct=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
    fi
    if [ -z "$direct" ]; then seen=1; break; fi
    sleep 0.5
  done
  [ "$seen" -eq 1 ] || problems="$problems guest-process-still-running"
  run_cli env exec "$name" --json -- true
  if [ "$RC" -eq 75 ]; then
    problems="$problems workspace-busy-after-disconnect"
  elif [ "$RC" -ne 0 ]; then
    problems="$problems next-exec-rc:$RC"
  fi
  run_cli env down "$name" --json >/dev/null 2>&1 || true
  run_cli env rm "$name" --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "$name: client disconnect stopped the guest process group; next exec was not busy"
  else
    fail "$name disconnect problems:$problems"
  fi
}

r16() {
  disconnect_case cut '^sleep 60$' sleep 60
}

r41() {
  disconnect_case cut2 'while true; do echo tick' sh -c 'while true; do echo tick; sleep 0.05; done'
}

r17() {
  require_up || return 0
  local durations="$TMP/evidence/durations.txt"
  : >"$durations"
  local ok=1
  for _ in $(seq 1 30); do
    run_cli env exec --json -- true
    if [ "$RC" -ne 0 ]; then ok=0; break; fi
    jqr '.data.duration_ms' "$OUT" >>"$durations"
  done
  local median
  median=$(sort -n "$durations" | awk '{a[NR]=$1} END {if (NR==0) print "n/a"; else if (NR%2) print a[(NR+1)/2]; else print (a[NR/2]+a[NR/2+1])/2}')
  run_cli env exec --json -- sh -c 'sudo journalctl -u ssh --no-pager -n 300 2>/dev/null | grep -iE "failed|authentication failure" || true'
  local auth_failures; auth_failures=$(jqr '.data.stdout' "$OUT")
  if [ "$ok" -eq 1 ] && [ -z "$auth_failures" ]; then
    pass "30 short execs succeeded; median ${median} ms; no ssh auth failures"
  else
    fail "30-exec run failed (ok=$ok) or sshd logged failures: $(printf '%s' "$auth_failures" | head -c 300)"
  fi
}

r18() {
  require_up || return 0
  local script="$TMP/evidence/steps.sh"
  cat >"$script" <<'SCRIPT'
#@step one
cd /tmp
X=hello
echo "one:$X"
#@step two
echo "two:$X:$(pwd)"
#@step three
echo "three" >&2
exit 7
#@step four
echo "four should not run"
SCRIPT
  run_cli env run --json "$script"
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems rc:$RC"
  [ "$(jqr '.data.steps | length' "$OUT")" = "3" ] || problems="$problems step-count"
  [ "$(jqr '.data.failed' "$OUT")" = "true" ] || problems="$problems failed-flag"
  [ "$(jqr '.data.steps[0].name' "$OUT")" = "one" ] || problems="$problems step1-name"
  [ "$(jqr '.data.steps[1].stdout' "$OUT")" = "two:hello:/tmp" ] || problems="$problems shared-state"
  [ "$(jqr '.data.steps[2].exit_code' "$OUT")" = "7" ] || problems="$problems step3-exit"
  if [ -z "$problems" ]; then
    pass "env run: 3 steps, shared cd/var, stops at step 3 (exit 7), per-step timing present"
  else
    fail "env run problems:$problems"
  fi
}

r19() {
  require_up || return 0
  # Between two looks at the host's own clock, in milliseconds: how far the
  # guest's is before the first (behind) or after the second (ahead).
  local first guest_ms last behind ahead
  first=$(now_ms)
  run_cli env exec --json -- date +%s%3N
  last=$(now_ms)
  guest_ms=$(jqr '.data.stdout' "$OUT")
  case "$guest_ms" in
    ''|*[!0-9]*) fail "guest clock command failed (rc=$RC, out=$(head -c 200 "$OUT" | tr '\n' ' '))"; return 0 ;;
  esac
  behind=$((first - guest_ms)); [ "$behind" -gt 0 ] || behind=0
  ahead=$((guest_ms - last)); [ "$ahead" -gt 0 ] || ahead=0
  if [ "$behind" -le 2000 ] && [ "$ahead" -le 2000 ]; then
    pass "the guest's clock is at most $behind ms behind and $ahead ms ahead of the host's"
  else
    fail "the guest's clock is $behind ms behind, $ahead ms ahead (host=$first..$last guest=$guest_ms)"
  fi
}

r20() {
  require_up || return 0
  rm -f "$TMP/repo/guest-created" "$TMP/repo/host-owned.txt"
  printf 'host-owned\n' >"$TMP/repo/host-owned.txt"
  local repo_uid repo_gid
  repo_uid=$(file_uid "$TMP/repo")
  repo_gid=$(file_gid "$TMP/repo")
  run_cli env exec --json -- sh -c 'printf guest > /work/guest-created; stat -c "%U %a" /work/guest-created; test -r /work/guest-created && test -w /work/guest-created && echo rw-ok'
  local guest_line guest_owner guest_mode guest_rw
  guest_line=$(jqr '.data.stdout' "$OUT" | sed -n '1p')
  guest_owner=$(printf '%s' "$guest_line" | awk '{print $1}')
  guest_mode=$(printf '%s' "$guest_line" | awk '{print $2}')
  guest_rw=$(jqr '.data.stdout' "$OUT" | sed -n '2p')
  local host_uid host_gid
  host_uid=$(file_uid "$TMP/repo/guest-created" 2>/dev/null || echo missing)
  host_gid=$(file_gid "$TMP/repo/guest-created" 2>/dev/null || echo missing)
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems exec-rc:$RC"
  [ "$guest_owner" = "dev" ] || problems="$problems guest-owner:$guest_owner"
  run_cli env exec --json -- stat -c '%U' /work/host-owned.txt
  local host_file_owner; host_file_owner=$(jqr '.data.stdout' "$OUT" | tr -d '\r\n')
  [ "$RC" -eq 0 ] && [ "$host_file_owner" = "dev" ] || problems="$problems host-file-guest-owner:$host_file_owner"
  case "$guest_mode" in 6*|7*) ;; *) problems="$problems guest-mode:$guest_mode" ;; esac
  [ "$guest_rw" = "rw-ok" ] || problems="$problems guest-rw:$guest_rw"
  [ "$host_uid" = "$repo_uid" ] || problems="$problems host-uid:$host_uid/$repo_uid"
  [ "$host_gid" = "$repo_gid" ] || problems="$problems host-gid:$host_gid/$repo_gid"
  if [ -z "$problems" ]; then
    pass "/work new file: guest owner=dev, user rw; host $host_uid:$host_gid equals repo $repo_uid:$repo_gid (dir group inheritance)"
  else
    fail "/work ownership problems:$problems"
  fi
}

# ---------------------------------------------------------------------------
# R21-R24 jobs / checkpoint / restore / reset
# ---------------------------------------------------------------------------

wait_job_terminal() { # job max-seconds
  local job=$1 deadline=$(( $(date +%s) + ${2:-30} )) state=""
  while [ "$(date +%s)" -lt "$deadline" ]; do
    run_cli job status "$job" --json
    state=$(jqr '.data.state' "$OUT")
    case "$state" in running|queued) sleep 0.3 ;; *) printf '%s' "$state"; return 0 ;; esac
  done
  printf '%s' "$state"
  return 1
}

r21() {
  require_up || return 0
  local problems="" job state
  start

  # Command-type task with exit 5.
  run_cli env exec --detach --json -- sh -c 'sleep 2; echo "job out"; echo "job err" >&2; exit 5'
  job=$(jqr '.data.job' "$OUT")
  [ -n "$job" ] || problems="$problems no-job"
  state=$(wait_job_terminal "$job" 30) || problems="$problems wait5-timeout"
  [ "$state" = "failed" ] || problems="$problems status5-state:$state"
  run_cli job status "$job" --json
  [ "$(jqr '.data.exit_code' "$OUT")" = "5" ] || problems="$problems status5-exit:$(jqr '.data.exit_code' "$OUT")"
  run_cli job logs "$job" --json
  jqb '.data.stdout | contains("job out")' "$OUT" || problems="$problems logs5-stdout"
  jqb '.data.stderr | contains("job err")' "$OUT" || problems="$problems logs5-stderr"
  run_cli job logs --tail 1 "$job" --json
  jqb '.data.stdout | contains("job out")' "$OUT" || problems="$problems logs5-tail"
  run_cli_timeout 30 job wait --timeout 10 "$job" --json
  [ "$RC" -eq 5 ] || problems="$problems wait5-rc:$RC"
  jqb ".ok == true and .data.exit_code == 5" "$OUT" || problems="$problems wait5-envelope"
  run_cli env exec --json -- sudo sh -c "cat /var/tmp/sysemble-jobs/$job.out"
  jqb '.data.stdout | contains("job out")' "$OUT" || problems="$problems guest-log-out"
  run_cli env exec --json -- sudo sh -c "cat /var/tmp/sysemble-jobs/$job.err"
  jqb '.data.stdout | contains("job err")' "$OUT" || problems="$problems guest-log-err"

  # Exit 0 control.
  run_cli env exec --detach --json -- sh -c 'sleep 1; echo zero; exit 0'
  job=$(jqr '.data.job' "$OUT")
  state=$(wait_job_terminal "$job" 30) || problems="$problems wait0-timeout"
  [ "$state" = "succeeded" ] || problems="$problems status0-state:$state"
  run_cli_timeout 30 job wait --timeout 10 "$job" --json
  [ "$RC" -eq 0 ] || problems="$problems wait0-rc:$RC"
  jqb '.ok == true and .data.exit_code == 0' "$OUT" || problems="$problems wait0-envelope"

  # Cancel a running task.
  run_cli env exec --detach --json -- sleep 30
  job=$(jqr '.data.job' "$OUT")
  sleep 1
  run_cli job cancel "$job" --json
  [ "$RC" -eq 0 ] || problems="$problems cancel-rc:$RC"
  state=$(wait_job_terminal "$job" 10) || problems="$problems cancel-terminal-timeout"
  [ "$state" = "cancelled" ] || problems="$problems cancel-state:$state"
  run_cli job status "$job" --json
  jqb '.data.error.code == "SYSEMBLE_CANCELLED"' "$OUT" || problems="$problems cancel-error-code"
  run_cli_timeout 30 job wait --timeout 10 "$job" --json
  [ "$RC" -ne 0 ] || problems="$problems wait-cancelled-rc0"

  # Arguments and --env.
  run_cli env exec --detach --env FOO=bar --json -- sh -c 'printf "%s|%s|%s" "$1" "$2" "$FOO"' sh 'a b' 'q"uote'
  job=$(jqr '.data.job' "$OUT")
  wait_job_terminal "$job" 20 >/dev/null || problems="$problems args-timeout"
  run_cli job logs "$job" --json
  [ "$(jqr '.data.stdout' "$OUT")" = 'a b|q"uote|bar' ] || problems="$problems args-env:$(jqr '.data.stdout' "$OUT")"

  local r21_ms; r21_ms=$(elapsed_ms)
  if [ -z "$problems" ]; then
    pass "jobs: exit-5 failed/5, wait rc5 ok, logs/tail, exit-0 control, cancel=SYSEMBLE_CANCELLED, args/env; wall ${r21_ms} ms"
  else
    fail "job problems:$problems (wall ${r21_ms} ms)"
  fi
}

r22() {
  require_up || return 0
  local problems="" attempts="$TMP/evidence/checkpoints.txt" ck_ok=1
  local before_count="" after_count=""
  : >"$attempts"
  run_cli_timeout 30 env checkpoint list dev --json
  if [ "$RC" -ne 0 ]; then
    problems="$problems before-list-rc:$RC"
  else
    before_count=$(jqr '.data.checkpoints | length' "$OUT")
    case "$before_count" in ''|*[!0-9]*) problems="$problems before-count:$before_count"; before_count=0 ;; esac
  fi
  run_cli env exec --detach --json -- sh -c 'while true; do date >> /home/dev/writer.log; sleep 0.1; done'
  local writer; writer=$(jqr '.data.job' "$OUT")
  for n in 1 2 3 4 5; do
    start
    run_cli_timeout 30 env checkpoint dev --label "round-$n" --json
    local ms freeze pause clone phase_ok=1
    ms=$(elapsed_ms)
    freeze=$(jqr '.data.freeze_ms' "$OUT")
    pause=$(jqr '.data.pause_ms' "$OUT")
    clone=$(jqr '.data.clone_ms' "$OUT")
    checkpoint_phases_ok "$freeze" "$pause" "$clone" || phase_ok=0
    printf '%d rc=%s total_ms=%s freeze_ms=%s pause_ms=%s clone_ms=%s id=%s\n' \
      "$n" "$RC" "$ms" "$freeze" "$pause" "$clone" "$(jqr '.data.checkpoint' "$OUT")" >>"$attempts"
    [ "$RC" -eq 0 ] || { ck_ok=0; problems="$problems checkpoint$n-rc:$RC"; }
    [ "$phase_ok" -eq 1 ] || { ck_ok=0; problems="$problems checkpoint$n-phases:$freeze/$pause/$clone"; }
  done
  run_cli_timeout 30 env checkpoint list dev --json
  if [ "$RC" -ne 0 ]; then
    problems="$problems after-list-rc:$RC"
  else
    after_count=$(jqr '.data.checkpoints | length' "$OUT")
    case "$after_count" in ''|*[!0-9]*) problems="$problems after-count:$after_count" ;; esac
    if [ -n "$before_count" ] && [ -n "$after_count" ]; then
      [ "$after_count" -eq $((before_count + 5)) ] || problems="$problems checkpoint-count:$before_count/$after_count"
    fi
    jq -e '([.data.checkpoints[].id] | length) == ([.data.checkpoints[].id] | unique | length)' "$OUT" >/dev/null 2>&1 \
      || problems="$problems checkpoint-ids-not-unique"
    local new_ids id disk size
    new_ids=$(awk -F'id=' '/id=/{print $2}' "$attempts" | awk '{print $1}')
    for id in $new_ids; do
      disk="$SYSEMBLE_HOME/workspaces/dev/checkpoints/$id/disk.img"
      if [ ! -f "$disk" ]; then
        problems="$problems checkpoint-disk-missing:$id"
        continue
      fi
      size=$(file_bytes "$disk" 2>/dev/null || echo 0)
      case "$size" in ''|*[!0-9]*) problems="$problems checkpoint-disk-size:$id:$size" ;; *) [ "$size" -gt 0 ] || problems="$problems checkpoint-disk-empty:$id" ;; esac
    done
  fi
  local median="n/a"
  if [ "$ck_ok" -eq 1 ]; then
    local totals
    totals=$(awk -F'total_ms=' '/total_ms=/{print $2}' "$attempts" | awk '{print $1}')
    median=$(printf '%s\n' "$totals" | sort -n | awk '{a[NR]=$1} END {if (NR%2) print a[(NR+1)/2]; else print (a[NR/2]+a[NR/2+1])/2}')
    [ "$median" -le 500 ] || problems="$problems median-too-slow:${median}ms"
  else
    problems="$problems checkpoints-failed"
  fi
  local post=""
  run_cli env exec --json -- sh -c 'touch /home/dev/after-checkpoint'
  [ "$RC" -eq 0 ] || post="$post vm-not-writable"
  [ "$(state_field '.paused')" = "false" ] || post="$post vm-left-paused"
  run_cli env exec --json -- sh -c 'date +%s'
  local guest_s host_s delta
  guest_s=$(jqr '.data.stdout' "$OUT" | head -n 1); host_s=$(date +%s)
  case "$guest_s" in ''|*[!0-9]*) post="$post clock-unreadable" ;; *) delta=$((guest_s-host_s)); [ "$delta" -lt 0 ] && delta=$((-delta)); [ "$delta" -le 2 ] || post="$post clock-delta:$delta" ;; esac
  run_cli job status "$writer" --json
  jqb '.data.state == "running" or .data.state == "succeeded"' "$OUT" || post="$post writer-job-disturbed"
  if [ -z "$problems" ] && [ -z "$post" ]; then
    pass "5 checkpoints succeeded; median total ${median} ms (target <=500); phases: $(head -n 2 "$attempts" | tr '\n' ' ')"
  else
    fail "checkpoint problems:$problems post:$post; see $attempts: $(head -n 2 "$attempts" | tr '\n' ' ')"
  fi
  run_cli job cancel "$writer" --json >/dev/null 2>&1 || true
}

r23() {
  require_up || return 0
  local disk
  disk=$(find "$SYSEMBLE_HOME/workspaces/dev/checkpoints" -name disk.img -type f 2>/dev/null | sort | tail -n 1)
  if [ -z "$disk" ]; then skip "no checkpoint disk to fsck (R22 failed)"; return 0; fi
  use_fsck_toolchain
  if ! command -v cargo >/dev/null 2>&1; then
    skip "cargo is not available; cannot run tests/real_runner_fsck.rs"
    return 0
  fi
  local check_home="$TMP/fsck-home" live="$TMP/evidence/fsck-live.img" log="$TMP/evidence/fsck.log"
  rm -rf "$check_home"; mkdir -p "$check_home"
  rm -f "$live"
  clone_file "$SYSEMBLE_HOME/workspaces/dev/vm-disk.img" "$live"
  (
    use_fsck_toolchain
    export M19_CHECK_HOME="$check_home"
    export M19_IMAGE_ROOT="$TMP/image-root"
    export M19_CHECKPOINT_DISK="$disk"
    export M19_LIVE_COPY="$live"
    export M19_HELPER="$HELPER"
    export M19_GUEST_TOOL="$GUEST_TOOL"
    cd "$ROOT"
    cargo test -p sysemble-runtime --test real_runner_fsck --offline -- --ignored --nocapture
  ) >"$log" 2>&1
  local rc=$? line
  line=$(grep '=== checkpoint' "$log" | tail -n 1)
  if [ "$rc" -ne 0 ]; then
    fail "real_runner_fsck failed (rc=$rc): $(tail -c 500 "$log" | tr '\n' ' ')"
  elif [ -z "$line" ] || ! printf '%s' "$line" | grep -q 'exit=0'; then
    fail "real_runner_fsck did not report a clean checkpoint e2fsck: $(printf '%s' "$line" | head -c 500)"
  elif printf '%s' "$line" | grep -qi 'journal\|recovery\|orphan_present'; then
    fail "checkpoint e2fsck output mentions journal/recovery: $(printf '%s' "$line" | head -c 500)"
  else
    pass "checkpoint disk e2fsck -fn exit 0 and no journal replay (real_runner_fsck)"
  fi
}

r24() {
  require_up || return 0
  run_cli_timeout 30 env checkpoint list dev --json
  if [ "$RC" -ne 0 ]; then
    fail "env checkpoint list failed (rc=$RC)"
    return 0
  fi
  local count; count=$(jqr '.data.checkpoints | length' "$OUT")
  if [ "$count" -eq 0 ]; then
    skip "env checkpoint list has no entries because checkpoint creation failed (R22)"
    return 0
  fi
  local problems=""
  local last; last=$(jqr '.data.checkpoints[-1].id' "$OUT")
  [ "$(jqr '.data.checkpoints[-1].head' "$OUT")" = "true" ] || problems="$problems head-not-marked"
  jq -e '(.data.checkpoints | length) as $n | ((.data.checkpoints[0].parent == null) and ([range(1;$n) as $i | .data.checkpoints[$i].parent == .data.checkpoints[$i-1].id] | all))' "$OUT" >/dev/null 2>&1 || problems="$problems parent-chain"
  [ "$(ws_field '.head')" = "$last" ] || problems="$problems workspace-head:$(ws_field '.head')/$last"

  run_cli env exec --json -- sh -c 'printf restore-marker > /home/dev/restore-marker'
  run_cli env exec --json -- sudo sh -c 'echo restore-line >> /etc/hosts'
  run_cli env exec --json -- sudo sh -c 'apt-get update -qq && apt-get install -y -qq hello >/dev/null'
  [ "$RC" -eq 0 ] || problems="$problems setup-changes"
  run_cli env exec --detach --json -- sleep 60
  local running_job; running_job=$(jqr '.data.job' "$OUT")
  run_cli env status dev --json
  [ "$RC" -eq 0 ] || problems="$problems pre-restore-status-rc:$RC"
  local old_addr; old_addr=$(jqr '.data.address' "$OUT")
  start
  run_cli_timeout 60 env restore dev "$last" --json
  local restore_ms; restore_ms=$(elapsed_ms)
  if [ "$RC" -ne 0 ]; then
    problems="$problems restore-rc:$RC"
  else
    [ "$restore_ms" -le 10000 ] || problems="$problems restore-too-slow:${restore_ms}ms"
    run_cli env exec --json -- sh -c 'test ! -e /home/dev/restore-marker && ! grep -q restore-line /etc/hosts && ! dpkg -s hello >/dev/null 2>&1'
    [ "$RC" -eq 0 ] || problems="$problems changes-survived"
    run_cli env status dev --json
    [ "$RC" -eq 0 ] || problems="$problems post-restore-status-rc:$RC"
    [ "$(jqr '.data.address' "$OUT")" = "$old_addr" ] || problems="$problems address-changed"
    run_cli env exec --json -- true
    [ "$RC" -eq 0 ] || problems="$problems ssh-after-restore"
    run_cli job status "$running_job" --json
    [ "$(jqr '.data.state' "$OUT")" = "interrupted" ] || problems="$problems job-not-interrupted:$(jqr '.data.state' "$OUT")"
    jqb '.data.error.code == "SYSEMBLE_CANCELLED"' "$OUT" || problems="$problems interrupted-code"
  fi
  if [ -z "$problems" ]; then
    pass "checkpoint tree/head; restore reverted package+file+home marker in ${restore_ms} ms; address/SSH up; running job interrupted"
  else
    fail "checkpoint list/restore problems:$problems"
  fi
}

r44() {
  require_up || return 0
  run_cli_timeout 30 env down dev --json >/dev/null 2>&1 || true
  run_cli_timeout 30 env checkpoint dev --label stopped --json
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems stopped-checkpoint-rc:$RC"
  local cp; cp=$(jqr '.data.checkpoint' "$OUT")
  if [ -n "$cp" ]; then
    run_cli_timeout 60 env restore dev "$cp" --json
    { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems stopped-restore-rc:$RC"
    run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
    [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ] || problems="$problems restart-after-restore"
  fi
  run_cli env status dev --json
  [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
  if ! jqb '.data.state == "ready"' "$OUT"; then
    run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json >/dev/null 2>&1 || true
  fi
  if [ -z "$problems" ]; then
    pass "stopped workspace can be checkpointed and restored"
  else
    fail "stopped checkpoint/restore problems:$problems"
  fi
}

r45() {
  # The runtime killed with a checkpoint in its frozen window (the guest's
  # file system frozen, the machine paused): a test host that holds that
  # window open (SYSEMBLE_TEST_CHECKPOINT_HOLD_MS) is killed inside it.
  # Afterwards: the machine went down with the runtime, no checkpoint was
  # recorded, what was written before is there, the file system is not left
  # frozen, and the next checkpoint works.
  require_up || return 0
  local problems="" marker="$SYSEMBLE_HOME/run/test-checkpoint-held"
  run_cli env exec dev --json -- sh -c 'printf r45-before > /home/dev/r45-before && sync'
  [ "$RC" -eq 0 ] || { fail "R45 could not write a file in the guest first (rc=$RC)"; return 0; }
  run_cli_timeout 30 env checkpoint list dev --json
  local before; before=$(jqr '.data.checkpoints | length' "$OUT")
  case "$before" in ''|*[!0-9]*) fail "R45 checkpoint list before: $(head -c 300 "$OUT" | tr '\n' ' ')"; return 0 ;; esac

  host_stop
  rm -f "$marker"
  export SYSEMBLE_TEST_CHECKPOINT_HOLD_MS=60000
  if ! host_start 1; then
    unset SYSEMBLE_TEST_CHECKPOINT_HOLD_MS
    UP_OK=0
    fail "R45 the holding test host did not start: $(tail -c 300 "$HOST_LOG" | tr '\n' ' ')"
    return 0
  fi
  unset SYSEMBLE_TEST_CHECKPOINT_HOLD_MS
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    UP_OK=0
    fail "R45 dev did not come up under the holding test host (rc=$RC)"
    return 0
  fi
  local helper machine; helper=$(jqr '.data.result.helper.pid' "$OUT")
  machine=$(vm_processes "$helper")
  local ckout="$TMP/evidence/r45-checkpoint.out"
  ( cd "$TMP/repo" && "$CLI" env checkpoint dev --label r45 --json ) >"$ckout" 2>&1 &
  local ckpid=$!
  local held=0
  for _ in $(seq 1 300); do
    [ -f "$marker" ] && { held=1; break; }
    sleep 0.1
  done
  if [ "$held" -ne 1 ]; then
    kill "$ckpid" 2>/dev/null || true
    host_stop
    host_start 1 || true
    UP_OK=0
    fail "R45 the checkpoint never reached its frozen window within 30 s: $(head -c 300 "$ckout" | tr '\n' ' ')"
    return 0
  fi
  # Inside the window: the machine is paused (the runtime still answers).
  run_cli_timeout 10 env status dev --json
  jqb '.data.helper.paused == true' "$OUT" || problems="$problems not-paused-in-window:$(jqr '.data.helper.paused' "$OUT")"
  kill -9 "$HOST_PID" 2>/dev/null || true
  wait "$HOST_PID" 2>/dev/null || true
  HOST_PID=""
  wait "$ckpid" 2>/dev/null || true
  local gone=0
  for _ in $(seq 1 150); do
    if [ -z "$helper" ] || ! any_running $machine; then gone=1; break; fi
    sleep 0.1
  done
  [ "$gone" -eq 1 ] || problems="$problems helper-$helper-survived"
  rm -f "$marker"
  if ! host_start 1; then
    UP_OK=0
    fail "R45 the test host did not start again after kill -9"
    return 0
  fi
  run_cli_timeout 30 env checkpoint list dev --json
  [ "$RC" -eq 0 ] || problems="$problems list-rc:$RC"
  [ "$(jqr '.data.checkpoints | length' "$OUT")" = "$before" ] || problems="$problems checkpoint-recorded:$(jqr '.data.checkpoints | length' "$OUT")/$before"
  jq -e '[.data.checkpoints[]? | select(.label == "r45")] | length == 0' "$OUT" >/dev/null 2>&1 || problems="$problems r45-listed"
  run_cli env status dev --json
  local state; state=$(jqr '.data.state' "$OUT")
  case "$state" in stopped|failed) ;; *) problems="$problems state-after-kill:$state" ;; esac
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    UP_OK=0
    fail "R45 dev did not come back up after the kill (rc=$RC):$problems"
    return 0
  fi
  HELPER_PID=$(jqr '.data.result.helper.pid' "$OUT")
  run_cli env exec dev --json -- sh -c 'test "$(cat /home/dev/r45-before)" = r45-before'
  [ "$RC" -eq 0 ] || problems="$problems written-before-lost"
  run_cli env exec dev --json -- sudo sh -c 'touch /var/r45-after && rm /var/r45-after && touch /home/dev/r45-after && rm /home/dev/r45-after'
  [ "$RC" -eq 0 ] || problems="$problems not-writable"
  run_cli_timeout 30 env checkpoint dev --label r45-after --json
  [ "$RC" -eq 0 ] || problems="$problems next-checkpoint-rc:$RC"
  run_cli_timeout 30 env checkpoint list dev --json
  [ "$(jqr '.data.checkpoints | length' "$OUT")" = "$((before + 1))" ] || problems="$problems count-after:$(jqr '.data.checkpoints | length' "$OUT")"
  local leftover; leftover=$(find "$SYSEMBLE_HOME/workspaces/dev/checkpoints" -maxdepth 1 -name '.tmp-*' 2>/dev/null | wc -l | tr -d ' ')
  if [ -z "$problems" ]; then
    pass "kill -9 in the frozen window (machine paused): the machine went down with it, no checkpoint recorded, earlier writes kept, file system writable, next checkpoint works (half-made directories left for gc: $leftover)"
  else
    fail "kill -9 in the frozen window:$problems"
  fi
}

r46() {
  require_up || return 0
  run_cli_timeout 30 env checkpoint dev --label tool-delivery --json
  if [ "$RC" -ne 0 ]; then
    fail "checkpoint needed to deliver the guest tool failed (rc=$RC): $(head -c 400 "$OUT" | tr '\n' ' ')"
    return 0
  fi
  run_cli env exec --json -- sudo /run/sysemble-tools/sysemble-guest --version
  if [ "$RC" -eq 0 ] && jqr '.data.stdout' "$OUT" | grep -q '^sysemble-guest '; then
    pass "guest tool is delivered and executable: $(jqr '.data.stdout' "$OUT" | head -n 1)"
  else
    fail "guest tool not executable at /run/sysemble-tools/sysemble-guest (rc=$RC): $(head -c 300 "$OUT" | tr '\n' ' ')"
  fi
}

r25() {
  require_up || return 0
  local old_addr=$ADDR old_mac=$MAC old_boot
  old_boot=$(state_field '.boot_id')
  run_cli env exec --json -- sh -c 'printf before-reset > /home/dev/reset-marker'
  start
  run_cli_timeout 60 env reset dev --json
  local reset_ms; reset_ms=$(elapsed_ms)
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems rc:$RC"
  run_cli env exec --json -- sh -c 'test ! -e /home/dev/reset-marker'
  [ "$RC" -eq 0 ] || problems="$problems marker-survived"
  run_cli env status dev --json
  [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
  [ "$(jqr '.data.address' "$OUT")" = "$old_addr" ] || problems="$problems address"
  [ "$(jqr '.data.mac' "$OUT")" = "$old_mac" ] || problems="$problems mac"
  if [ -z "$problems" ]; then
    pass "env reset returned to the initial disk in ${reset_ms} ms; address/mac unchanged; marker gone"
  else
    fail "env reset problems:$problems"
  fi
}

# ---------------------------------------------------------------------------
# R34 repo modes, R35 two sessions, R36 budget, R37 unimplemented surface
# ---------------------------------------------------------------------------

repo_snapshot() {
  find "$TMP/repo" -path "$TMP/repo/.git" -prune -o -type f -print0 2>/dev/null     | xargs -0 $SHA256 2>/dev/null | sort
}

r34() {
  require_up || return 0
  local problems="" before after
  before=$(repo_snapshot)
  run_cli env up --name ro --repo "$TMP/repo" --repo-mode ro --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems ro-up-rc:$RC"
  else
    run_cli env exec ro --json -- sh -c 'echo should-not-write > /work/ro-write'
    [ "$RC" -ne 0 ] || problems="$problems ro-user-write-succeeded"
    run_cli env exec ro --json -- sudo sh -c 'echo should-not-write > /work/ro-root'
    [ "$RC" -ne 0 ] || problems="$problems ro-root-write-succeeded"
    [ ! -e "$TMP/repo/ro-write" ] || problems="$problems ro-write-reached-host"
    [ ! -e "$TMP/repo/ro-root" ] || problems="$problems ro-root-reached-host"
    after=$(repo_snapshot)
    [ "$before" = "$after" ] || problems="$problems repo-changed"
  fi
  run_cli env down ro --json >/dev/null 2>&1 || true
  run_cli env rm ro --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "repo-mode ro: user and root writes fail; host repo files unchanged"
  else
    fail "repo-mode ro problems:$problems"
  fi
}

r42() {
  require_up || return 0
  local problems="" t0 t1
  t0=$(now_ms)
  run_cli env up --name n --repo "$TMP/repo" --repo-mode none --cpus 2 --memory-mb 2048 --wait=300 --json
  t1=$(now_ms)
  local ready_ms=$((t1 - t0))
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems none-up-rc:$RC:$(head -c 300 "$OUT" "$ERR" 2>/dev/null | tr '\n' ' ')"
  else
    run_cli env exec n --json -- sh -c '! mountpoint -q /work 2>/dev/null'
    [ "$RC" -eq 0 ] || problems="$problems work-mounted"
    run_cli env exec n --json -- sh -c 'test -d /home/dev && echo home-ok'
    jqb '.data.stdout | contains("home-ok")' "$OUT" || problems="$problems home-missing"
  fi
  run_cli env down n --json >/dev/null 2>&1 || true
  run_cli env rm n --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "repo-mode none: ready in ${ready_ms} ms, no /work mount, /home present"
  else
    fail "repo-mode none problems:$problems"
  fi
}

# Started again by its name alone, from another directory: what is not asked
# for stays as it was, and what is asked for and differs is said.
r71() {
  require_up || return 0
  local problems="" as_it_was
  as_it_was='.data.state == "ready" and .data.repo.host == $path and .data.repo.access == "ro" and .data.cpus == 1'
  mkdir -p "$TMP/again" && printf 'again\n' >"$TMP/again/which"
  # As it was given: on a Mac `/tmp` is a link, and the status keeps the word.
  local path="$TMP/again"
  run_cli_timeout 330 env up --name again --repo "$TMP/again" --repo-mode ro --cpus 1 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] || problems="$problems up-rc:$RC:$(head -c 300 "$OUT" | tr '\n' ' ')"
  run_cli env down again --json
  run_cli_timeout 330 env up --name again --wait=300 --json
  [ "$RC" -eq 0 ] || problems="$problems again-rc:$RC:$(head -c 300 "$OUT" | tr '\n' ' ')"
  run_cli env status again --json
  jq -e --arg path "$path" "$as_it_was and .data.memory_mb == 2048" "$OUT" >/dev/null 2>&1 \
    || problems="$problems not-as-it-was:$(jq -c '.data | {state, repo, cpus, memory_mb}' "$OUT" 2>/dev/null)"
  jqb '[.data.warnings[] | select(startswith("和上次不一样"))] | length == 0' "$OUT" || problems="$problems says-it-changed"
  run_cli env exec again --json -- cat /work/which
  [ "$(jqr '.data.stdout' "$OUT")" = again ] || problems="$problems another-directory-in-/work"
  run_cli env down again --json
  run_cli_timeout 330 env up --name again --memory-mb 3072 --wait=300 --json
  [ "$RC" -eq 0 ] || problems="$problems changed-rc:$RC"
  run_cli env status again --json
  jq -e --arg path "$path" "$as_it_was and .data.memory_mb == 3072" "$OUT" >/dev/null 2>&1 \
    || problems="$problems not-as-asked:$(jq -c '.data | {state, repo, cpus, memory_mb}' "$OUT" 2>/dev/null)"
  jqb '[.data.warnings[] | select(startswith("和上次不一样") and contains("3072"))] | length == 1' "$OUT" || problems="$problems says-nothing-of-the-memory"
  run_cli env down again --json
  run_cli env rm again --json
  # All of the user's files are never handed over.
  run_cli env up --name whole --repo "$HOME" --wait=60 --json
  [ "$RC" -ne 0 ] && jqb '.error.code == "SYSEMBLE_INVALID_ARGUMENT"' "$OUT" || problems="$problems home-taken-rc:$RC"
  run_cli env list --json
  jqb '.data.envs | any(.name == "whole") | not' "$OUT" || problems="$problems a-workspace-of-the-home"
  if [ -z "$problems" ]; then
    pass "started by name alone it is as it was (directory, ro, 1 CPU, 2048 MiB); 3072 MiB asked for is taken and said; the home directory is refused"
  else
    fail "starting again problems:$problems"
  fi
}

r43() {
  require_up || return 0
  local problems="" prev="" addr n
  for n in 1 2 3 4 5; do
    run_cli env up --name "r$n" --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
    if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
      problems="$problems round$n-rc:$RC"
      run_cli env rm "r$n" --json >/dev/null 2>&1 || true
      continue
    fi
    addr=$(jqr '.data.result.address' "$OUT")
    printf 'round %d address %s\n' "$n" "$addr"
    if [ "$n" -gt 1 ] && [ "$addr" = "$prev" ]; then
      problems="$problems round$n-reused-$addr"
    fi
    prev=$addr
    run_cli env down "r$n" --json >/dev/null 2>&1 || true
    run_cli env rm "r$n" --json >/dev/null 2>&1 || true
  done
  if [ -z "$problems" ]; then
    pass "address reuse: 5 rounds ready within timeout; addresses rotated (last=$prev)"
  else
    fail "address reuse problems:$problems"
  fi
}

r35() {
  local problems=""
  run_cli_as s1 env up --name a --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  local a_addr; a_addr=$(jqr '.data.result.address' "$OUT")
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems a-up-rc:$RC"
  run_cli_as s2 env up --name b --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  local b_addr; b_addr=$(jqr '.data.result.address' "$OUT")
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems b-up-rc:$RC"
  [ -n "$a_addr" ] && [ -n "$b_addr" ] && [ "$a_addr" != "$b_addr" ] || problems="$problems addresses:$a_addr/$b_addr"
  run_cli_as s1 env exec a --json -- true
  [ "$RC" -eq 0 ] || problems="$problems a-exec-rc:$RC"
  run_cli_as s2 env exec b --json -- true
  [ "$RC" -eq 0 ] || problems="$problems b-exec-rc:$RC"
  run_cli_as s1 env finish --json
  if [ "$RC" -eq 0 ] && jqb '.data.outcomes | any(.env == "a" and .action == "stopped")' "$OUT"; then
    :
  else
    problems="$problems finish-s1"
  fi
  run_cli_as s2 env status b --json
  [ "$RC" -eq 0 ] || problems="$problems b-status-rc:$RC"
  jqb '.data.state == "ready"' "$OUT" || problems="$problems b-stopped-by-other-session"
  run_cli_as s2 env finish --json
  [ "$RC" -eq 0 ] || problems="$problems finish-s2"
  if [ -z "$problems" ]; then
    pass "two sessions got different addresses ($a_addr/$b_addr) and env finish only stopped the caller's workspace"
  else
    fail "two-session problems:$problems"
  fi
}

r36() {
  host_stop
  if ! host_start 1 2; then
    fail "budget host did not start"
    return 0
  fi
  local problems=""
  run_cli_as s1 env up --name a --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems a-up-rc:$RC"
  run_cli_as s2 env up --name b --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems b-up-rc:$RC"
  run_cli_as s3 env up --name c --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -eq 69 ] && jqb '.error.code == "SYSEMBLE_BUDGET_EXCEEDED"' "$OUT" \
    && budget_occupants_exact "$OUT" a b c; then
    :
  else
    problems="$problems third-workspace-rc:$RC:$(head -c 300 "$OUT" | tr '\n' ' ')"
  fi
  run_cli_as s1 env finish --json >/dev/null 2>&1 || true
  run_cli_as s2 env finish --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "budget count=2 accepted a/b and rejected c (rc=69) with occupants listed"
  else
    fail "budget problems:$problems"
  fi
}

r37() {
  run_cli_timeout 30 env checkpoint dev --label diff-base --json
  if [ "$RC" -ne 0 ]; then
    fail "diff baseline checkpoint failed (rc=$RC): $(head -c 400 "$OUT" | tr '\n' ' ')"
    return 0
  fi
  local base; base=$(jqr '.data.checkpoint' "$OUT")
  local problems="" diff_job after_cp start_ms total_ms
  diff_payload_empty() { # file label
    jq -e '(.data.result // .data) as $r
      | (($r.files.added|length)==0 and ($r.files.removed|length)==0 and ($r.files.modified|length)==0
      and ($r.packages.installed|length)==0 and ($r.packages.removed|length)==0 and ($r.packages.changed|length)==0
      and ($r.services.enabled|length)==0 and ($r.services.disabled|length)==0
      and ($r.accounts.users_added|length)==0 and ($r.accounts.users_removed|length)==0 and ($r.accounts.users_modified|length)==0
      and ($r.accounts.groups_added|length)==0 and ($r.accounts.groups_removed|length)==0 and ($r.accounts.groups_modified|length)==0
      and (($r.skipped // [])|length)==0)' "$1" >/dev/null 2>&1
  }

  # No changes: diff is empty.
  run_cli_timeout 120 env diff --from "$base" --wait=60 --json
  if grep -qi 'not implemented' "$OUT" "$ERR" 2>/dev/null; then
    skip "env diff is not implemented in this build"
    return 0
  fi
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems empty-request-rc:$RC"
  diff_payload_empty "$OUT" || problems="$problems non-empty-before-changes"

  # Checkpoint -> down -> up -> diff from the same checkpoint: boot noise must be empty.
  run_cli_timeout 30 env down dev --json >/dev/null 2>&1 || true
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; } || problems="$problems boot-up-rc:$RC"
  run_cli_timeout 120 env diff --from "$base" --wait=60 --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems boot-diff-rc:$RC"
  diff_payload_empty "$OUT" || problems="$problems boot-noise"

  run_cli env exec --json -- sudo sh -c 'apt-get update -qq && apt-get install -y -qq hello >/dev/null && echo diff-line >> /etc/hosts && systemctl enable cni-dhcp.service >/dev/null 2>&1'
  [ "$RC" -eq 0 ] || problems="$problems setup-changes-rc:$RC"

  # Contract K16: a diff request followed immediately by a checkpoint must both
  # succeed. Do not wait for the diff before sending the checkpoint.
  start_ms=$(now_ms)
  run_cli_timeout 30 env diff --from "$base" --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT"; then
    problems="$problems diff-start-rc:$RC"
  fi
  diff_job=$(jqr '.data.job' "$OUT")
  run_cli_timeout 30 env checkpoint dev --label after-diff --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT"; then
    problems="$problems checkpoint-after-diff-rc:$RC"
  fi
  after_cp=$(jqr '.data.checkpoint' "$OUT")
  if [ -n "$diff_job" ]; then
    run_cli_timeout 180 job wait --timeout 120 "$diff_job" --json
    total_ms=$(( $(now_ms) - start_ms ))
    [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" || problems="$problems diff-wait-rc:$RC"
    local payload; payload=$(jq -c '.data.result // .data' "$OUT")
    if printf '%s' "$payload" | jq -e '
      (.packages.installed | length) == 1 and .packages.installed[0].name == "hello"
      and (.packages.installed[0].version | length) > 0
      and (.packages.removed|length)==0 and (.packages.changed|length)==0
      and (.files.added|length)==0 and (.files.removed|length)==0
      and (.files.modified|length)==1 and .files.modified[0].path == "/etc/hosts"
      and (.files.modified[0].reasons|length) > 0
      and (.services.enabled|length)==1 and .services.enabled[0].unit == "cni-dhcp.service"
      and .services.enabled[0].manager == "systemd" and .services.enabled[0].scope == "multi-user.target"
      and (.services.disabled|length)==0
      and (.accounts.users_added|length)==0 and (.accounts.users_removed|length)==0 and (.accounts.users_modified|length)==0
      and (.accounts.groups_added|length)==0 and (.accounts.groups_removed|length)==0 and (.accounts.groups_modified|length)==0
      and ((.skipped // [])|length)==0' >/dev/null 2>&1; then :; else problems="$problems diff-payload-shape"; fi
    [ "$total_ms" -le 15000 ] || problems="$problems too-slow:${total_ms}ms"
  else
    problems="$problems no-diff-job"
  fi

  # Boot noise after the post-diff checkpoint: checkpoint -> down -> up -> diff empty.
  if [ -n "$after_cp" ]; then
    run_cli_timeout 30 env down dev --json >/dev/null 2>&1 || true
    run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
    { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; } || problems="$problems after-boot-up-rc:$RC"
    run_cli_timeout 120 env diff --from "$after_cp" --wait=60 --json
    { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT"; } || problems="$problems after-boot-diff-rc:$RC"
    diff_payload_empty "$OUT" || problems="$problems after-boot-noise"
  fi

  for _ in $(seq 1 20); do
    [ -z "$(find "$SYSEMBLE_HOME/runners" -mindepth 1 -maxdepth 1 2>/dev/null)" ] && break
    sleep 0.5
  done
  [ -z "$(find "$SYSEMBLE_HOME/runners" -mindepth 1 -maxdepth 1 2>/dev/null)" ] || problems="$problems runner-residue"
  run_cli_timeout 60 env reset dev --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "env diff: empty before and after boot; diff+immediate checkpoint both succeed; exactly hello + /etc/hosts + cni-dhcp; ${total_ms} ms; no runner residue"
  else
    fail "env diff problems:$problems"
  fi
}

r38() {
  run_cli gc --dry-run --json
  local problems=""
  if [ "$RC" -ne 0 ]; then
    fail "gc --dry-run failed (rc=$RC): $(head -c 300 "$OUT" "$ERR" 2>/dev/null | tr '\n' ' ')"
    return 0
  fi
  mkdir -p "$SYSEMBLE_HOME/runners/stale-gc"
  printf '{"state":"running","pid":99999999,"boot_id":"dead","ready":true,"paused":false}\n' >"$SYSEMBLE_HOME/runners/stale-gc/state.json"
  touch -t 202001010000 "$SYSEMBLE_HOME/runners/stale-gc" 2>/dev/null || true
  local oldjob="$SYSEMBLE_HOME/jobs/joldjob0000"
  mkdir -p "$oldjob"
  printf '{"job":"joldjob0000","kind":"env.up","state":"succeeded","env":null,"created_at":"2020-01-01T00:00:00Z","finished_at":"2020-01-01T00:00:00Z","exit_code":0,"result":null,"error":null,"unit":null,"guest":false,"session":"old"}\n' >"$oldjob/job.json"
  touch -t 202001010000 "$oldjob" "$oldjob/job.json" 2>/dev/null || true
  local ws_before ops_before cps_before
  ws_before=$(find "$SYSEMBLE_HOME/workspaces" -name workspace.json 2>/dev/null | sort)
  ops_before=$(find "$SYSEMBLE_HOME/oplog" -type f 2>/dev/null | sort)
  cps_before=$(find "$SYSEMBLE_HOME/workspaces" -path '*/checkpoints/*' -name disk.img 2>/dev/null | sort)
  run_cli gc --json
  if [ "$RC" -ne 0 ]; then problems="$problems gc-rc:$RC"; fi
  [ ! -e "$SYSEMBLE_HOME/runners/stale-gc" ] || problems="$problems runner-not-removed"
  [ ! -e "$oldjob" ] || problems="$problems old-job-not-removed"
  [ "$ws_before" = "$(find "$SYSEMBLE_HOME/workspaces" -name workspace.json 2>/dev/null | sort)" ] || problems="$problems workspace-changed"
  [ "$ops_before" = "$(find "$SYSEMBLE_HOME/oplog" -type f 2>/dev/null | sort)" ] || problems="$problems oplog-changed"
  [ "$cps_before" = "$(find "$SYSEMBLE_HOME/workspaces" -path '*/checkpoints/*' -name disk.img 2>/dev/null | sort)" ] || problems="$problems checkpoints-changed"
  if [ -z "$problems" ]; then
    pass "gc --dry-run and real gc: stale runner + expired job removed; workspaces/checkpoints/oplog preserved"
  else
    fail "gc problems:$problems"
  fi
}

r39() {
  local helper_egress=0 manifest_egress
  "$HELPER" serve --help 2>&1 | grep -q -- '--egress' && helper_egress=1
  manifest_egress=$(jq -r '.dev.egress // false' "$IMAGE_DIR/sysemble-vm.json" 2>/dev/null || echo false)
  if [ "$helper_egress" -ne 1 ] || [ "$manifest_egress" != "true" ]; then
    skip "helper --egress=$helper_egress, manifest dev.egress=$manifest_egress; network off is not implemented"
    return 0
  fi
  local problems=""
  run_cli env up --name net --repo "$TMP/repo" --network off --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    fail "network off: env up failed (rc=$RC): $(head -c 400 "$OUT" "$ERR" 2>/dev/null | tr '\n' ' ')"
    run_cli env rm net --json >/dev/null 2>&1 || true
    return 0
  fi
  run_cli env exec net --json -- true
  [ "$RC" -eq 0 ] || problems="$problems host-ssh"
  run_cli env exec net --json -- sh -c 'printf net-ok > /work/net-ok; cat /work/net-ok'
  jqb '.data.stdout | contains("net-ok")' "$OUT" || problems="$problems work"
  run_cli env exec net --json -- sh -c 'command -v getent >/dev/null 2>&1 && getent hosts example.com; true'
  if [ -n "$(jqr '.data.stdout' "$OUT")" ]; then problems="$problems dns-resolved"; fi
  run_cli env exec net --json -- sh -c 'if command -v bash >/dev/null 2>&1; then timeout 3 bash -c "exec 3<>/dev/tcp/1.1.1.1/80" 2>/dev/null; echo "tcp-rc:$?"; else echo tcp-no-bash; fi'
  if jqb '.data.stdout | contains("tcp-rc:0")' "$OUT"; then
    problems="$problems tcp-reached"
  elif jqb '.data.stdout | contains("tcp-no-bash")' "$OUT"; then
    printf 'note: R39 TCP skipped (guest has no bash)\n'
  fi
  run_cli env exec net --json -- sh -c 'if command -v ping >/dev/null 2>&1; then timeout 4 ping -c 1 -W 2 1.1.1.1 >/dev/null 2>&1; echo "icmp-rc:$?"; else echo ping-absent; fi'
  if jqb '.data.stdout | contains("ping-absent")' "$OUT"; then
    printf 'note: R39 ICMP skipped (guest has no ping)\n'
  elif jqb '.data.stdout | contains("icmp-rc:0")' "$OUT"; then
    problems="$problems icmp-reached"
  fi
  run_cli env down net --json >/dev/null 2>&1 || true
  run_cli env rm net --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "network off: host SSH and /work work; guest DNS/TCP/ICMP to the internet fail"
  else
    fail "network off problems:$problems"
  fi
}

r26() {
  require_up || return 0
  local takeover; takeover=$(socket_call env.takeover '{"env":"dev"}' e2e user)
  local problems="" marker="takeover-denied-$(date +%s)-$$"
  printf '%s' "$takeover" | jq -e '.result.owner == "user"' >/dev/null 2>&1 || problems="$problems takeover-failed:$takeover"
  # Text mode: K14's three lines on stderr, empty stdout. The command has a
  # guest-side side effect; the marker must not exist after handback.
  run_cli env exec dev -- sh -c "touch /home/dev/$marker"
  local text_rc=$RC
  local text_out; text_out=$(cat "$OUT")
  local text_err; text_err=$(cat "$ERR")
  [ "$text_rc" -eq 66 ] || problems="$problems text-rc:$text_rc"
  [ -z "$text_out" ] || problems="$problems text-stdout-not-empty"
  local text_lines; text_lines=$(printf '%s\n' "$text_err" | wc -l | tr -d ' ')
  [ "$text_lines" = "3" ] || problems="$problems text-stderr-lines:$text_lines:$text_err"
  printf '%s' "$text_err" | grep -q '^error: SYSEMBLE_USER_IN_CONTROL$' || problems="$problems text-error-line"
  printf '%s' "$text_err" | grep -q '用户正在控制这个工位，不要重试、不要绕行。' || problems="$problems text-control-line"
  printf '%s' "$text_err" | grep -q '等用户明确说继续。' || problems="$problems text-wait-line"
  # The same three lines in English, the default when nothing chooses.
  run_cli --lang en env exec dev -- sh -c "touch /home/dev/$marker"
  [ "$RC" -eq 66 ] || problems="$problems en-text-rc:$RC"
  grep -q '^The user is in control of this workspace; do not retry and do not work around it\.$' "$ERR" || problems="$problems en-control-line"
  grep -q '^Wait until the user explicitly says to go on\.$' "$ERR" || problems="$problems en-wait-line"
  # JSON mode: exactly ok and error, no data/job/warnings.
  run_cli env exec dev --json -- sh -c "touch /home/dev/$marker"
  [ "$RC" -eq 66 ] || problems="$problems json-rc:$RC"
  jqb '.ok == false and .error.code == "SYSEMBLE_USER_IN_CONTROL" and (keys == ["error","ok"])' "$OUT" || problems="$problems json-envelope"
  # The selector-less form must resolve to the session's only workspace too.
  run_cli env exec --json -- sh -c "touch /home/dev/$marker"
  [ "$RC" -eq 66 ] || problems="$problems no-selector-exec-rc:$RC (explicit dev rc=66)"
  # Read-only methods stay available while the user owns the workspace.
  run_cli env status dev --json
  [ "$RC" -eq 0 ] || problems="$problems status-blocked"
  local handback; handback=$(socket_call env.handback '{"env":"dev"}' e2e user)
  printf '%s' "$handback" | jq -e '.result.owner == "agent"' >/dev/null 2>&1 || problems="$problems handback-failed:$handback"
  run_cli env exec dev --json -- true
  [ "$RC" -eq 0 ] || problems="$problems exec-after-handback:$RC"
  run_cli env exec dev --json -- test ! -e "/home/dev/$marker"
  [ "$RC" -eq 0 ] || problems="$problems denied-command-executed:$marker"
  if [ -z "$problems" ]; then
    pass "takeover: 3-line hard stop, JSON envelope only ok/error, read-only status works, handback restores exec"
  else
    fail "takeover problems:$problems"
  fi
}

r47() {
  require_up || return 0
  local problems="" job
  run_cli_timeout_as mtx 330 env up --name take --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT"; then
    fail "takeover matrix: could not create disposable workspace"
    return 0
  fi
  run_mtx() { run_cli_timeout_as mtx 20 "$@"; }
  run_mtx env exec --detach --json -- sleep 120
  job=$(jqr '.data.job' "$OUT")
  sleep 1
  local takeover; takeover=$(socket_call env.takeover '{"env":"take"}' mtx user)
  printf '%s' "$takeover" | jq -e '.result.owner == "user"' >/dev/null 2>&1 || problems="$problems takeover"
  local script="$TMP/evidence/matrix.sh"
  printf '#!/bin/sh\n#@step one\ntrue\n' >"$script"

  hard_stop() {
    local desc=$1; shift
    run_mtx "$@"
    if [ "$RC" -ne 66 ] || ! jqb '.ok == false and .error.code == "SYSEMBLE_USER_IN_CONTROL"' "$OUT"; then
      problems="$problems $desc(rc=$RC)"
    fi
  }

  hard_stop exec-named env exec take --json -- true
  hard_stop exec-unnamed env exec --json -- true
  hard_stop run-named env run take --json "$script"
  hard_stop run-unnamed env run --json "$script"
  hard_stop checkpoint-named env checkpoint take --json
  hard_stop checkpoint-unnamed env checkpoint --json
  hard_stop restore-named env restore take c1 --json
  hard_stop restore-unnamed env restore c1 --json
  hard_stop reset-named env reset take --json
  hard_stop reset-unnamed env reset --json
  hard_stop down-named env down take --json
  hard_stop down-unnamed env down --json
  hard_stop rm-named env rm take --json
  hard_stop rm-unnamed env rm --json
  hard_stop detach-named env exec take --detach --json -- sleep 5
  hard_stop detach-unnamed env exec --detach --json -- sleep 5
  hard_stop job-cancel job cancel "$job" --json

  run_mtx env status take --json
  [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
  jqb '.data.state == "ready" and .data.owner == "user"' "$OUT" || problems="$problems state-changed"
  run_cli_timeout_as mtx 30 env finish --json
  if jqb '.data.outcomes | any(.env == "take" and .action == "skipped")' "$OUT"; then :; else problems="$problems finish-not-skipped(rc=$RC)"; fi
  local handback; handback=$(socket_call env.handback '{"env":"take"}' mtx user)
  printf '%s' "$handback" | jq -e '.result.owner == "agent"' >/dev/null 2>&1 || problems="$problems handback"
  run_mtx job cancel "$job" --json >/dev/null 2>&1 || true
  run_mtx env exec take --json -- true
  [ "$RC" -eq 0 ] || problems="$problems exec-after-handback:$RC"
  run_mtx env down take --json >/dev/null 2>&1 || true
  run_mtx env rm take --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "takeover matrix: all 17 non-read-only variants hard-stop; state unchanged; env finish skipped the workspace"
  else
    fail "takeover matrix problems:$problems"
  fi
}

r53() {
  require_up || return 0
  local addr key known problems=""
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  cancel_case() { # tag marker long-script
    local tag=$1 marker=$2 script=$3
    local lo="$TMP/evidence/cancel-$tag-long.json" le="$TMP/evidence/cancel-$tag-long.err"
    local so="$TMP/evidence/cancel-$tag-peer.json" se="$TMP/evidence/cancel-$tag-peer.err"
    cli_json_timeout "$lo" "$le" 10 env exec --json --timeout 2 -- sh -c "$script" &
    local lp=$!
    # Bounded wait until the long command is actually running before starting
    # the peer. The marker is only in the guest command line; the checker is
    # sent over stdin and uses a bracketed pattern so it cannot match itself.
    local started=0 deadline=$(( $(date +%s) + 1 )) pids=""
    while [ "$(date +%s)" -le "$deadline" ]; do
      pids=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
      if [ -n "$pids" ]; then started=1; break; fi
      sleep 0.05
    done
    if [ "$started" -ne 1 ]; then
      problems="$problems $tag-long-not-started"
    fi
    cli_json_timeout "$so" "$se" 20 env exec --json -- sh -c "sleep 6; echo peer-$tag; exit 7" &
    local sp=$!
    wait "$lp"; local lrc=$?
    wait "$sp"; local src=$?
    [ "$lrc" -eq 70 ] || problems="$problems $tag-long-rc:$lrc"
    jq -e '.error.code == "SYSEMBLE_TIMEOUT"' "$lo" >/dev/null 2>&1 || problems="$problems $tag-long-error"
    [ "$src" -eq 7 ] || problems="$problems $tag-peer-rc:$src"
    jq -e '.ok == true and .data.exit_code == 7 and (.data.stdout | contains("peer-'"$tag"'"))' "$so" >/dev/null 2>&1 || problems="$problems $tag-peer-output"
    local deadline2=$(( $(date +%s) + 3 ))
    while [ "$(date +%s)" -le "$deadline2" ]; do
      pids=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
      [ -z "$pids" ] && break
      sleep 0.1
    done
    [ -z "$pids" ] || problems="$problems $tag-guest-process:$pids"
    if ! wait_guest_records_empty "$addr" "$key" "$known"; then
      problems="$problems $tag-exec-records:$(guest_exec_records "$addr" "$key" "$known")"
    fi
  }
  cancel_case continuous "m1e15f-r53c-$$" "while true; do echo tick; sleep 0.1; done # m1e15f-r53c-$$"
  cancel_case silent "m1e15f-r53s-$$" "sleep 30; : # m1e15f-r53s-$$"
  if [ -z "$problems" ]; then
    pass "cancel isolation: continuous+silent victims gone within 3 s; peers exit 7 with output; no /run/sysemble-exec records"
  else
    fail "cancel isolation problems:$problems"
  fi
}

r54() {
  require_up || return 0
  local addr key known problems=""
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  local marker="m1e15f-r54-$$"
  local lo="$TMP/evidence/takeover-running.json" le="$TMP/evidence/takeover-running.err"
  cli_json_timeout "$lo" "$le" 30 env exec --json -- sh -c "sleep 8; echo take-during; exit 7 # $marker" &
  local cp=$!
  local started=0 deadline=$(( $(date +%s) + 3 )) pids=""
  while [ "$(date +%s)" -le "$deadline" ]; do
    pids=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
    [ -n "$pids" ] && { started=1; break; }
    sleep 0.05
  done
  [ "$started" -eq 1 ] || problems="$problems command-not-started"
  local takeover; takeover=$(socket_call env.takeover '{"env":"dev"}' m1 user)
  printf '%s' "$takeover" | jq -e '.result.owner == "user"' >/dev/null 2>&1 || problems="$problems takeover-during-command:$takeover"
  wait "$cp"; local crc=$?
  [ "$crc" -eq 7 ] || problems="$problems command-rc:$crc"
  jq -e '.ok == true and .data.exit_code == 7 and (.data.stdout | contains("take-during")) and .data.stderr == ""' "$lo" >/dev/null 2>&1 \
    || problems="$problems command-output"
  run_cli env exec dev -- true
  local text_rc=$RC text_out text_err text_lines
  text_out=$(cat "$OUT"); text_err=$(cat "$ERR")
  text_lines=$(printf '%s\n' "$text_err" | wc -l | tr -d ' ')
  [ "$text_rc" -eq 66 ] || problems="$problems blocked-rc:$text_rc"
  [ -z "$text_out" ] || problems="$problems blocked-stdout"
  [ "$text_lines" = "3" ] || problems="$problems blocked-stderr-lines:$text_lines"
  local handback; handback=$(socket_call env.handback '{"env":"dev"}' m1 user)
  printf '%s' "$handback" | jq -e '.result.owner == "agent"' >/dev/null 2>&1 || problems="$problems handback"
  run_cli env exec dev --json -- true
  [ "$RC" -eq 0 ] || problems="$problems exec-after-handback:$RC"
  if [ -z "$problems" ]; then
    pass "takeover during a running command: takeover succeeds, command exits 7 with output, new command hard-stops 66/3 lines, handback restores exec"
  else
    fail "takeover during command problems:$problems"
  fi
}

r55() {
  require_up || return 0
  local addr key known problems=""
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  local marker="m1e15f-r55-$$"
  local lo="$TMP/evidence/down-during.json" le="$TMP/evidence/down-during.err"
  cli_json_timeout "$lo" "$le" 30 env exec --json -- sh -c "sleep 6; echo down-during; exit 0 # $marker" &
  local cp=$!
  local started=0 deadline=$(( $(date +%s) + 3 )) pids=""
  while [ "$(date +%s)" -le "$deadline" ]; do
    pids=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
    [ -n "$pids" ] && { started=1; break; }
    sleep 0.05
  done
  [ "$started" -eq 1 ] || problems="$problems command-not-started"
  run_cli_timeout 10 env down dev --json
  local busy_rc=$RC
  [ "$busy_rc" -ne 0 ] || problems="$problems down-not-rejected"
  jqb '.error.code == "SYSEMBLE_BUSY"' "$OUT" || problems="$problems down-error-code"
  jq -r '.error.message // ""' "$OUT" | grep -Eqi 'command|exec|parallel|共享' || problems="$problems down-message"
  wait "$cp"; local crc=$?
  [ "$crc" -eq 0 ] || problems="$problems command-rc:$crc"
  jq -e '.ok == true and .data.exit_code == 0 and (.data.stdout | contains("down-during")) and .data.stderr == ""' "$lo" >/dev/null 2>&1 \
    || problems="$problems command-output"
  run_cli_timeout 30 env down dev --json
  [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" || problems="$problems down-after-rc:$RC"
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  { [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; } || problems="$problems up-after-rc:$RC"
  if [ -z "$problems" ]; then
    pass "env down during a running command: immediate SYSEMBLE_BUSY; command exits 0 with output; later down succeeds and up restores ready"
  else
    fail "down during command problems:$problems"
  fi
}

r56() {
  require_up || return 0
  local marker="m1e15f-r56-$$" record="e2e-selfcheck-$$.pgid" problems=""
  local addr key known
  addr=$(jq -r '.address // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  key=$(jq -r '.ssh.key // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  known=$(jq -r '.ssh.known_hosts // empty' "$SYSEMBLE_HOME/workspaces/dev/workspace.json" 2>/dev/null)
  # Negative controls: a marker that is not running and an empty record dir.
  [ -z "$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")" ] || problems="$problems preexisting-marker-process"
  [ -z "$(guest_exec_records "$addr" "$key" "$known")" ] || problems="$problems preexisting-exec-record"
  guest_ssh "$known" -i "$key" -o BatchMode=yes -o ConnectTimeout=3 -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
    "dev@$addr" "sh -c 'sleep 30; : # $marker' >/dev/null 2>&1 &" >/dev/null 2>&1 || true
  local deadline=$(( $(date +%s) + 2 )) found=""
  while [ "$(date +%s)" -le "$deadline" ]; do
    found=$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")
    [ -n "$found" ] && break
    sleep 0.05
  done
  [ -n "$found" ] || problems="$problems marker-process-not-detected"
  guest_ssh "$known" -i "$key" -o BatchMode=yes -o ConnectTimeout=3 -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
    "dev@$addr" "sudo install -m 600 /dev/null /run/sysemble-exec/$record" >/dev/null 2>&1 || true
  [ -n "$(guest_exec_records "$addr" "$key" "$known")" ] || problems="$problems record-not-detected"
  guest_ssh "$known" -i "$key" -o BatchMode=yes -o ConnectTimeout=3 -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$known" -o ControlMaster=no -o ControlPath=none \
    "dev@$addr" 'sh -s' >/dev/null 2>&1 <<EOF
pkill -f -- '[s]leep 30' 2>/dev/null || true
pkill -f -- '^sleep 30$' 2>/dev/null || true
sudo rm -f /run/sysemble-exec/$record 2>/dev/null || true
EOF
  deadline=$(( $(date +%s) + 5 ))
  while [ "$(date +%s)" -le "$deadline" ]; do
    [ -z "$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")" ] && break
    sleep 0.1
  done
  [ -z "$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")" ] || problems="$problems marker-process-not-cleaned:$(guest_pgrep_marker "$addr" "$key" "$known" "$marker")"
  wait_guest_records_empty "$addr" "$key" "$known" || problems="$problems record-not-cleaned:$(guest_exec_records "$addr" "$key" "$known")"
  if [ -z "$problems" ]; then
    pass "reverse self-check: marker process detected while present and gone after kill; fake exec record detected and gone after remove"
  else
    fail "reverse self-check problems:$problems"
  fi
}

r65() {
  # E15: a pre-existing workspace must refuse to start when the image content
  # changed (manifest disk.sha256 differs from the workspace record).
  local guard_home="$TMP/guard-home" bad_image="$TMP/bad-image" guard_log="$TMP/guard-host.log"
  local save_home=$SYSEMBLE_HOME save_log=$HOST_LOG save_socket=$SOCKET save_image=$SYSEMBLE_VM_IMAGE_DIR
  local problems="" f base
  host_stop
  rm -rf "$guard_home" "$bad_image"; mkdir -p "$guard_home" "$bad_image"
  for f in "$IMAGE_DIR"/*; do
    [ -e "$f" ] || continue
    base=$(basename "$f")
    if [ "$base" = "sysemble-vm.json" ]; then
      cp "$f" "$bad_image/$base"
    else
      ln "$f" "$bad_image/$base" 2>/dev/null || clone_file "$f" "$bad_image/$base"
    fi
  done
  jq '.disk.sha256 = "0000000000000000000000000000000000000000000000000000000000000000"' \
    "$bad_image/sysemble-vm.json" >"$TMP/evidence/bad-image.json" && mv "$TMP/evidence/bad-image.json" "$bad_image/sysemble-vm.json"

  SYSEMBLE_HOME=$guard_home
  HOST_LOG=$guard_log
  export SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR"
  if ! host_start 1; then
    fail "E15 guard: normal testhost did not start: $(tail -c 300 "$guard_log" | tr '\n' ' ')"
    SYSEMBLE_HOME=$save_home; HOST_LOG=$save_log; SOCKET=$save_socket; export SYSEMBLE_VM_IMAGE_DIR="$save_image"
    return 0
  fi
  run_cli_timeout 330 env up --name guard --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    problems="$problems normal-up-rc:$RC"
  else
    run_cli_timeout 30 env down guard --json
    [ "$RC" -eq 0 ] || problems="$problems normal-down-rc:$RC"
  fi
  host_stop

  # Restart the same home/testhost with the bad image override.
  HOST_LOG="$TMP/guard-bad-host.log"
  export SYSEMBLE_VM_IMAGE_DIR="$bad_image"
  if ! host_start 1; then
    problems="$problems bad-host-start"
  else
    run_cli_timeout 90 env up --name guard --repo "$TMP/repo" --wait=60 --json
    local rc=$RC code message
    code=$(jqr '.error.code' "$OUT"); message=$(jqr '.error.message' "$OUT")
    [ "$rc" -eq 64 ] || problems="$problems guard-rc:$rc"
    [ "$code" = "SYSEMBLE_INVALID_ARGUMENT" ] || problems="$problems guard-code:$code"
    printf '%s' "$message" | grep -q 'env reset' || problems="$problems no-env-reset"
    printf '%s' "$message" | grep -q 'env rm' || problems="$problems no-env-rm"
    local helpers; helpers=$(vm_helpers | wc -l | tr -d ' ')
    [ "$helpers" -eq 0 ] || problems="$problems helper-launched:$helpers"
    run_cli_timeout 30 env status guard --json
    [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
    [ "$(jqr '.data.state' "$OUT")" = "stopped" ] || problems="$problems state:$(jqr '.data.state' "$OUT")"

    if [ -z "$problems" ]; then
      run_cli_timeout 120 env reset guard --json
      [ "$RC" -eq 0 ] || problems="$problems reset-rc:$RC"
      run_cli_timeout 330 env up --name guard --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
      if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; then
        run_cli_timeout 30 env status guard --json
        [ "$RC" -eq 0 ] || problems="$problems post-reset-status-rc:$RC"
        [ "$(jqr '.data.base.disk_sha256' "$OUT")" = "0000000000000000000000000000000000000000000000000000000000000000" ] \
          || problems="$problems reset-sha:$(jqr '.data.base.disk_sha256' "$OUT")"
        run_cli_timeout 30 env down guard --json >/dev/null 2>&1 || true
        run_cli_timeout 30 env rm guard --json >/dev/null 2>&1 || true
      else
        problems="$problems post-reset-up-rc:$RC"
      fi
    fi
  fi
  host_stop
  SYSEMBLE_HOME=$save_home; HOST_LOG=$save_log; SOCKET=$save_socket; export SYSEMBLE_VM_IMAGE_DIR="$save_image"
  if [ -z "$problems" ]; then
    pass "E15 guard: existing workspace rejected image hash change (rc64, env reset/env rm), no helper, state stopped; reset+up ready with new sha"
  else
    fail "E15 guard problems:$problems (rc=${rc:-?}): $(head -c 500 "$OUT" | tr '\n' ' ')"
  fi
}

r68() {
  require_up || return 0
  local problems="" hint="" lines=""
  run_cli_timeout 330 env up --name waittext --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300
  [ "$RC" -eq 0 ] || problems="$problems text-up-rc:$RC"
  hint=$(grep -i 'Ctrl-C' "$ERR" 2>/dev/null | grep -E 'j[a-z0-9]{10}' | head -n 1 || true)
  [ -n "$hint" ] || problems="$problems no-wait-hint"
  run_cli_timeout 30 env down waittext --json >/dev/null 2>&1 || true
  run_cli_timeout 30 env rm waittext --json >/dev/null 2>&1 || true

  run_cli_timeout 330 env up --name waitjson --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] || problems="$problems json-up-rc:$RC"
  lines=$(grep -c . "$OUT" 2>/dev/null | tr -d ' ')
  [ "$lines" = "1" ] || problems="$problems json-lines:$lines"
  jq -e 'type == "object"' "$OUT" >/dev/null 2>&1 || problems="$problems json-shape"
  run_cli_timeout 30 env down waitjson --json >/dev/null 2>&1 || true
  run_cli_timeout 30 env rm waitjson --json >/dev/null 2>&1 || true
  if [ -z "$problems" ]; then
    pass "wait hint: non-JSON stderr carries job id + Ctrl-C message; JSON stdout is exactly one object"
  else
    fail "wait hint/JSON problems:$problems (hint=[$hint] lines=$lines)"
  fi
}

# A file the host puts in the place of one the workspace has just looked at, as
# an editor does when it saves, is there for the very next command.
r69() {
  require_up || return 0
  local problems="" n text replaced=0 again=0 job=""
  for n in 1 2 3 4 5; do
    run_cli env exec --json -- sh -c "echo old >/work/r69-$n; echo old >/work/r69-b$n; cat /work/r69-$n /work/r69-b$n"
    printf 'new %s\n' "$n" >"$TMP/repo/r69.tmp" && mv "$TMP/repo/r69.tmp" "$TMP/repo/r69-$n"
    rm -f "$TMP/repo/r69-b$n"
    run_cli env exec --json -- cat "/work/r69-$n"
    text=$(jqr '.data.stdout' "$OUT")
    [ "$text" = "new $n" ] && replaced=$((replaced + 1)) || problems="$problems read-$n:[$text]$(jqr '.data.stderr' "$OUT" | head -c 120)"
    run_cli env exec --json -- sh -c "echo there >/work/r69-b$n && cat /work/r69-b$n"
    text=$(jqr '.data.stdout' "$OUT")
    # The guest may well read back what it wrote into the file that has gone.
    [ "$text" = there ] && [ "$(cat "$TMP/repo/r69-b$n" 2>/dev/null)" = there ] && again=$((again + 1)) || problems="$problems write-$n:[$text]$(jqr '.data.stderr' "$OUT" | head -c 120)"
  done
  # A command that is left running, too.
  run_cli env exec --json -- cat /work/r69-1
  printf 'for the job\n' >"$TMP/repo/r69.tmp" && mv "$TMP/repo/r69.tmp" "$TMP/repo/r69-1"
  run_cli env exec --detach --json -- cat /work/r69-1
  job=$(jqr '.data.job // empty' "$OUT")
  run_cli_timeout 60 job wait --timeout 30 "$job" --json
  run_cli job logs "$job" --json
  grep -q 'for the job' "$OUT" || problems="$problems job:$(head -c 200 "$OUT")"
  # And what the runtime itself asks twice in a row.
  run_cli env inspect dev --json; run_cli env inspect dev --json
  [ "$RC" -eq 0 ] || problems="$problems inspect-twice-rc:$RC"
  rm -f "$TMP"/repo/r69-*
  if [ -z "$problems" ]; then
    pass "replaced by the host and read by the next command: $replaced of 5; removed by the host and made again: $again of 5; a job and a second inspect as well"
  else
    fail "files of the host's:$problems"
  fi
}

r27() {
  require_up || return 0
  host_stop
  if ! host_start 0; then
    fail "untrusted host did not start"
    return 0
  fi
  local response; response=$(socket_call env.takeover '{"env":"dev"}' e2e user)
  if printf '%s' "$response" | jq -e '.error.code == "SYSEMBLE_USER_IN_CONTROL"' >/dev/null 2>&1; then
    pass "untrusted host rejects a self-declared actor:user takeover"
  else
    fail "untrusted host accepted/answered unexpectedly: $response"
  fi
}

r28() {
  require_up || return 0
  local problems=""
  run_cli history --json
  [ "$RC" -eq 0 ] || problems="$problems query-rc:$RC"
  jqb '.data.records | any(.method == "env.up")' "$OUT" || problems="$problems missing-env.up"
  jqb '.data.records | any(.method == "env.exec")' "$OUT" || problems="$problems missing-env.exec"
  run_cli history verify --json
  [ "$(jqr '.data.ok' "$OUT")" = "true" ] || problems="$problems verify-before"
  local log_file; log_file=$(find "$SYSEMBLE_HOME/oplog" -name '*.jsonl' -type f | head -n 1)
  if [ -n "$log_file" ]; then
    python3 - "$log_file" <<'PY'
import json, sys
path = sys.argv[1]
with open(path) as f:
    lines = f.readlines()
for index, line in enumerate(lines):
    obj = json.loads(line)
    if obj.get("method") == "env.up":
        obj["summary"] = obj.get("summary", "") + " tampered"
        lines[index] = json.dumps(obj, sort_keys=True, separators=(",", ":")) + "\n"
        break
with open(path, "w") as f:
    f.writelines(lines)
PY
    run_cli history verify --json
    if [ "$(jqr '.data.ok' "$OUT")" = "false" ] && jqr '.data.first_break.line != null' "$OUT" >/dev/null 2>&1; then
      pass "history query sees writes; verify passes; tampering is detected at $(jqr '.data.first_break.file' "$OUT"):$(jqr '.data.first_break.line' "$OUT")"
    else
      fail "tampered history was not detected correctly (rc=$RC): $(head -c 400 "$OUT" | tr '\n' ' ')"
    fi
  else
    fail "no operation log file found under $SYSEMBLE_HOME/oplog"
  fi
}

r29() {
  require_up || return 0
  ( cd "$TMP/repo" && exec "$CLI" env exec --json -- sleep 5 ) >"$TMP/evidence/sleep.out" 2>&1 &
  local cpid=$!
  local seen=0
  for _ in $(seq 1 20); do
    if [ -n "$(awake_holders "$HOST_PID")" ]; then seen=1; break; fi
    sleep 0.2
  done
  wait "$cpid" 2>/dev/null || true
  if [ "$seen" -eq 1 ]; then
    if [ -n "$(awake_holders "$HOST_PID")" ]; then
      fail "$AWAKE_BY assertion still held after exec finished"
    else
      pass "$AWAKE_BY assertion appeared while exec was running and was released afterwards"
    fi
  else
    fail "no $AWAKE_BY child of the testhost was observed during exec"
  fi
}

# ---------------------------------------------------------------------------
# R30-R33 recovery, shutdown, cleanup
# ---------------------------------------------------------------------------

r30() {
  require_up || return 0
  local helper machine
  helper=$(dev_helper)
  machine=$(vm_processes "$helper")
  kill -9 "$HOST_PID" 2>/dev/null || true
  wait "$HOST_PID" 2>/dev/null || true
  HOST_PID=""
  local gone=0
  for _ in $(seq 1 150); do
    if ! any_running $machine; then gone=1; break; fi
    sleep 0.1
  done
  if [ "$gone" -ne 1 ]; then
    fail "helper $helper survived testhost kill -9 for 15s"
    return 0
  fi
  if ! host_start 1; then
    fail "testhost did not restart after kill -9"
    return 0
  fi
  run_cli env list --json
  [ "$RC" -eq 0 ] || { fail "kill -9 testhost: env list failed (rc=$RC)"; return 0; }
  local state; state=$(jqr '.data.envs[] | select(.name == "dev") | .state' "$OUT")
  if [ "$state" = "stopped" ] || [ "$state" = "failed" ]; then
    pass "kill -9 testhost: helper exited within 15s; restart recovered dev as $state"
  else
    fail "kill -9 testhost: dev recovered as $state (expected stopped/failed)"
  fi
}

r31() {
  require_up || return 0
  local problems=""
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ] || ! jqb '.ok == true' "$OUT" || [ "$(jqr '.data.result.state' "$OUT")" != "ready" ]; then
    fail "kill -9 helper: could not start dev first (rc=$RC)"
    return 0
  fi
  local helper; helper=$(jqr '.data.result.helper.pid' "$OUT")
  [ -n "$helper" ] || { fail "kill -9 helper: no helper pid"; return 0; }
  local machine; machine=$(vm_processes "$helper")
  kill -9 "$helper" 2>/dev/null || true
  for _ in $(seq 1 50); do any_running $machine || break; sleep 0.1; done
  machine_outlived $machine && problems="$problems machine-survived"
  run_cli env status dev --json
  [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
  [ "$(jqr '.data.state' "$OUT")" = "failed" ] || problems="$problems status-state:$(jqr '.data.state' "$OUT")"
  run_cli env list --json
  [ "$RC" -eq 0 ] || problems="$problems list-rc:$RC"
  [ "$(jqr '.data.envs[] | select(.name == "dev") | .state' "$OUT")" = "failed" ] || problems="$problems list-state"
  run_cli env status dev --json >/dev/null 2>&1 || true
  [ "$RC" -eq 0 ] || problems="$problems status-rc:$RC"
  jq -e '.data.state == "failed" and ((.data.warnings // []) | join(" ") | test("helper|意外"; "i"))' "$OUT" >/dev/null 2>&1 || problems="$problems no-helper-reason"
  run_cli env exec dev --json -- true
  [ "$RC" -ne 0 ] && [ "$RC" -ne 66 ] || problems="$problems exec-not-blocked-on-failed:$RC"
  run_cli_timeout 330 env up --name dev --repo "$TMP/repo" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -eq 0 ] && jqb '.ok == true' "$OUT" && [ "$(jqr '.data.result.state' "$OUT")" = "ready" ]; then
    :
  else
    problems="$problems restart-rc:$RC"
  fi
  if [ -z "$problems" ]; then
    pass "kill -9 helper: status/list report failed with helper reason; exec errors; env up restarts"
  else
    fail "kill -9 helper problems:$problems"
  fi
}

r32() {
  require_up || return 0
  local helper machine
  helper=$(dev_helper)
  machine=$(vm_processes "$helper")
  kill -TERM "$HOST_PID" 2>/dev/null || true
  for _ in $(seq 1 200); do
    kill -0 "$HOST_PID" 2>/dev/null || break
    sleep 0.1
  done
  HOST_PID=""
  local gone=0
  for _ in $(seq 1 150); do
    if ! any_running $machine; then gone=1; break; fi
    sleep 0.1
  done
  if [ "$gone" -eq 1 ]; then
    pass "SIGTERM testhost stopped the helper within 15s"
  else
    fail "SIGTERM testhost left helper $helper running"
  fi
}

r33() {
  require_up || return 0
  run_cli_timeout 30 env down dev --json >/dev/null 2>&1 || true
  run_cli env rm dev --json
  local problems=""
  [ "$RC" -eq 0 ] || problems="$problems rm-rc:$RC"
  [ ! -e "$(workspace_dir)" ] || problems="$problems workspace-dir-remains"
  jqb '.leases.dev == null' "$SYSEMBLE_HOME/net/leases.json" || problems="$problems lease-remains"
  if [ -z "$problems" ]; then
    pass "env rm removed the workspace directory and the lease"
  else
    fail "env rm problems:$problems"
  fi
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

printf 'runtime real E2E: image=%s ref=%s\n' "$IMAGE_DIR" "$IMAGE_REF"
printf 'home=%s repo=%s\n\n' "$SYSEMBLE_HOME" "$TMP/repo"
if [ ! -x "$GUEST_TOOL" ]; then
  printf 'note: %s not found; checkpoint/diff checks will SKIP (build with tools/build-guest.sh)\n' "$GUEST_TOOL"
fi

check R01 "host ready" r01
check R02 "version sees runtime" r02
check R03 "doctor" r03
check R04 "env up" r04
check R57 "env up --file env.yaml" r57
check R48 "env up --wait failure" r48
check R05 "K2 layout" r05
check R06 "network/address" r06
check R07 "idempotent up" r07
check R08 "config change rejected" r08
check R09 "status/list/inspect" r09
check R58 "login dirs" r58
check R59 "guest uid/gid" r59
check R60 "passwordless sudo" r60
check R61 "no sysemble proc" r61
check R62 "no toolchain" r62
check R63 "hello.sh" r63
check R64 "SIGINT readiness" r64
check R66 "control ip subnet" r66
check R67 "sshd penalties" r67
check R68 "wait hint" r68
check R69 "files the host replaces" r69
check R10 "down" r10
check R11 "up after down" r11
check R12 "exec exit/streams" r12
check R13 "exec argv/env/cwd" r13
check R14 "exec 5 MiB non-JSON full" r14
check R40 "exec 5 MiB JSON truncation" r40
check R15 "exec timeout" r15
check R17 "30 execs" r17
check R18 "env run" r18
check R19 "clock sync" r19
check R20 "/work ownership" r20
check R21 "detached job" r21
check R22 "checkpoint" r22
check R23 "checkpoint disk fsck" r23
check R24 "checkpoint list/restore" r24
check R44 "stopped checkpoint/restore" r44
check R45 "kill during checkpoint" r45
check R46 "guest tool delivery" r46
check R37 "env diff" r37
check R38 "gc" r38
if [ "$LONG" -eq 1 ]; then check R51 "long job 20min" r50; else check R50 "long job 90s" r50; fi
if [ "$PROJECT" -eq 1 ]; then check R52 "real project build" r52; fi
check R25 "reset" r25
check R34 "repo-mode ro" r34
check R42 "repo-mode none" r42
check R71 "started again by name" r71
check R43 "address reuse" r43
check R26 "takeover/hard stop" r26
check R47 "takeover command matrix" r47
check R53 "cancel isolation" r53
check R54 "takeover during command" r54
check R55 "down during command" r55
check R56 "reverse process/record check" r56
check R28 "history" r28
check R29 "sleep assertion" r29
check R30 "kill -9 testhost" r30
check R31 "kill -9 helper" r31
check R32 "SIGTERM testhost" r32
check R27 "untrusted takeover" r27
check R33 "env rm" r33
check R35 "two sessions" r35
check R16 "client disconnect silent" r16
check R41 "client disconnect streaming" r41
check R36 "budget" r36
check R39 "network off" r39
check R49 "long SYSEMBLE_HOME" r49
check R65 "image digest guard" r65

# On a Linux host two of the segments after R69 run only when asked for: OF
# works in a sandbox of macOS, and VS is about keeping a machine's memory,
# which the helper there does not do.
later_segments() {
  [ "$HOST_OS" = "Linux" ] || return 0
  [ "$((M2_ONLY + M3_ONLY + M4_ONLY))" -eq 0 ] || return 0
  local id
  for id in ${ONLY//,/ }; do
    case "$id" in R[0-9][0-9]) ;; *) return 0 ;; esac
  done
  return 1
}

if later_segments; then
  if [ "$NO_M2" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then m2_segment_run; fi
  if [ "$NO_M3" -eq 0 ] && [ "$M2_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then m3_segment_run; fi
  if [ "$NO_M4" -eq 0 ] && [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ]; then m4_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then mh_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then mp_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then mv_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then ev_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then bl_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then sb_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then of_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then cl_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then blw_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then prb_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then nw_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then vs_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then in_segment_run; fi
  if [ "$M2_ONLY" -eq 0 ] && [ "$M3_ONLY" -eq 0 ] && [ "$M4_ONLY" -eq 0 ]; then au_segment_run; fi
elif [ "$ONLY_SET" -eq 0 ]; then
  if [ "$NO_M2" -eq 0 ]; then m2_segment_run; fi
  if [ "$NO_M3" -eq 0 ]; then m3_segment_run; fi
  if [ "$NO_M4" -eq 0 ]; then m4_segment_run; fi
  mh_segment_run
  mp_segment_run
  mv_segment_run
  ev_segment_run
  bl_segment_run
  sb_segment_run
  cl_segment_run
  blw_segment_run
  prb_segment_run
  nw_segment_run
  in_segment_run
  au_segment_run
  ID="OF, VS"
  skip "not on a Linux host: OF needs a sandbox of macOS, VS a machine whose memory can be kept; --only runs them"
fi

printf '\nSUMMARY %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
[ -n "$FAILED_IDS" ] && printf 'FAILED:%s\n' "$FAILED_IDS"
if [ "$SMOKE" -eq 1 ]; then
  not_passed=""
  for id in ${SMOKE_IDS//,/ }; do
    case "$PASSED_IDS" in *",$id,"*) ;; *) not_passed="$not_passed $id" ;; esac
  done
  if [ -z "$not_passed" ]; then
    printf 'SMOKE all listed checks passed: %s\n' "$SMOKE_IDS"
  else
    printf 'SMOKE not passed:%s\n' "$not_passed"
    # Neither failed nor skipped: a listed check that never ran.
    [ "$SKIP" -ne 0 ] || exit 1
  fi
fi
if [ "$FAIL" -ne 0 ]; then
  exit 1
fi
exit 0
