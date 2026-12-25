# The OF segment of runtime_real.sh: working without a network, images and
# checkpoints carried to another home, and a verdict replayed there (design
# 0034). Checks R800-R809 (R810-R819 are free). Sourced after the MV segment;
# it uses the suite's own helpers and needs no material from anywhere.
#
# The runtime runs with SYSEMBLE_OFFLINE=1 inside a sandbox that refuses it,
# its helpers and its ssh every way out of this machine but one
# (fixtures/of/deny-outbound.sb says which). What the sandbox does not see is
# what a virtual machine sends: the system's own service carries that. So
# R802 asks from inside the workspace as well.

OF_DIR=""
OF_REPO=""
OF_ENV=""
OF_READY=0
OF_PROFILE_OK=0
OF_LOG_OK=0
OF_PROBLEMS=""
OF_REAL_HOST=""
OF_REAL_IMAGES=""
OF_REAL_ROOT=""
OF_SINCE=""
OF_WATCH_PID=""
OF_CHECKPOINT=""
OF_FIX="$ROOT/tools/e2e/fixtures/of"
# Never answers and belongs to nobody (reserved for documentation).
OF_NOWHERE=192.0.2.1

of_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
of_add() { OF_PROBLEMS="$OF_PROBLEMS $*;"; }
of_value() { jqr "$1" "$OUT" 2>/dev/null; }
of_code() { jqr '.error.code // empty' "$OUT"; }
of_done() { if [ -z "$OF_PROBLEMS" ]; then pass "$1"; else fail "$OF_PROBLEMS"; fi; }
of_need() {
  [ "$OF_READY" -eq 1 ] && return 0
  skip "the OF workspace (R801) is not there"
  return 1
}

# ---------------------------------------------------------------- judges
# They read text and print what is wrong with it, or nothing.

# The sandbox's refusals (`log show`): each address that is neither this
# machine nor in the virtual network. A refused socket in the file system is
# the resolver's, a name look-up. The log of macOS 27 names the port and not
# the address (`network-outbound remote:*:443`); the profile lets this machine
# and port 22 through, so whatever is refused was meant for somewhere else,
# and it is named as the log names it.
of_judge_denials() { # virtual-network-prefix, for example 192.168.64.
  sed -n 's/.*deny([0-9]*) network-outbound[^ ]* *//p' | sort -u | while read -r where; do
    case "$where" in
      "$1"*|127.*|localhost*|'[::1]'*|::1*|'*:'*) ;;
      /private/var/run/mDNSResponder*) printf 'a name look-up (%s) ' "$where" ;;
      /*) ;;
      *) printf '%s ' "${where:-an address the log does not name}" ;;
    esac
  done
}

# The runtime asks whether an address in the machines' network is taken with
# one `ping` before it gives the address out. The profile cannot let that
# through (a rule names a port, and this has none), and the log does not name
# the address, so each ping is recorded as it is started (of_host_program) and
# a refused one is told by its process id: this drops, from the refusals on
# standard input, those of pings that went to a machine.
of_explain_pings() { # virtual-network-prefix file-of-pings
  local line pid where
  while IFS= read -r line || [ -n "$line" ]; do
    pid=$(printf '%s\n' "$line" | sed -n 's/.*Sandbox: ping(\([0-9]*\)) deny.*/\1/p')
    if [ -n "$pid" ]; then
      where=$(awk -v pid="$pid" '$1 == pid { print $NF }' "$2" 2>/dev/null | tail -n 1)
      case "$where" in "$1"?*) continue ;; esac
    fi
    printf '%s\n' "$line"
  done
}

# Connections as `lsof -Fn` names them (`n192.168.64.1:50000->192.168.64.200:22`):
# each that ends elsewhere.
of_judge_connections() { # virtual-network-prefix
  sed -n 's/^n.*->//p' | sort -u | while read -r where; do
    case "$where" in "$1"*|127.*|localhost*|'[::1]'*) ;; *) printf '%s ' "$where" ;; esac
  done
}

# What `doctor` says of the ways out since the runtime started.
of_judge_doctor() { # doctor-json
  local detail
  detail=$(jq -r '(.data // .result) | (.checks[]?, .runtime.checks[]?) | select(.name == "runtime-offline") | .detail' "$1" 2>/dev/null | head -n 1)
  case "$detail" in
    "offline ("*" 0 way(s) to the outside opened,"*) ;;
    '') printf 'doctor has no runtime-offline check' ;;
    *) printf 'doctor says: %s' "$detail" ;;
  esac
}

# --------------------------------------------------------------- the host

