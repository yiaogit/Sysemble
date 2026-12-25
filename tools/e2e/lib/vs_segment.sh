# The VS segment of runtime_real.sh: a machine kept with its memory and gone on
# from (docs/design/0028-suspend-resume.md, section 8: S37), checks R700-R709.
# Sourced after the NW segment; it uses the MP segment's image and helpers.
#
# Everything here is the user's: the workspace is taken over at the start and
# the requests go through the test host's door for the user. The system gives
# out the key for a machine's memory only while the Mac's screen is unlocked,
# so with the screen locked the segment checks that this is said (R701) and
# skips the rest. No window is put on the screen.

VS_ENV=""
VS_DIR=""
VS_REPO=""
VS_READY=0
VS_PEER_READY=0
VS_PROBLEMS=""
VS_SESSION=vs
VS_LOCKED=0
VS_ANSWER=""

vs_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
vs_add() { VS_PROBLEMS="$VS_PROBLEMS $*;"; }
vs_done() {
  if [ -z "$VS_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    vs_fail "$VS_PROBLEMS"
  fi
}
# A failure, unless the screen was locked while the check ran: then what it
# found says nothing, and the check is one of those still to be run.
vs_fail() {
  if [ "$VS_LOCKED" -eq 0 ] && vs_locked; then
    VS_LOCKED=1
    skip "the screen of this Mac is locked: since this check began; it had found: $*"
  else
    fail "$*"
  fi
}
# Not `ioreg | grep -q`: grep leaves at the match, and with pipefail what ioreg
# says to that counts as no match.
vs_locked() { [[ "$(ioreg -n Root -d1 2>/dev/null)" == *'"CGSSessionScreenIsLocked"=Yes'* ]]; }

# One request of the user's; its last frame is $VS_ANSWER.
vs_user() { # method params
  VS_ANSWER="$VS_DIR/out/$ID-$1.json"
  socket_call "$1" "$2" "$VS_SESSION" user >"$VS_ANSWER" 2>/dev/null
}
vs_value() { jqr "$1" "$VS_ANSWER" 2>/dev/null; }
vs_code() { vs_value '.error.code // empty'; }

# A command of the user's in the workspace; what it said is printed. Each has
# a file of its own to say it in: one the host removes and the guest makes
# again a moment later is not there for the guest, which remembers the old one.
vs_run() { # script
  local answer="$VS_DIR/out/run.json" said="said-$RANDOM$RANDOM" params
  params=$(jq -cn --arg env "$VS_ENV" --arg script "{ $1; } >/work/vs/$said 2>&1" '{env: $env, argv: ["sh", "-c", $script], timeout_s: 60}')
  socket_call env.exec "$params" "$VS_SESSION" user >"$answer" 2>/dev/null
  [ "$(jqr '.result.exit_code' "$answer")" = 0 ] || printf 'NOT RUN %s ' "$(vs_show "$answer" 200)"
  cat "$VS_REPO/vs/$said" 2>/dev/null
}
vs_run_peer() { # script
  local answer="$VS_DIR/out/run-peer.json" params
  params=$(jq -cn --arg env "$VS_ENV" --arg script "$1" '{env: $env, name: "vp", argv: ["sh", "-c", $script], timeout_s: 60}')
  socket_call target.exec "$params" "$VS_SESSION" user >"$answer" 2>/dev/null
  [ "$(jqr '.result.exit_code' "$answer")" = 0 ] || printf 'NOT RUN %s ' "$(vs_show "$answer" 200)"
  jqr '.result.stdout // empty' "$answer"
}
# Start the workspace as the user: while it is in the user's hands an agent's
# `env up` is refused.
vs_up() {
  vs_user env.up "{\"name\":\"$VS_ENV\",\"repo\":\"$VS_REPO\",\"display\":true,\"sound\":true}"
  local job; job=$(vs_value '.result.job // empty')
  [ -n "$job" ] || return 1
  run_cli_timeout 400 job wait --timeout 300 "$job" --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state // .data.state' "$OUT")" = ready ]
}
vs_env() { printf '{"env":"%s","action":"%s"}' "$VS_ENV" "$1"; }
vs_peer() { printf '{"env":"%s","name":"vp","action":"%s"}' "$VS_ENV" "$1"; }
vs_helpers() { ps -axww -o args= | grep -c '[s]ysemble-vm serve'; }

vs_need() {
  VS_PROBLEMS=""
  if [ "$VS_READY" -ne 1 ]; then skip "the VS setup (R700) did not go through"; return 1; fi
  if [ "$VS_LOCKED" -eq 1 ] || vs_locked; then
    VS_LOCKED=1
    skip "the screen of this Mac is locked: the system gives out no key for a machine's memory"
    return 1
  fi
  return 0
}

# A program that counts, once a second, and leaves its number and process.
VS_COUNT='setsid sh -c '"'"'echo $$ >/tmp/vs.pid; n=0; while :; do n=$((n + 1)); echo $n >/tmp/vs.count.new; mv /tmp/vs.count.new /tmp/vs.count; sleep 1; done'"'"' >/dev/null 2>&1 </dev/null & sleep 2; cat /tmp/vs.pid'
VS_LOOK='p=$(cat /tmp/vs.pid); kill -0 $p 2>/dev/null && echo "alive $p $(cat /tmp/vs.count)" || echo "gone $p"; echo "clock $(date +%s)"; echo "uptime $(cut -d. -f1 /proc/uptime)"'

# What two looks say that they should not, or nothing.
vs_judge() { # before after
  local before_pid after_pid before_n after_n before_up after_up
  before_pid=$(printf '%s\n' "$1" | awk '$1 == "alive" {print $2}'); before_n=$(printf '%s\n' "$1" | awk '$1 == "alive" {print $3}')
  after_pid=$(printf '%s\n' "$2" | awk '$1 == "alive" {print $2}'); after_n=$(printf '%s\n' "$2" | awk '$1 == "alive" {print $3}')
  before_up=$(printf '%s\n' "$1" | awk '$1 == "uptime" {print $2}'); after_up=$(printf '%s\n' "$2" | awk '$1 == "uptime" {print $2}')
  [ -n "$before_pid" ] || { printf 'the program was not there before: %s' "$(printf '%s' "$1" | tr '\n' '|')"; return; }
  [ "$before_pid" = "$after_pid" ] || { printf 'the program is not the same one: %s -> %s' "$before_pid" "$(printf '%s' "$2" | tr '\n' '|')"; return; }
  [ "$after_n" -ge "$before_n" ] 2>/dev/null || printf 'the count went from %s to %s; ' "$before_n" "$after_n"
  [ "$after_up" -ge "$before_up" ] 2>/dev/null || printf 'the uptime went from %s to %s; ' "$before_up" "$after_up"
}
vs_clock_off() { # look
  local then; then=$(printf '%s\n' "$1" | awk '$1 == "clock" {print $2}')
  [ -n "$then" ] && python3 -c "print(abs(int($(date +%s)) - int($then)))"
}

vs_begin() {
  host_stop
  VS_ENV="vs-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  VS_DIR="$TMP/vs"
  VS_REPO="$VS_DIR/repo"
  mkdir -p "$VS_DIR/home/images" "$VS_REPO/mp" "$VS_REPO/vs" "$VS_DIR/out" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$VS_ENV
  MP_DIR=$VS_DIR
  MP_REPO=$VS_REPO
  MP_SESSION=$VS_SESSION
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$VS_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$VS_ENV" --repo "$VS_REPO" --display --sound --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(jqr '.data.result.state' "$OUT")" = ready ]
}