of_denials() {
  /usr/bin/log show --start "$OF_SINCE" --style compact \
    --predicate 'eventMessage CONTAINS "network-outbound" AND eventMessage CONTAINS "deny("' 2>/dev/null
}

# Everything that has this segment's directory on its command line is the
# runtime, a helper or an ssh of it. The connection to a machine itself is
# held by ssh's shared connection, a process that calls itself by its control
# socket only (`ssh: /tmp/sysemble-<uid>/<id> [mux]`): those of this user
# are watched too.
of_watch() {
  local mine; mine="($OF_DIR|^ssh: /tmp/sysemble-$(id -u)/)"
  while :; do
    local pids; pids=$(pgrep -f "$mine" | paste -sd, -)
    [ -z "$pids" ] || lsof -nP -a -iTCP -p "$pids" -Fn 2>/dev/null >>"$OF_DIR/connections"
    sleep 1
  done
}

# From here the test host starts sandboxed and offline, away from the
# repository, whose build directory it would find images in.
of_host_program() {
  # Each ping with its process id (the one the log has) and what it was asked.
  mkdir -p "$OF_DIR/bin"
  cat >"$OF_DIR/bin/ping" <<SH
#!/bin/sh
printf '%s %s\n' "\$\$" "\$*" >>"$OF_DIR/pings"
exec /sbin/ping "\$@"
SH
  cat >"$OF_DIR/host.sh" <<SH
#!/bin/sh
cd "$OF_DIR/empty" || exit 1
PATH="$OF_DIR/bin:\$PATH"
export PATH
SYSEMBLE_OFFLINE=1 exec /usr/bin/sandbox-exec -f "$OF_FIX/deny-outbound.sb" "$OF_REAL_HOST" "\$@"
SH
  chmod +x "$OF_DIR/host.sh" "$OF_DIR/bin/ping"
  HOST="$OF_DIR/host.sh"
}

of_home() { # name: switch to another home, as to another machine
  host_stop
  mkdir -p "$OF_DIR/$1/images" || return 1
  export SYSEMBLE_HOME="$OF_DIR/$1"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  host_start 1
}

of_end() {
  if [ -n "$OF_ENV" ] && [ -n "$HOST_PID" ]; then
    run_cli_timeout 120 env rm "$OF_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -z "$OF_WATCH_PID" ] || kill "$OF_WATCH_PID" 2>/dev/null || true
  OF_WATCH_PID=""
  [ -z "$OF_REAL_HOST" ] || HOST=$OF_REAL_HOST
  [ -z "$OF_REAL_IMAGES" ] || export SYSEMBLE_VM_IMAGE_DIR="$OF_REAL_IMAGES"
  [ -z "$OF_REAL_ROOT" ] || export SYSEMBLE_TEST_IMAGE_ROOT="$OF_REAL_ROOT"
  OF_REAL_ROOT=""
  own_tree_writable "$OF_DIR" 2>/dev/null || true
}

# One export or import to its end.
of_job() { # what seconds args...
  local what=$1 seconds=$2
  shift 2
  run_cli_timeout "$((seconds + 60))" "$@" "--wait=$seconds" --json
  [ "$RC" -eq 0 ] || of_add "$what rc=$RC $(of_code): $(of_show "$OUT" 300)"
  [ "$RC" -eq 0 ]
}

# ---------------------------------------------------------------- checks

# The profile itself: it is one, it refuses, and its refusals can be read.
# Nothing is sent: the address belongs to nobody.
r800() {
  ID=R800
  OF_PROBLEMS=""
  OF_DIR="$TMP/of"
  OF_REPO="$OF_DIR/repo"
  mkdir -p "$OF_REPO/of" "$OF_DIR/empty" "$OF_DIR/out" || { fail "cannot make $OF_DIR"; return 0; }
  OF_SINCE=$(date '+%Y-%m-%d %H:%M:%S')
  local box="/usr/bin/sandbox-exec -f $OF_FIX/deny-outbound.sb"
  if ! $box /usr/bin/true 2>"$OF_DIR/out/profile.err"; then
    fail "the profile does not load: $(of_show "$OF_DIR/out/profile.err")"
    return 0
  fi
  local started took tried; started=$(now_ms)
  # sandbox-exec becomes nc, so this is nc's process id, as the log has it.
  $box /usr/bin/nc -z -G 5 "$OF_NOWHERE" 443 >/dev/null 2>&1 &
  tried=$!
  wait "$tried" && of_add "a connection to $OF_NOWHERE:443 came about"
  took=$(( $(now_ms) - started ))
  [ "$took" -lt 3000 ] || of_add "the connection was tried for $took ms, not refused"
  $box python3 -c '
import socket
here = socket.create_server(("127.0.0.1", 0))
socket.create_connection(here.getsockname(), 3)' 2>"$OF_DIR/out/loopback.err" \
    || of_add "loopback is refused too: $(of_show "$OF_DIR/out/loopback.err")"
  [ -n "$OF_PROBLEMS" ] || OF_PROFILE_OK=1
  local i
  for i in $(seq 1 15); do
    of_denials >"$OF_DIR/out/control.log"
    if grep -E "nc\\($tried\\) deny\\([0-9]+\\) network-outbound.*(:443|$OF_NOWHERE)" "$OF_DIR/out/control.log" >/dev/null; then OF_LOG_OK=1; break; fi
    sleep 1
  done
  [ "$OF_LOG_OK" -eq 1 ] || of_add "the refusal is not in the system's log, so R809 cannot read refusals there"
  of_done "the profile loads, refuses $OF_NOWHERE:443 in $took ms, lets loopback through, and its refusal is in the log"
}

r801() {
  ID=R801
  if [ "$OF_PROFILE_OK" -ne 1 ]; then fail "without a working profile (R800) the runtime is not started"; return 0; fi
  OF_REAL_HOST=$HOST
  OF_REAL_IMAGES=${SYSEMBLE_VM_IMAGE_DIR:-}
  host_stop
  of_host_program
  OF_SINCE=$(date '+%Y-%m-%d %H:%M:%S')
  : >"$OF_DIR/connections"
  of_watch &
  OF_WATCH_PID=$!
  if ! of_home here; then fail "the runtime did not start in the sandbox: $(of_show "$HOST_LOG")"; return 0; fi
  OF_ENV="of-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  run_cli_timeout 400 env up --name "$OF_ENV" --repo "$OF_REPO" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -ne 0 ]; then fail "no workspace in the sandbox rc=$RC $(of_code): $(of_show "$OUT" 400)"; return 0; fi
  OF_READY=1
  OF_PROBLEMS=""
  run_cli_timeout 60 env exec "$OF_ENV" --json -- echo of-inside
  of_value '.data.stdout // empty' | grep -q of-inside || of_add "exec: $(of_show "$OUT")"
  run_cli_timeout 30 env status "$OF_ENV" --json
  [ "$(of_value '.data.channels.network')" = off ] || of_add "its network is $(of_value '.data.channels.network')"
  ADDR=$(of_value '.data.address')
  of_done "$OF_ENV is up at $ADDR in the sandbox, reached over ssh, without a network"
}

r802() {
  of_need || return 0
  OF_PROBLEMS=""
  local to
  for to in "1.1.1.1/443" "9.9.9.9/53"; do
    run_cli_timeout 60 env exec "$OF_ENV" --json -- timeout 5 bash -c "</dev/tcp/$to"
    [ "$RC" -ne 0 ] || of_add "the workspace reached $to"
  done
  run_cli_timeout 60 env exec "$OF_ENV" --json -- timeout 8 getent hosts example.com
  [ "$RC" -ne 0 ] || of_add "the workspace looked up a name"
  run_cli_timeout 60 env up --name "$OF_ENV-net" --repo "$OF_REPO" --network on --wait=30 --json
  [ "$(of_code)" = SYSEMBLE_HOST_UNSUPPORTED ] || of_add "asking for a network: $(of_show "$OUT")"
  jqr '.error.next // empty' "$OUT" | grep -q -- '--network off' || of_add "the refusal does not say what to do"
  of_done "from inside nothing outside is reached, and a workspace with a network is refused"
}