vs_end() {
  if [ -n "$VS_ENV" ] && [ -n "$HOST_PID" ]; then
    ID=R70x
    vs_user target.suspend "$(vs_peer discard)"
    vs_user env.suspend "$(vs_env discard)"
    vs_user env.handback "{\"env\":\"$VS_ENV\"}"
    mp_clear_targets
    run_cli_timeout 120 env rm "$VS_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$VS_DIR" ] && chmod -R u+w "$VS_DIR/home/evidence" "$VS_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

r700() {
  ID=R700
  if ! vs_begin; then fail "a workspace with a display and sound did not start: $(vs_show "$OUT") $(vs_show "$HOST_LOG")"; return 0; fi
  VS_READY=1
  local peer="with a peer target"
  if ! mp_material; then peer="no peer target: ${MP_WHY:-unknown}"
  elif ! mp_prepare_ssh; then peer="no peer target: $MP_SSH_WHY"
  else
    printf 'apiVersion: sysemble.dev/target/v1\nimage: mp/debian-ssh.raw\narch: aarch64\nbackend: peer\ncpus: 2\nmemory_mb: 2048\nnetwork: ssh\naccess:\n  ssh: {user: root, key: mp/id}\n' >"$VS_REPO/vs/peer.yaml"
    run_cli_timeout 150 target up "$VS_ENV" --name vp --file vs/peer.yaml --json
    if [ "$RC" -ne 0 ]; then peer="no peer target: rc=$RC $(vs_show "$OUT")"
    elif ! mp_wait_address vp 120; then peer="no peer target: no address $(mp_serial_tail vp)"
    else
      local deadline=$(( $(date +%s) + 90 ))
      while :; do
        run_cli_timeout 90 target exec "$VS_ENV" --name vp --json -- true
        [ "$RC" -eq 0 ] && { VS_PEER_READY=1; break; }
        [ "$(date +%s)" -lt "$deadline" ] || { peer="no peer target: SSH does not answer: $(vs_show "$OUT")"; break; }
        sleep 3
      done
    fi
  fi
  vs_user env.takeover "{\"env\":\"$VS_ENV\"}"
  [ -z "$(vs_code)" ] || { fail "takeover: $(vs_show "$VS_ANSWER")"; VS_READY=0; return 0; }
  vs_locked && VS_LOCKED=1
  if [ "$VS_PEER_READY" -eq 1 ]; then
    pass "$VS_ENV with a display and sound, $peer, in the user's hands; the screen is $([ "$VS_LOCKED" -eq 1 ] && echo locked || echo unlocked)"
  else fail "$peer"; fi
}