r803() {
  of_need || return 0
  OF_PROBLEMS=""
  python3 "$OF_FIX/serial-disk.py" "$OF_REPO/of/disk.img" OF-READY || of_add "no disk"
  cat >"$OF_REPO/of/target.yaml" <<'YAML'
apiVersion: sysemble.dev/target/v1
image: of/disk.img
arch: x86_64
firmware: bios
memory_mb: 256
YAML
  cat >"$OF_REPO/of/check.yaml" <<'YAML'
apiVersion: sysemble.dev/check/v1
target: of/target.yaml
steps:
  - boot: {}
  - wait: {serial: "OF-READY", timeout: 60}
  - assert: {serial: "OF-READY"}
  - fault: {power_cut: {after_s: 1}}
  - boot: {}
  - wait: {serial: "OF-READY", timeout: 60}
  - assert: {serial: "OF-READY"}
YAML
  run_cli_timeout 60 env checkpoint "$OF_ENV" --label of --json
  [ "$RC" -eq 0 ] || of_add "checkpoint rc=$RC $(of_code)"
  run_cli_timeout 480 verify "$OF_ENV" --file of/check.yaml --wait=420 --json
  [ "$(of_value '.data.result.verdict')" = pass ] || of_add "the verdict: $(of_show "$OUT" 500)"
  run_cli_timeout 60 evidence show e1 --json
  OF_CHECKPOINT=$(of_value '.data.manifest.origin.checkpoint // empty')
  [ -n "$OF_CHECKPOINT" ] || of_add "the evidence names no checkpoint: $(of_show "$OUT")"
  run_cli_timeout 60 evidence export e1 --out "$OF_DIR/bundle" --json
  [ "$RC" -eq 0 ] || of_add "evidence export rc=$RC $(of_code): $(of_show "$OUT")"
  ( cd "$OF_DIR/bundle" && shasum -a 256 -c MANIFEST.sha256 >/dev/null 2>&1 ) || of_add "the bundle's manifest does not hold"
  of_done "checkpoint, sealed verdict (pass) with a power cut, evidence out in a bundle"
}

r804() {
  of_need || return 0
  OF_PROBLEMS=""
  local file="$OF_DIR/image.tar" started took
  started=$(now_ms)
  of_job "image export" 900 image export "$IMAGE_REF" --out "$file"
  took=$(( ($(now_ms) - started) / 1000 ))
  local size full
  size=$(( $(wc -c <"$file" 2>/dev/null || echo 0) / 1048576 ))
  full=$(jq -r '.disk.size_bytes // 0' "$IMAGE_DIR/sysemble-vm.json")
  [ "$size" -gt 0 ] && [ "$size" -lt "$(( full / 1048576 ))" ] || of_add "the file is $size MiB, the disk in it $(( full / 1048576 ))"
  run_cli_timeout 60 image export "$IMAGE_REF" --out "$file" --json
  [ "$(of_code)" = SYSEMBLE_INVALID_ARGUMENT ] || of_add "the file was written over: $(of_show "$OUT")"
  # A stock tar reads it.
  tar -tf "$file" >"$OF_DIR/out/members" 2>&1 || of_add "tar cannot list it: $(of_show "$OF_DIR/out/members")"
  of_done "$IMAGE_REF in one file of $size MiB (its disk is $(( full / 1048576 )) MiB) in $took s"
}

r805() {
  of_need || return 0
  OF_PROBLEMS=""
  [ -n "$OF_CHECKPOINT" ] || { skip "no checkpoint from R803"; return 0; }
  local file="$OF_DIR/state.tar" started took
  started=$(now_ms)
  of_job "checkpoint export" 900 checkpoint export "$OF_ENV" "$OF_CHECKPOINT" --out "$file"
  took=$(( ($(now_ms) - started) / 1000 ))
  [ "$(stat -f %Lp "$file" 2>/dev/null)" = 600 ] || of_add "others can read it"
  of_done "$OF_ENV:$OF_CHECKPOINT in one file of $(( $(wc -c <"$file" 2>/dev/null || echo 0) / 1048576 )) MiB in $took s"
}

# Another home, with nothing in it: as on another machine.
r806() {
  of_need || return 0
  OF_PROBLEMS=""
  # This runtime's count ends with it.
  run_cli_timeout 60 doctor --json
  local said; said=$(of_judge_doctor "$OUT")
  [ -z "$said" ] || of_add "$said"
  # Nowhere to find an image but the home: not the development override,
  # and not the test host's own root of images.
  unset SYSEMBLE_VM_IMAGE_DIR
  mkdir -p "$OF_DIR/no-images" || { fail "cannot make $OF_DIR/no-images"; return 0; }
  OF_REAL_ROOT=${SYSEMBLE_TEST_IMAGE_ROOT:-}
  export SYSEMBLE_TEST_IMAGE_ROOT="$OF_DIR/no-images"
  of_home there || { fail "no runtime in the other home: $(of_show "$HOST_LOG")"; return 0; }
  run_cli_timeout 60 env up --name lost --repo "$OF_REPO" --wait=30 --json
  [ "$(of_code)" = SYSEMBLE_HOST_UNSUPPORTED ] || of_add "a missing image: $(of_show "$OUT")"
  jqr '.error.next // empty' "$OUT" | grep -q 'sysemble image import' || of_add "no hint at the import: $(of_show "$OUT")"
  of_job "image import" 900 image import "$OF_DIR/image.tar"
  local dir; dir=$(of_value '.data.result.dir')
  [ -n "$(ls -A "$SYSEMBLE_HOME/images" 2>/dev/null | grep '^\.tmp-')" ] && of_add "something half-made is left"
  local want got
  want=$(jq -r '.disk.sha256' "$IMAGE_DIR/sysemble-vm.json")
  got=$(shasum -a 256 "$dir/disk.img" 2>/dev/null | awk '{print $1}')
  [ "$got" = "$want" ] || of_add "the disk that arrived is $got, not $want"
  of_done "offline without an image: refused with the way to bring one; then it is brought, its disk the same"
}