# S37 a: what the machines say of themselves; and with the screen locked, that
# a suspend says so and leaves the machine running.
r701() {
  VS_PROBLEMS=""
  [ "$VS_READY" -eq 1 ] || { skip "the VS setup (R700) did not go through"; return 0; }
  vs_user env.status "{\"env\":\"$VS_ENV\"}"
  local own; own=$(jq -cS '.result.suspend' "$VS_ANSWER" 2>/dev/null)
  [ "$own" = '{"supported":true,"suspended":false}' ] || vs_add "the workspace: $own"
  local peer="not asked"
  if [ "$VS_PEER_READY" -eq 1 ]; then
    vs_user target.status "{\"env\":\"$VS_ENV\",\"name\":\"vp\"}"
    peer=$(jq -cS '.result.suspend' "$VS_ANSWER" 2>/dev/null)
    [ "$peer" = '{"supported":true,"suspended":false}' ] || vs_add "the peer target: $peer"
  fi
  if [ "$VS_LOCKED" -eq 1 ]; then
    [ "$VS_PEER_READY" -eq 0 ] || { vs_user target.suspend "$(vs_peer suspend)"; [ "$(vs_code)" = SYSEMBLE_BUSY ] || vs_add "suspend with the screen locked: $(vs_show "$VS_ANSWER")"; }
    [ "$VS_PEER_READY" -eq 0 ] || [ "$(vs_run_peer 'echo there' | tr -d '\n')" = there ] || vs_add "the target does not go on after the refusal"
    vs_done "both can be kept; with the screen locked a suspend is refused with SYSEMBLE_BUSY and the machine runs on"
  else
    vs_done "both can be kept, sound device and all"
  fi
}

# S37 b to h for the peer target.
r702() {
  vs_need || return 0
  [ "$VS_PEER_READY" -eq 1 ] || { skip "the peer target of R700 is not there"; return 0; }
  local before after why saved_ms bytes resumed_ms off
  vs_run_peer "$VS_COUNT" >/dev/null
  before=$(vs_run_peer "$VS_LOOK")
  vs_user target.suspend "$(vs_peer suspend)"
  [ "$(vs_value '.result.suspended')" = true ] || { vs_fail "suspend: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  saved_ms=$(vs_value '.result.ms'); bytes=$(vs_value '.result.bytes')
  [ "$(ps -axww -o args= | grep '[s]ysemble-vm serve' | grep -c -- '--mode target')" = 0 ] || vs_add "its helper still runs"
  vs_user target.status "{\"env\":\"$VS_ENV\",\"name\":\"vp\"}"
  [ "$(vs_value '.result.suspend | "\(.suspended) \(.resumable)"')" = "true true" ] || vs_add "status: $(jq -c '.result.suspend' "$VS_ANSWER")"
  sleep 8
  vs_user target.suspend "$(vs_peer resume)"
  [ "$(vs_value '.result.suspended')" = false ] || { vs_fail "resume: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  resumed_ms=$(vs_value '.result.ms')
  after=$(vs_run_peer "$VS_LOOK")
  why=$(vs_judge "$before" "$after")
  [ -z "$why" ] || vs_add "$why"
  off=$(vs_clock_off "$after")
  vs_done "kept in $saved_ms ms ($bytes bytes), goes on in $resumed_ms ms; the same program counts on; its clock is ${off:-?} s behind"
}

# S37 b to h for the workspace.
r703() {
  vs_need || return 0
  local before after why saved_ms bytes resumed_ms off address
  # A workspace waits for its peer targets.
  if [ "$VS_PEER_READY" -eq 1 ]; then
    vs_user env.suspend "$(vs_env suspend)"
    [ "$(vs_code)" = SYSEMBLE_BUSY ] || vs_add "with a peer target running: $(vs_show "$VS_ANSWER")"
    vs_user target.suspend "$(vs_peer suspend)"
    [ "$(vs_value '.result.suspended')" = true ] || vs_add "the peer target first: $(vs_show "$VS_ANSWER")"
  fi
  vs_run "$VS_COUNT" >/dev/null
  printf 'before\n' >"$VS_REPO/vs/shared.txt"
  [ "$(vs_run 'cat /work/vs/shared.txt')" = before ] || vs_add "the share before"
  before=$(vs_run "$VS_LOOK")
  vs_user env.status "{\"env\":\"$VS_ENV\"}"; address=$(vs_value '.result.address')
  vs_user env.forward "{\"env\":\"$VS_ENV\",\"action\":\"add\",\"guest_port\":22}"
  vs_user env.suspend "$(vs_env suspend)"
  [ "$(vs_value '.result.suspended')" = true ] || { vs_fail "suspend: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  saved_ms=$(vs_value '.result.ms'); bytes=$(vs_value '.result.bytes')
  [ "$(vs_helpers)" = 0 ] || vs_add "$(vs_helpers) helpers still run"
  vs_user forward.list '{}'
  [ "$(vs_value '.result.forwards | length')" = 0 ] || vs_add "a forward is open into a suspended workspace"
  # Refused meanwhile: a command, the handback, a checkpoint.
  vs_user env.exec "{\"env\":\"$VS_ENV\",\"argv\":[\"true\"]}"; [ "$(vs_code)" = SYSEMBLE_BUSY ] || vs_add "a command: $(vs_show "$VS_ANSWER")"
  vs_user env.handback "{\"env\":\"$VS_ENV\"}"; [ "$(vs_code)" = SYSEMBLE_BUSY ] || vs_add "the handback: $(vs_show "$VS_ANSWER")"
  vs_user env.checkpoint "{\"env\":\"$VS_ENV\"}"; [ "$(vs_code)" = SYSEMBLE_BUSY ] || vs_add "a checkpoint: $(vs_show "$VS_ANSWER")"
  printf 'changed meanwhile\n' >"$VS_REPO/vs/shared.txt"
  sleep 8
  vs_user env.suspend "$(vs_env resume)"
  [ "$(vs_value '.result.suspended')" = false ] || { vs_fail "resume: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  resumed_ms=$(vs_value '.result.ms')
  after=$(vs_run "$VS_LOOK")
  why=$(vs_judge "$before" "$after")
  [ -z "$why" ] || vs_add "$why"
  off=$(vs_clock_off "$after")
  [ "${off:-99}" -le 2 ] || vs_add "the clock is ${off:-?} s off after it was set"
  vs_user env.status "{\"env\":\"$VS_ENV\"}"
  [ "$(vs_value '.result.address')" = "$address" ] || vs_add "the address was $address and is $(vs_value '.result.address')"
  local read; read=$(vs_run 'cat /work/vs/shared.txt')
  [ "$read" = "changed meanwhile" ] || vs_add "a file changed meanwhile reads [$read]"
  vs_run 'echo written >/work/vs/back.txt' >/dev/null
  [ "$(cat "$VS_REPO/vs/back.txt" 2>/dev/null)" = written ] || vs_add "what the guest writes does not arrive"
  if [ "$VS_PEER_READY" -eq 1 ]; then
    vs_user target.suspend "$(vs_peer resume)"
    [ "$(vs_value '.result.suspended')" = false ] || vs_add "the peer target afterwards: $(vs_show "$VS_ANSWER" 400)"
    [ "$(vs_run_peer 'echo there' | tr -d '\n')" = there ] || vs_add "the peer target does not answer afterwards"
  fi
  vs_done "kept in $saved_ms ms ($bytes bytes), goes on in $resumed_ms ms; the same program counts on, clock ${off} s off, address $address, both directions of the share, a change made meanwhile seen"
}

# S37 i: the picture comes again, the size it was.
r704() {
  vs_need || return 0
  local before after
  vs_picture() { # name
    vs_user env.frame "{\"env\":\"$VS_ENV\"}"
    jqr '.result.png_base64 // empty' "$VS_ANSWER" | base64 -d >"$VS_DIR/out/$1.png" 2>/dev/null
    vs_value '"\(.result.frame.width)x\(.result.frame.height)"'
  }
  before=$(vs_picture before)
  vs_quiet_peer
  vs_user env.suspend "$(vs_env suspend)"
  vs_user env.suspend "$(vs_env resume)"
  [ "$(vs_value '.result.suspended')" = false ] || { vs_fail "suspend and resume: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  after=$(vs_picture after)
  [ "$before" = "$after" ] && [ "${before%%x*}" -gt 0 ] 2>/dev/null || vs_add "the picture was $before and is $after"
  vs_user env.frame "{\"env\":\"$VS_ENV\"}"
  [ -z "$(vs_code)" ] || vs_add "a picture afterwards: $(vs_show "$VS_ANSWER")"
  vs_done "a picture of $after before and after"
}

# The peer target must not run while the workspace is suspended.
vs_quiet_peer() {
  [ "$VS_PEER_READY" -eq 1 ] || return 0
  vs_user target.suspend "$(vs_peer suspend)"
  [ "$(vs_value '.result.suspended')" = true ] || vs_add "the peer target would not be suspended: $(vs_show "$VS_ANSWER")"
}

# S37 m: ten times in a row, both machines.
r705() {
  vs_need || return 0
  vs_quiet_peer
  local i before after why worst=0 ms
  vs_run "$VS_COUNT" >/dev/null
  before=$(vs_run "$VS_LOOK")
  for i in 1 2 3 4 5 6 7 8 9 10; do
    vs_user env.suspend "$(vs_env suspend)"
    [ "$(vs_value '.result.suspended')" = true ] || { vs_add "suspend $i: $(vs_show "$VS_ANSWER")"; break; }
    vs_user env.suspend "$(vs_env resume)"
    [ "$(vs_value '.result.suspended')" = false ] || { vs_add "resume $i: $(vs_show "$VS_ANSWER")"; break; }
    ms=$(vs_value '.result.ms'); [ "$ms" -gt "$worst" ] 2>/dev/null && worst=$ms
  done
  after=$(vs_run "$VS_LOOK")
  why=$(vs_judge "$before" "$after")
  [ -z "$why" ] || vs_add "$why"
  vs_done "ten times suspended and gone on, the slowest in $worst ms, the same program counting"
}

# S37 l: the runtime is killed while a machine is suspended, and while the
# memory is being written.
r706() {
  vs_need || return 0
  local before after why
  vs_run "$VS_COUNT" >/dev/null
  before=$(vs_run "$VS_LOOK")
  vs_quiet_peer
  vs_user env.suspend "$(vs_env suspend)"
  [ "$(vs_value '.result.suspended')" = true ] || { vs_fail "suspend: $(vs_show "$VS_ANSWER")"; return 0; }
  kill -KILL "$HOST_PID" 2>/dev/null; wait "$HOST_PID" 2>/dev/null; HOST_PID=""
  host_start 1 || { vs_fail "the runtime did not start again"; VS_READY=0; return 0; }
  vs_user env.status "{\"env\":\"$VS_ENV\"}"
  [ "$(vs_value '.result.suspend.suspended')" = true ] || vs_add "after the kill: $(jq -c '.result.suspend' "$VS_ANSWER" 2>/dev/null)"
  vs_user env.suspend "$(vs_env resume)"
  [ "$(vs_value '.result.suspended')" = false ] || { vs_fail "resume after the kill: $(vs_show "$VS_ANSWER" 500)"; return 0; }
  after=$(vs_run "$VS_LOOK")
  why=$(vs_judge "$before" "$after")
  [ -z "$why" ] || vs_add "$why"
  # Now in the middle of it.
  ( socket_call env.suspend "$(vs_env suspend)" "$VS_SESSION" user >"$VS_DIR/out/r706-cut.json" 2>/dev/null ) &
  local asking=$! i
  for i in $(seq 1 200); do [ -d "$SYSEMBLE_HOME/workspaces/$VS_ENV/suspending" ] && break; sleep 0.02; done
  kill -KILL "$HOST_PID" 2>/dev/null; wait "$HOST_PID" 2>/dev/null; HOST_PID=""
  wait "$asking" 2>/dev/null
  wait_no_vm || vs_add "a machine outlives the runtime"
  host_start 1 || { vs_fail "the runtime did not start again"; VS_READY=0; return 0; }
  [ ! -e "$SYSEMBLE_HOME/workspaces/$VS_ENV/suspending" ] || vs_add "half a memory was left"
  vs_user env.status "{\"env\":\"$VS_ENV\"}"
  local state; state=$(vs_value '"\(.result.state) \(.result.suspend.suspended)"')
  case "$state" in
    "stopped false") vs_up || vs_add "the workspace does not start again: $(vs_show "$VS_ANSWER") $(vs_show "$OUT")" ;;
    "stopped true") vs_user env.suspend "$(vs_env resume)" ;;
    *) vs_add "after a kill in the middle: $state" ;;
  esac
  [ "$(vs_run 'echo there')" = there ] || vs_add "the workspace does not come back after it"
  vs_done "suspended through a kill of the runtime and gone on; killed in the middle: nothing half left, the workspace ($state) starts again"
}

# S37 j: discarding leaves the disk of that moment, in order.
r707() {
  vs_need || return 0
  vs_run 'echo kept >/home/dev/vs-kept; sync' >/dev/null
  vs_quiet_peer
  vs_user env.suspend "$(vs_env suspend)"
  [ "$(vs_value '.result.suspended')" = true ] || { vs_fail "suspend: $(vs_show "$VS_ANSWER")"; return 0; }
  vs_user env.suspend "$(vs_env discard)"
  [ "$(vs_value '.result.suspended')" = false ] || vs_add "discard: $(vs_show "$VS_ANSWER")"
  [ -z "$(ls "$SYSEMBLE_HOME/workspaces/$VS_ENV" | grep -i suspend)" ] || vs_add "left: $(ls "$SYSEMBLE_HOME/workspaces/$VS_ENV" | grep -i suspend | tr '\n' ' ')"
  vs_up || { vs_fail "the workspace does not start after a discard: $(vs_show "$VS_ANSWER") $(vs_show "$OUT")"; VS_READY=0; return 0; }
  [ "$(vs_run 'cat /home/dev/vs-kept')" = kept ] || vs_add "the file is not on the disk"
  local bad; bad=$(vs_run 'sudo -n dmesg | grep -i "ext4.*error\|I/O error" | head -n 3; true')
  [ -z "$bad" ] || vs_add "the kernel says: $bad"
  VS_PEER_READY=0
  vs_done "discarded: the workspace starts with the disk of that moment, no errors in its file system"
}

# S37 k: another machine does not go on from the memory: the framework itself
# refuses, with the runtime out of the way.
r708() {
  vs_need || return 0
  local home="$VS_DIR/k" image="$VS_REPO/mp/debian-ssh.raw" rc
  [ -f "$image" ] || { skip "no image of R700"; return 0; }
  rm -rf "$home"; mkdir -p "$home/suspending" || { vs_fail "no directory"; return 0; }
  cp -c "$image" "$home/disk.img" 2>/dev/null || cp "$image" "$home/disk.img"
  python3 - "$HELPER" "$home" >"$VS_DIR/out/r708.txt" 2>&1 <<'PY'
import json, subprocess, sys, time
helper, home = sys.argv[1:3]
def start(memory, *more):
    return subprocess.Popen([helper, "serve", "--mode", "target", "--state-dir", home, "--name", "k",
        "--disk", home + "/disk.img", "--memory-mb", str(memory), "--control-stdin", *more],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
def until(process, wanted):
    for line in process.stdout:
        said = json.loads(line)
        if wanted(said):
            return said
    return None
one = start(1024)
ready = until(one, lambda said: said.get("event") == "ready")
print("ready", json.dumps(ready.get("save_restore")))
time.sleep(5)
memory = home + "/suspending/memory.vzstate"
def ask(process, **command):
    process.stdin.write(json.dumps(command) + "\n"); process.stdin.flush()
    return until(process, lambda said: said.get("cmd") == command["cmd"])
for bad in ("/tmp/elsewhere", home + "/memory", home + "/suspending/../x"):
    print("invalid", ask(one, cmd="save", path=bad).get("kind"))
print("save", json.dumps(ask(one, cmd="save", path=memory)))
print("again", ask(one, cmd="save", path=memory).get("kind"))
print("stop", ask(one, cmd="stop").get("ok")); one.communicate(timeout=30)
for name, size in (("other", 1536), ("same", 1024)):
    two = start(size, "--restore", memory)
    said = until(two, lambda said: said.get("event") == "ready")
    if said:
        print(name, "ready"); print("stop", ask(two, cmd="stop").get("ok"))
    err = two.communicate(timeout=60)[1]
    print(name, "exit", two.returncode, " ".join(line for line in err.splitlines() if "restore" in line)[:300])
PY
  rc=$?
  local said; said=$(cat "$VS_DIR/out/r708.txt")
  [ "$rc" -eq 0 ] || vs_add "the script: $(printf '%s' "$said" | tail -n 3 | tr '\n' ' ')"
  [ "$(printf '%s\n' "$said" | grep -c '^invalid invalid$')" = 3 ] || vs_add "paths that are none: $(printf '%s\n' "$said" | grep '^invalid' | tr '\n' ' ')"
  printf '%s\n' "$said" | grep -q '^again invalid$' || vs_add "a file that is there: $(printf '%s\n' "$said" | grep '^again')"
  printf '%s\n' "$said" | grep -q '^other exit 4 .*cannot restore the saved memory' || vs_add "with other memory: $(printf '%s\n' "$said" | grep '^other' | tr '\n' ' ')"
  printf '%s\n' "$said" | grep -q '^same ready$' || vs_add "as it was: $(printf '%s\n' "$said" | grep '^same' | tr '\n' ' ')"
  [ "$(stat -f %Lp "$home/suspending/memory.vzstate" 2>/dev/null)" = 600 ] || vs_add "the memory file has mode $(stat -f %Lp "$home/suspending/memory.vzstate" 2>/dev/null)"
  rm -rf "$home"
  vs_done "with 1536 MiB instead of 1024 the framework refuses and the helper ends with 4; as it was it goes on; four paths refused"
}

# The user's acts are in the history.
r709() {
  vs_need || return 0
  run_cli_timeout 60 history --limit 500 --json
  local said want; said=$(jq -r '.data.records[]? | select(.method == "env.suspend" or .method == "target.suspend") | "\(.actor) \(.summary)"' "$OUT" 2>/dev/null)
  for want in 'user .*挂起（连同内存）' 'user .*继续运行' 'user .*丢弃挂起的内存'; do
    printf '%s\n' "$said" | grep -q "$want" || vs_add "the history does not say [$want]"
  done
  vs_done "$(printf '%s\n' "$said" | grep -c .) rows, the user's"
}

vs_check() {
  local started before
  started=$(now_ms)
  before=$((PASS + FAIL + SKIP))
  if [ "$ONLY_SET" -eq 1 ] && [[ ",$ONLY," == *",VS,"* ]]; then
    ID=$1
    "$3"
  else
    check "$@"
  fi
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

vs_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,VS,*|*,R70[0-9],*) return 0 ;;
  esac
  return 1
}

vs_segment_run() {
  vs_wanted || return 0
  printf '\n--- VS segment (suspend and resume 0028) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r700
  printf '     %-4s took %s s\n' R700 "$(( ($(now_ms) - started) / 1000 ))"
  vs_check R701 "what can be kept" r701
  vs_check R702 "a peer target suspended and gone on" r702
  vs_check R703 "a workspace suspended and gone on" r703
  vs_check R704 "the picture afterwards" r704
  vs_check R705 "ten times" r705
  vs_check R706 "the runtime killed" r706
  vs_check R707 "discarded" r707
  vs_check R708 "another machine" r708
  vs_check R709 "suspending in the history" r709
  vs_end
  printf 'VS segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}