r807() {
  of_need || return 0
  OF_PROBLEMS=""
  [ -f "$OF_DIR/state.tar" ] || { skip "no exported checkpoint from R805"; return 0; }
  of_job "checkpoint import" 900 checkpoint import "$OF_DIR/state.tar" || { of_done; return 0; }
  local state; state=$(of_value '.data.result.state.id')
  run_cli_timeout 60 env list --all --json
  [ "$(of_value '.data.envs | length')" = 0 ] || of_add "the state is a workspace: $(of_show "$OUT")"
  run_cli_timeout 480 verify replay --bundle "$OF_DIR/bundle" --state "$state" --wait=420 --json
  [ "$RC" -eq 0 ] || of_add "replay rc=$RC $(of_code)"
  [ "$(of_value '.data.result.outcome')" = reproduced ] || of_add "the replay: $(of_show "$OUT" 700)"
  run_cli_timeout 60 evidence verify --json
  [ "$RC" -eq 0 ] || of_add "the replay's evidence does not hold: $(of_show "$OUT")"
  of_done "the verdict is reproduced in the other home, power cut included, on $state"
}

# The same bundle with one step's outcome changed is caught before it runs.
r808() {
  of_need || return 0
  OF_PROBLEMS=""
  run_cli_timeout 60 state list --json
  local state; state=$(of_value '.data.states[0].id // empty')
  [ -n "$state" ] || { skip "no replay state from R807"; return 0; }
  cp -R "$OF_DIR/bundle" "$OF_DIR/changed" && chmod -R u+w "$OF_DIR/changed"
  sed 's/"verdict": *"pass"/"verdict": "fail"/' "$OF_DIR/bundle/verdict.json" >"$OF_DIR/changed/verdict.json"
  run_cli_timeout 120 verify replay --bundle "$OF_DIR/changed" --state "$state" --wait=60 --json
  [ "$(of_code)" = SYSEMBLE_INTEGRITY ] || of_add "a changed bundle: $(of_show "$OUT")"
  of_done "a changed bundle is refused and nothing runs"
}

# Everything since R801: what was refused, what was connected, what the
# runtime counted.
r809() {
  of_need || return 0
  OF_PROBLEMS=""
  local net=${ADDR%.*}. said
  run_cli_timeout 60 doctor --json
  said=$(of_judge_doctor "$OUT")
  [ -z "$said" ] || of_add "$said"
  sleep 3
  if [ "$OF_LOG_OK" -eq 1 ]; then
    of_denials | grep -E 'sysemble|ssh|ping|caffeinate' >"$OF_DIR/out/denials.log"
    said=$(of_explain_pings "$net" "$OF_DIR/pings" <"$OF_DIR/out/denials.log" | of_judge_denials "$net")
    [ -z "$said" ] || of_add "tried to reach out: $said"
  else
    of_add "the sandbox's refusals cannot be read (R800)"
  fi
  said=$(of_judge_connections "$net" <"$OF_DIR/connections")
  [ -z "$said" ] || of_add "connected elsewhere: $said"
  grep -q '^n.*->' "$OF_DIR/connections" || of_add "the watch saw no connection at all, not even to a machine"
  local pings; pings=$(grep -c 'Sandbox: ping(' "$OF_DIR/out/denials.log" 2>/dev/null); pings=${pings:-0}
  of_done "since R801 no attempt to leave this machine: none refused, none connected, none counted by the runtime ($pings refused ping(s) asked the machines' own network whether an address was taken)"
}

of_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in *,OF,*|*,R8[01][0-9],*) return 0 ;; esac
  return 1
}

# Each check builds on the ones before it, so the segment runs as a whole.
of_segment_run() {
  of_wanted || return 0
  printf '\n--- OF segment (offline, archives, replay; design 0034) ---\n'
  local n
  for n in 0 1 2 3 4 5 6 7 8 9; do
    ID="R80$n"
    NOW_MS=$(now_ms)
    "r80$n"
    printf '     %-4s took %s s\n' "$ID" "$(( $(elapsed_ms) / 1000 ))"
  done
  of_end
}
