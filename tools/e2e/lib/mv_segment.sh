# The MV segment of runtime_real.sh: the native window of a machine's screen
# (design 0027, docs/plan/MV-contract.md section 5). Acceptance 18, checks
# R600-R609: nothing comes on the screen, always run. Acceptance 19, checks
# R610-R621: a window is on the screen and a person (or a program that acts
# for one) uses it; skipped unless --on-screen is given.
# Sourced after the MP segment, whose materials and helpers it uses.
#
# The segment has a workspace with a display and, in it, a peer target from
# the MP segment's image (the copy with a root shell on the serial port and
# the pointer reader).
#
# How an on-screen check waits: it prints one line beginning with DO or ASK
# and then watches the window state, the history or what the guest received,
# or, for ASK, a file that the line names. It clicks and types nothing. Each
# of these checks opens the windows that it needs itself, so one can be run
# by itself (`--on-screen --only R613`). SYSEMBLE_E2E_PERSON_WAIT is how many
# seconds a step waits for the person (300). SYSEMBLE_E2E_ANSWER_FILE names
# the file an ASK waits for; without it the file is inside the run's own
# temporary directory.

MV_ENV=""
MV_PLAIN_ENV=""
MV_DIR=""
MV_REPO=""
MV_READY=0
MV_PROBLEMS=""
MV_SESSION="mv"
MV_OWNER=agent
MV_EV_READY=0
MV_EV_WHY=""
MV_PEER=pe
MV_EMULATED=em
MV_WIDTH=1280
MV_HEIGHT=800
MV_SEQ=0
MV_N=0
MV_HEX=""
MV_ANSWER=""
MV_ANSWER_FILE=""
MV_FIX="$ROOT/tools/e2e/fixtures/mv"
MV_PERSON_WAIT="${SYSEMBLE_E2E_PERSON_WAIT:-300}"

mv_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
mv_add() { MV_PROBLEMS="$MV_PROBLEMS $*;"; }
# A judge prints what is wrong, or nothing.
mv_found() { # where problem-text
  [ -z "$2" ] || mv_add "$1: $2"
}
mv_done() {
  if [ -z "$MV_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    cp "$SYSEMBLE_HOME/workspaces/$MV_ENV/logs/helper.log" "$TMP/evidence/failure-$ID/workspace-helper.log" 2>/dev/null
    fail "$MV_PROBLEMS"
  fi
}
mv_code() { jqr '.error.code // empty' "$OUT"; }
mv_value() { jqr "$1" "$OUT" 2>/dev/null; }

# One request as the app's user, its last frame in $OUT.
mv_user() { # method params
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  socket_call "$1" "$2" "$MV_SESSION" user >"$OUT" 2>"$TMP/evidence/cli-$CLI_SEQ.err"
  RC=$?
}

# One request over the runtime's socket that says it is the user's.
mv_claims_user() { # method params
  CLI_SEQ=$((CLI_SEQ + 1))
  OUT="$TMP/evidence/cli-$CLI_SEQ.out"
  python3 "$ROOT/tools/e2e/fixtures/m4/raw_socket.py" "$SOCKET" "$1" "$2" "$MV_SESSION" user \
    >"$OUT" 2>"$TMP/evidence/cli-$CLI_SEQ.err"
  RC=$?
}

# A command in the workspace over its login, under either control.
mv_login() { MH_ENV="$MV_ENV" mh_login "$1"; }

mv_need() {
  [ "$MV_READY" -eq 1 ] && return 0
  skip "the MV setup (R600) did not go through"
  return 1
}

mv_need_peer() {
  mv_need || return 1
  [ "$MV_EV_READY" -eq 1 ] && return 0
  skip "$1: the reader copy of the peer image is not ready: $MV_EV_WHY"
  return 1
}

mv_on_screen() { # what
  [ "$ON_SCREEN" -eq 1 ] && return 0
  skip "$1: needs a graphical session and a person, only with --on-screen"
  return 1
}

# ---------------------------------------------------------------- judges
# Each takes JSON or text and prints what is wrong with it; they ask nothing
# of the runtime (runtime_real_selftest.sh runs them on canned answers).

# The window part of a status answer, in one shape for both methods.
mv_window_of() { # env|target file
  case "$1" in
    env) jq -c '(.data // .result).display | {known: .window_known, as_of: .window_as_of, open: .window_open, fullscreen, resizes, width: .current_width, height: .current_height}' "$2" 2>/dev/null ;;
    target) jq -c '(.data // .result).window | {known, as_of, open, fullscreen, resizes, width: .current_width, height: .current_height}' "$2" 2>/dev/null ;;
  esac
}

mv_judge_window() { # state open fullscreen width height
  [ -n "$1" ] || { printf 'no window state'; return 0; }
  jq -rn --argjson s "$1" --argjson open "$2" --argjson full "$3" --argjson w "$4" --argjson h "$5" '
    [ (if $s.known == true then empty else "known=\($s.known), expected true" end),
      (if $s.open == $open then empty else "open=\($s.open), expected \($open)" end),
      (if $s.fullscreen == $full then empty else "fullscreen=\($s.fullscreen), expected \($full)" end),
      (if $s.resizes == false then empty else "resizes=\($s.resizes), expected false" end),
      (if $s.width == $w and $s.height == $h then empty else "current size \($s.width)x\($s.height), expected \($w)x\($h)" end),
      (if (($s.as_of // "") | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z$")) then empty else "as_of=\($s.as_of) is not a UTC time" end)
    ] | join(", ")' 2>/dev/null || printf 'not a window state: %s' "$1"
}

mv_judge_refusal() { # file code [next] [message] [details]
  local said got
  said=$(jqr '.error.code // empty' "$1")
  [ "$said" = "$2" ] || { printf 'code=[%s], expected %s: %s' "$said" "$2" "$(mv_show "$1" 200)"; return 0; }
  got=$(jqr '.error.next // empty' "$1")
  [ -z "${3:-}" ] || [ "$got" = "$3" ] || printf 'next=[%s], expected [%s] ' "$got" "$3"
  got=$(jqr '.error.message // empty' "$1")
  [ -z "${4:-}" ] || [ "$got" = "$4" ] || printf 'message=[%s], expected [%s] ' "$got" "$4"
  got=$(jq -cS '.error.details' "$1" 2>/dev/null)
  [ -z "${5:-}" ] || [ "$got" = "$5" ] || printf 'details=%s, expected %s ' "$got" "$5"
}

# Exactly these history rows, by their summaries, in order.
mv_judge_rows() { # rows-json method session actor target summary...
  local rows=$1 method=$2 session=$3 actor=$4 target=$5
  shift 5
  jq -rn --argjson rows "${rows:-null}" --arg method "$method" --arg session "$session" \
    --arg actor "$actor" --arg target "$target" '
    $ARGS.positional as $want
    | [ (if ([$rows[]?.summary] == $want) then empty else "history says \([$rows[]?.summary] | tojson), expected \($want | tojson)" end),
        ($rows[]? | select(.method != $method or .session != $session or .actor != $actor or .target != $target or .result != "ok")
          | "row \(.seq) is \({method, session, actor, target, result} | tojson)") ]
    | if $rows == null then error("no rows") else join(", ") end' --args "$@" 2>/dev/null || printf 'not history rows: %s' "$rows"
}

# The digest that a window event's history row must have.
mv_event_digest() { # kind cause
  printf '{"cause":"%s","kind":"%s"}' "$2" "$1" | shasum -a 256 | awk '{print $1}'
}

# What a guest received (hexadecimal) against a text; the Enter key arrives
# as a carriage return.
mv_judge_typed() { # want-file got-hex
  local want got
  want=$(od -An -tx1 -v "$1" | tr -d ' \n')
  got=$(printf '%s' "$2" | sed 's/../& /g; s/0d /0a /g; s/ //g')
  [ "$got" = "$want" ] && return 0
  python3 - "$want" "$got" <<'PY'
import sys
want, got = (bytes.fromhex(value) for value in sys.argv[1:3])
at = next((i for i, (a, b) in enumerate(zip(want, got)) if a != b), min(len(want), len(got)))
print("received %d characters, expected %d; the first difference is at %d: %r, expected %r" % (
    len(got), len(want), at, got[at:at + 12].decode("latin1"), want[at:at + 12].decode("latin1")), end="")
PY
}

mv_judge_rate() { # number
  case "$1" in ''|*[!0-9.]*) printf '[%s] is not a number' "$1"; return 0 ;; esac
  awk -v n="$1" 'BEGIN { exit !(n >= 20) }' || printf '%s changes a second, expected at least 20' "$1"
}

# Where the button of R612 is, in pixels: `x0 y0 x1 y1`. It is twelve cells
# wide and three high, around row R from column C of a console of ROWS by
# COLS cells.
mv_button_pixels() { # width height rows cols r c
  local cw=$(( $1 / $4 )) ch=$(( $2 / $3 ))
  printf '%d %d %d %d' "$(( ($6 - 1) * cw ))" "$(( ($5 - 2) * ch ))" "$(( ($6 + 11) * cw - 1 ))" "$(( ($5 + 1) * ch - 1 ))"
}

# ------------------------------------------------------- asking the runtime

mv_env_window() {
  run_cli_timeout 30 env status "$MV_ENV" --json
  mv_window_of env "$OUT"
}
mv_target_window() {
  run_cli_timeout 60 target status "$MV_ENV" --name "$MV_PEER" --json
  mv_window_of target "$OUT"
}
mv_state() { # env|target
  case "$1" in env) mv_env_window ;; *) mv_target_window ;; esac
}
mv_expect() { # env|target open fullscreen
  local w=$MV_WIDTH h=$MV_HEIGHT
  mv_found "$1 status" "$(mv_judge_window "$(mv_state "$1")" "$2" "$3" "$w" "$h")"
}

mv_method() { case "$1" in env) printf 'env.window' ;; *) printf 'target.window' ;; esac; }
mv_params() { # env|target action [fullscreen]
  jq -cn --arg env "$MV_ENV" --arg name "$MV_PEER" --arg which "$1" --arg action "$2" --arg full "${3:-}" \
    '{env: $env, action: $action} + (if $which == "env" then {} else {name: $name} end) + (if $full == "" then {} else {fullscreen: ($full == "true")} end)'
}

# From here on: the history rows after the last one there is now.
mv_mark() {
  run_cli_timeout 30 history --env "$MV_ENV" --limit 1000 --json
  MV_SEQ=$(jq -r '[.data.records[].seq] | max // 0' "$OUT" 2>/dev/null)
  case "$MV_SEQ" in ''|*[!0-9]*) MV_SEQ=0; mv_add "the history could not be read: $(mv_show "$OUT" 200)" ;; esac
}
mv_rows() { # method session
  run_cli_timeout 30 history --env "$MV_ENV" --method "$1" --limit 1000 --json
  jq -c --argjson seq "$MV_SEQ" --arg session "$2" \
    '[.data.records[] | select(.seq > $seq and .session == $session)]' "$OUT" 2>/dev/null
}
mv_rows_reach() { # method session count
  [ "$(mv_rows "$1" "$2" | jq -r 'length' 2>/dev/null)" -ge "$3" ] 2>/dev/null
}
# The rows of window events are written a moment after the event.
mv_expect_rows() { # method session actor summary...
  local method=$1 session=$2 actor=$3
  shift 3
  mv_until 5 mv_rows_reach "$method" "$session" "$#" || true
  mv_found "$method history of $session" "$(mv_judge_rows "$(mv_rows "$method" "$session")" "$method" "$session" "$actor" "$MV_ENV" "$@")"
}
# No window event has left a row: no window was open or closed.
mv_expect_no_events() { # what-was-done
  local method session n
  for method in env.window target.window; do
    for session in system ui:window; do
      n=$(mv_rows "$method" "$session" | jq -r 'length' 2>/dev/null)
      [ "$n" = 0 ] || mv_add "$1 left ${n:-unreadable} $method row(s) of $session although no window was open"
    done
  done
}

mv_until() { # seconds command...
  local deadline=$(( $(date +%s) + $1 ))
  shift
  while :; do
    "$@" && return 0
    [ "$(date +%s)" -ge "$deadline" ] && return 1
    sleep 1
  done
}

mv_take() {
  [ "$MV_OWNER" = user ] && return 0
  mv_user env.takeover "{\"env\":\"$MV_ENV\"}"
  [ "$(mv_value '.result.owner')" = user ] || return 1
  MV_OWNER=user
}
mv_give() {
  [ "$MV_OWNER" = agent ] && return 0
  mv_user env.handback "{\"env\":\"$MV_ENV\"}"
  [ "$(mv_value '.result.owner')" = agent ] || return 1
  MV_OWNER=agent
}

# ------------------------------------------------------------ the machines

mv_serial_log() { printf '%s/serial.log' "$(mp_peer_dir "$MV_PEER")"; }
mv_serial_has() { tr -d '\r' <"$(mv_serial_log)" 2>/dev/null | grep -qF -- "$1"; }
# A line for the root shell on the peer target's serial port.
mv_serial() { # line
  local params
  params=$(jq -cn --arg env "$MV_ENV" --arg name "$MV_PEER" --arg text "$1
" '{env: $env, name: $name, text: $text, to: "serial"}')
  if [ "$MV_OWNER" = user ]; then mv_user target.input "$params"; else mp_call target.input "$params"; fi
}

mv_peer_running() {
  run_cli_timeout 60 target status "$MV_ENV" --name "$MV_PEER" --json
  [ "$RC" -eq 0 ] && [ "$(mv_value '.data.state')" = running ]
}
mv_peer_up() {
  mv_peer_running && return 0
  mv_give || return 1
  mp_drop "$MV_PEER"
  run_cli_timeout 150 target up "$MV_ENV" --name "$MV_PEER" --file mp/peer-ev.yaml --json
  [ "$RC" -eq 0 ] || return 1
  run_cli_timeout 150 target wait "$MV_ENV" --name "$MV_PEER" --serial "root@" --timeout 120 --json
  [ "$RC" -eq 0 ]
}

mv_drop_all() {
  local name
  run_cli_timeout 60 target list "$MV_ENV" --json
  for name in $(jqr '.data.targets[]?.name' "$OUT" 2>/dev/null); do mp_drop "$name"; done
}

mv_frame_size() { # env|target -> WxH, as the user
  if [ "$1" = env ]; then
    mv_user env.frame "{\"env\":\"$MV_ENV\"}"
  else
    mv_user target.frame "{\"env\":\"$MV_ENV\",\"name\":\"$MV_PEER\"}"
  fi
  jqr '"\(.result.frame.width)x\(.result.frame.height)"' "$OUT"
}

mv_begin() {
  host_stop
  local suffix
  suffix=$(python3 -c 'import secrets; print(secrets.token_hex(3))')
  MV_ENV="mv-$suffix"
  MV_PLAIN_ENV="mvn-$suffix"
  MV_DIR="$TMP/mv"
  MV_REPO="$MV_DIR/repo"
  MV_ANSWER_FILE="${SYSEMBLE_E2E_ANSWER_FILE:-$MV_DIR/answer}"
  mkdir -p "$MV_DIR/home/images" "$MV_REPO/mp" "$MV_REPO/m2" "$MV_REPO/mv" "$MV_DIR/out" || return 1
  cp "$MV_FIX/desktop-window.sh" "$MV_REPO/mv/" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$MV_ENV
  MP_DIR=$MV_DIR
  MP_REPO=$MV_REPO
  MP_SESSION=$MV_SESSION
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$MV_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$MV_ENV" --repo "$MV_REPO" --display --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(mv_value '.data.result.state')" = ready ] || return 1
  return 0
}

mv_end() {
  if [ -n "$MV_ENV" ] && [ -n "$HOST_PID" ]; then
    mv_give || true
    mv_drop_all
    run_cli_timeout 120 env rm "$MV_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$MV_DIR" ] && chmod -R u+w "$MV_DIR/home/evidence" "$MV_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# ------------------------------------------- acceptance 18: never on screen

r600() {
  ID=R600
  if ! mv_begin; then fail "a workspace with a display did not start for the MV segment: $(mv_show "$OUT" 300) $(mv_show "$HOST_LOG" 300)"; return 0; fi
  MV_READY=1
  if ! mp_material; then
    MV_EV_WHY="the arm64 image: ${MP_WHY:-unknown}"
  elif ! mp_prepare_ev; then
    MV_EV_WHY=$MP_EV_WHY
  else
    MV_EV_READY=1
  fi
  mp_definitions
  # An emulated target that needs no image: an empty disk.
  cp "$ROOT/tools/e2e/fixtures/m2/targets/empty.yaml" "$MV_REPO/m2/t-empty.yaml"
  dd if=/dev/zero of="$MV_REPO/m2/empty.img" bs=1048576 count=0 seek=64 2>/dev/null
  if [ "$MV_EV_READY" -ne 1 ]; then fail "$MV_ENV is ready, the peer image is not: $MV_EV_WHY"; return 0; fi
  pass "$MV_ENV ready with a display; peer image $MP_IMAGE_NAME ($MP_HOW) with the reader"
}

# A workspace without a display has no window capability: no display device,
# no window state, no window to open, nothing about one in its log.
r601() {
  mv_need || return 0
  MV_PROBLEMS=""
  run_cli_timeout 400 env up --name "$MV_PLAIN_ENV" --repo "$MV_REPO" --cpus 2 --memory-mb 2048 --wait=300 --json
  [ "$RC" -eq 0 ] || { fail "R601 env up without a display rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  run_cli_timeout 30 env status "$MV_PLAIN_ENV" --json
  jq -e '.data.display == null' "$OUT" >/dev/null 2>&1 || mv_add "status has a display: $(jq -c '.data.display' "$OUT" 2>/dev/null)"
  local line; line=$(pgrep -fl "sysemble-vm serve.*$MV_PLAIN_ENV" 2>/dev/null | head -1)
  [ -n "$line" ] || mv_add "no helper line found for $MV_PLAIN_ENV"
  printf '%s' "$line" | grep -q -- '--display' && mv_add "the helper has --display: $line"
  # Row 4a comes before row 5: the agent is in control.
  mv_user env.window "{\"env\":\"$MV_PLAIN_ENV\",\"action\":\"open\"}"
  mv_found "env.window without a display" "$(mv_judge_refusal "$OUT" SYSEMBLE_INVALID_ARGUMENT '用带 display 的定义重新起' '这台工位没有显示器' null)"
  run_cli_timeout 90 env down "$MV_PLAIN_ENV" --json
  [ "$RC" -eq 0 ] || mv_add "env down rc=$RC $(mv_code)"
  local log="$SYSEMBLE_HOME/workspaces/$MV_PLAIN_ENV/logs/helper.log"
  if [ -f "$log" ]; then
    grep -Eq 'was shown|is on the screen' "$log" && mv_add "the helper's log speaks of a window on the screen: $(grep -E 'was shown|is on the screen' "$log" | head -2 | tr '\n' ' ')"
  else
    mv_add "no helper log at $log"
  fi
  run_cli_timeout 90 env rm "$MV_PLAIN_ENV" --json >/dev/null 2>&1 || true
  mv_done "R601 no display: no display in status, helper without --display, env.window refused (no display), no window in the helper's log"
}

r602() {
  mv_need_peer R602 || return 0
  MV_PROBLEMS=""
  mv_peer_up || { fail "R602 the peer target did not start rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  mv_expect env false false
  run_cli_timeout 30 env status "$MV_ENV" --json
  [ "$(jqr '"\(.data.display.width)x\(.data.display.height)"' "$OUT")" = "${MV_WIDTH}x${MV_HEIGHT}" ] \
    || mv_add "the baseline in env status is $(jq -c '.data.display' "$OUT" 2>/dev/null)"
  mv_expect target false false
  run_cli_timeout 150 target up "$MV_ENV" --name "$MV_EMULATED" --file m2/t-empty.yaml --json
  [ "$RC" -eq 0 ] || mv_add "the emulated target did not start rc=$RC $(mv_code): $(mv_show "$OUT" 300)"
  run_cli_timeout 60 target status "$MV_ENV" --name "$MV_EMULATED" --json
  jq -e '.data.backend == "emulated" and .data.window == null' "$OUT" >/dev/null 2>&1 \
    || mv_add "emulated target status: $(jq -c '{backend: .data.backend, window: .data.window}' "$OUT" 2>/dev/null)"
  mv_done "R602 env.status and the peer's target.status: known, not open, ${MV_WIDTH}x${MV_HEIGHT} as the baseline; no window for an emulated target"
}

r603() {
  mv_need_peer R603 || return 0
  MV_PROBLEMS=""
  local which method params
  for which in env target; do
    method=$(mv_method "$which"); params=$(mv_params "$which" open)
    mp_call "$method" "$params"
    mv_found "$method over the socket" "$(mv_judge_refusal "$OUT" SYSEMBLE_USER_IN_CONTROL)"
    mv_claims_user "$method" "$params"
    mv_found "$method over the socket as a self-declared user" "$(mv_judge_refusal "$OUT" SYSEMBLE_USER_IN_CONTROL)"
    # The agent is in control: row 5.
    mv_user "$method" "$params"
    mv_found "$method by the user while the agent is in control" "$(mv_judge_refusal "$OUT" SYSEMBLE_INVALID_ARGUMENT '先接管')"
  done
  # Row 4b, before row 5. R602 starts the emulated target; by itself this
  # check starts it here.
  run_cli_timeout 60 target status "$MV_ENV" --name "$MV_EMULATED" --json
  if [ "$RC" -ne 0 ]; then
    run_cli_timeout 150 target up "$MV_ENV" --name "$MV_EMULATED" --file m2/t-empty.yaml --json
  fi
  mv_user target.window "{\"env\":\"$MV_ENV\",\"name\":\"$MV_EMULATED\",\"action\":\"open\"}"
  mv_found "target.window of an emulated target" "$(mv_judge_refusal "$OUT" SYSEMBLE_INVALID_ARGUMENT '用工位页里的画面' '' \
    '{"available":"never","backend":"emulated","method":"target.window","package":null}')"
  mv_expect env false false
  mv_done "R603 both methods refused over the socket whoever asks, by the user without control (take over first), and for an emulated target; no window opened"
}

# The peer target's pointer: the corners of the screen as status gives it,
# as the guest's device reports them, and one pixel further refused.
r604() {
  mv_need_peer R604 || return 0
  MV_PROBLEMS=""
  mv_peer_up || { fail "R604 the peer target did not start rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  local state w h
  state=$(mv_target_window)
  w=$(printf '%s' "$state" | jq -r '.width // empty' 2>/dev/null); h=$(printf '%s' "$state" | jq -r '.height // empty' 2>/dev/null)
  case "$w$h" in ''|*[!0-9]*) fail "R604 target.status has no current size: $state"; return 0 ;; esac
  mv_serial "mp-events 20"
  run_cli_timeout 60 target wait "$MV_ENV" --name "$MV_PEER" --serial "MP-EV-READY" --timeout 30 --json
  [ "$RC" -eq 0 ] || { fail "R604 the reader did not start: $(mv_show "$OUT" 400)"; return 0; }
  run_cli_timeout 60 target input "$MV_ENV" --name "$MV_PEER" --pointer move:1,1 --pointer "click:$w,0" --json
  mv_found "a click at $w,0" "$(mv_judge_refusal "$OUT" SYSEMBLE_INVALID_ARGUMENT)"
  jqr '.error.message // empty' "$OUT" | grep -qF "${w}x${h}" || mv_add "the refusal does not name ${w}x${h}: $(jqr '.error.message' "$OUT")"
  run_cli_timeout 120 target input "$MV_ENV" --name "$MV_PEER" \
    --pointer "move:0,0" --pointer "move:$((w-1)),0" --pointer "move:0,$((h-1))" \
    --pointer "move:$((w-1)),$((h-1))" --pointer "move:$((w/2)),$((h/2))" \
    --pointer "click:$((w/2)),$((h/2))" --pointer scroll:2 --json
  [ "$RC" -eq 0 ] || { fail "R604 pointer actions rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  [ "$(jqr '"\(.data.screen.width)x\(.data.screen.height)"' "$OUT")" = "${w}x${h}" ] || mv_add "the receipt's screen is $(jq -c '.data.screen' "$OUT" 2>/dev/null), status says ${w}x${h}"
  run_cli_timeout 60 target wait "$MV_ENV" --name "$MV_PEER" --serial "MP-EV-END" --timeout 40 --json
  [ "$RC" -eq 0 ] || mv_add "the reader did not end: $(mv_show "$OUT" 200)"
  local frame; frame=$(mv_frame_size target)
  [ "$frame" = "${w}x${h}" ] || mv_add "the frame is $frame, status says ${w}x${h}"
  run_cli_timeout 30 target serial "$MV_ENV" --name "$MV_PEER" --tail 400 --json
  jqr '.data.text // empty' "$OUT" >"$MV_DIR/out/r604-serial.txt"
  local verdict
  verdict=$(python3 "$ROOT/tools/e2e/fixtures/mp/mp-events-check.py" "$MV_DIR/out/r604-serial.txt" "$w" "$h")
  case "$verdict" in OK*) ;; *) mv_add "$verdict" ;; esac
  mv_done "R604 pointer range ${w}x${h} in status, receipt, frame and refusal; ${verdict:0:200}"
}

mv_count_checkpoints() {
  run_cli_timeout 30 env checkpoint list "$MV_ENV" --json
  mv_value '.data.checkpoints | length'
}

r605() {
  mv_need || return 0
  MV_PROBLEMS=""
  local before after cp
  before=$(mv_count_checkpoints)
  mv_mark
  run_cli_timeout 60 env checkpoint "$MV_ENV" --json
  [ "$RC" -eq 0 ] || { fail "R605 env checkpoint rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  cp=$(mv_value '.data.checkpoint')
  [ "$(mv_value '.data.kind')" = manual ] || mv_add "kind=$(mv_value '.data.kind'), expected manual"
  checkpoint_phases_ok "$(mv_value '.data.freeze_ms')" "$(mv_value '.data.pause_ms')" "$(mv_value '.data.clone_ms')" \
    || mv_add "phases: $(jq -c '.data | {freeze_ms, pause_ms, clone_ms}' "$OUT" 2>/dev/null)"
  after=$(mv_count_checkpoints)
  [ "$after" = "$((before + 1))" ] || mv_add "checkpoints: $before before, $after after"
  mv_expect env false false
  mv_expect_no_events "the checkpoint"
  run_cli_timeout 60 env frame "$MV_ENV" --out "$MV_DIR/out/r605.png" --json
  [ "$RC" -eq 0 ] || mv_add "env frame after the checkpoint rc=$RC $(mv_code)"
  mv_done "R605 checkpoint $cp of a workspace with a display: one more checkpoint, no window, no window history, frame works"
}

r606() {
  mv_need || return 0
  MV_PROBLEMS=""
  mv_take || { fail "R606 takeover: $(mv_show "$OUT" 400)"; return 0; }
  mv_expect env false false
  mv_mark
  mv_give || { fail "R606 handback: $(mv_show "$OUT" 400)"; return 0; }
  [ -n "$(mv_value '.result.checkpoint // empty')" ] || mv_add "the handback has no checkpoint"
  [ "$(mv_value '.result.warnings | length')" = 0 ] || mv_add "handback warnings: $(jq -c '.result.warnings' "$OUT" 2>/dev/null)"
  mv_expect env false false
  mv_expect_no_events "the handback"
  run_cli_timeout 30 env exec "$MV_ENV" --json -- true
  [ "$RC" -eq 0 ] || mv_add "agent exec after the handback rc=$RC $(mv_code)"
  run_cli_timeout 60 env frame "$MV_ENV" --out "$MV_DIR/out/r606.png" --json
  [ "$RC" -eq 0 ] || mv_add "agent frame after the handback rc=$RC $(mv_code)"
  # The gate of the target's input is free again too.
  if [ "$MV_EV_READY" -eq 1 ] && mv_peer_running; then
    run_cli_timeout 60 target input "$MV_ENV" --name "$MV_PEER" --pointer move:5,5 --json
    [ "$RC" -eq 0 ] || mv_add "agent pointer after the handback rc=$RC $(mv_code): $(mv_show "$OUT" 200)"
  fi
  mv_done "R606 takeover and handback without a window: checkpoint, no warnings, no window history, the agent works on"
}

# A peer target that nobody opened a window of was never on the screen
# (R506's assertion).
r607() {
  mv_need_peer R607 || return 0
  MV_PROBLEMS=""
  mv_peer_up || { fail "R607 the peer target did not start rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  run_cli_timeout 90 target down "$MV_ENV" --name "$MV_PEER" --keep --json
  [ "$RC" -eq 0 ] || mv_add "down --keep rc=$RC $(mv_code)"
  local log; log="$(mp_peer_dir "$MV_PEER")/helper.log"
  grep -q 'display: never shown' "$log" 2>/dev/null \
    || mv_add "the helper's log does not say the window was never shown: $(tail -n 3 "$log" 2>/dev/null | tr '\n' ' ')"
  # Stopped: answered from the record.
  mv_expect target false false
  mp_drop "$MV_PEER"
  mv_done "R607 peer target without a window request: never shown; stopped, its status says known and not open"
}

r608() {
  mv_need || return 0
  MV_PROBLEMS=""
  mv_drop_all
  run_cli_timeout 30 env exec "$MV_ENV" --json -- sh -c 'echo kept > /home/dev/mv-restore'
  [ "$RC" -eq 0 ] || mv_add "writing the marker rc=$RC $(mv_code)"
  run_cli_timeout 60 env checkpoint "$MV_ENV" --json
  [ "$RC" -eq 0 ] || { fail "R608 env checkpoint rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  local cp; cp=$(mv_value '.data.checkpoint')
  run_cli_timeout 30 env exec "$MV_ENV" --json -- sh -c 'echo changed > /home/dev/mv-restore'
  mv_mark
  run_cli_timeout 200 env restore "$MV_ENV" "$cp" --json
  [ "$RC" -eq 0 ] || { fail "R608 env restore rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; }
  run_cli_timeout 60 env exec "$MV_ENV" --json -- cat /home/dev/mv-restore
  [ "$(mv_value '.data.stdout' | tr -d '\r\n')" = kept ] || mv_add "after the restore the marker is [$(mv_show "$OUT" 200)], expected kept"
  mv_expect env false false
  mv_expect_no_events "the restore"
  mh_desktop_wait "$MV_ENV" || mv_add "the desktop did not come back within 30 s"
  run_cli_timeout 60 env frame "$MV_ENV" --out "$MV_DIR/out/r608.png" --json
  [ "$RC" -eq 0 ] || mv_add "env frame after the restore rc=$RC $(mv_code)"
  mv_done "R608 restore to $cp: the file is back, no window, no window history, desktop and frame back"
}

# The machine of a sealed verdict has no window capability. Its log goes
# with its directory, so the log is held open and read to the end after the
# verdict was cancelled.
r609() {
  mv_need_peer R609 || return 0
  MV_PROBLEMS=""
  mv_drop_all
  cat >"$MV_REPO/mp/check-mv.yaml" <<'CHECK'
apiVersion: sysemble.dev/check/v1
target: mp/peer.yaml
steps:
  - boot: {}
  - wait: {serial: "NEVER-SEEN-BY-THE-MV-VERDICT", timeout: 120}
CHECK
  run_cli_timeout 30 verify "$MV_ENV" --file mp/check-mv.yaml --json
  local job; job=$(mv_value '.data.job // empty')
  if [ "$RC" -ne 0 ] || [ -z "$job" ]; then fail "R609 the verdict did not start rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 0; fi
  if ! mp_wait_progress "$job" "verdict machine ready" 300; then
    fail "R609 the verdict never said verdict machine ready: $(mv_show "$OUT" 400)"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    return 0
  fi
  local log="" d said=""
  for d in "$SYSEMBLE_HOME"/runners/*/peer/helper.log; do [ -f "$d" ] && log=$d; done
  if [ -n "$log" ] && exec 8<"$log"; then
    run_cli_timeout 60 job cancel "$job" --json
    wait_job_terminal "$job" 90 >/dev/null || mv_add "the cancelled verdict did not finish"
    mp_wait_no_peer_helper 30 || mv_add "a peer target helper is still running after the cancel"
    said=$(cat <&8)
    exec 8<&-
    printf '%s\n' "$said" >"$MV_DIR/out/r609-helper.log"
    printf '%s' "$said" | grep -q 'display: never shown' \
      || mv_add "the verdict machine's log does not say never shown: $(printf '%s' "$said" | tail -n 3 | tr '\n' ' ')"
  else
    mv_add "no log of the verdict's machine under runners/"
    run_cli_timeout 60 job cancel "$job" --json >/dev/null 2>&1 || true
    wait_job_terminal "$job" 90 >/dev/null || true
  fi
  mv_done "R609 the machine of a sealed verdict was never shown"
}

# ------------------------------------------------ acceptance 19: on screen

mv_say() { # DO|ASK text
  printf '     %-4s %s %s\n' "$1" "$ID" "$2"
}
mv_do() { mv_say DO "$1 (waiting up to $MV_PERSON_WAIT s)"; }

# A question that only somebody who looks at the screen can answer. The
# answer is one line in a file.
mv_ask() { # question answer-hint
  MV_ANSWER=""
  rm -f "$MV_ANSWER_FILE"
  mv_say ASK "$1  Answer with: echo $2 > $MV_ANSWER_FILE (waiting up to $MV_PERSON_WAIT s)"
  mv_until "$MV_PERSON_WAIT" test -s "$MV_ANSWER_FILE" || return 1
  MV_ANSWER=$(head -n 1 "$MV_ANSWER_FILE" | tr -d ' \r\n')
}
mv_confirm() { # question
  if ! mv_ask "$1" "yes|no"; then mv_add "nobody answered: $1"; return 0; fi
  [ "$MV_ANSWER" = yes ] || mv_add "answered [$MV_ANSWER]: $1"
}

# Open (or bring to the front) a window as the app does. Without a graphical
# session on this host the check is skipped.
mv_open() { # env|target [fullscreen]
  mv_user "$(mv_method "$1")" "$(mv_params "$1" open "${2:-}")"
  [ "$(mv_value '.result.open')" = true ] && return 0
  if [ "$(mv_code)" = SYSEMBLE_HOST_UNSUPPORTED ]; then
    skip "$ID: this host has no graphical session: $(mv_value '.error.message')"
  else
    fail "$ID $(mv_method "$1") open: $(mv_show "$OUT" 400)"
  fi
  return 1
}
mv_close() { # env|target
  mv_user "$(mv_method "$1")" "$(mv_params "$1" close)"
  [ "$(mv_value '.result.open')" = false ] || mv_add "$(mv_method "$1") close: $(mv_show "$OUT" 300)"
}

# What every on-screen check starts from: the switch, the machines, the user
# in control, no window open.
mv_stage() { # what [peer]
  mv_on_screen "$1" || return 1
  if [ "${2:-}" = peer ]; then
    mv_need_peer "$1" || return 1
    mv_peer_up || { fail "$ID the peer target did not start rc=$RC $(mv_code): $(mv_show "$OUT" 400)"; return 1; }
  else
    mv_need || return 1
  fi
  mh_desktop_wait "$MV_ENV" || { fail "$ID the desktop is not there"; return 1; }
  mv_take || { fail "$ID takeover: $(mv_show "$OUT" 400)"; return 1; }
  MV_PROBLEMS=""
  mv_user env.window "$(mv_params env close)"
  [ "${2:-}" != peer ] || mv_user target.window "$(mv_params target close)"
  return 0
}

mv_is() { # env|target jq-condition on the state
  mv_state "$1" | jq -e "$2" >/dev/null 2>&1
}
mv_wait_state() { # env|target jq-condition what
  mv_until "$MV_PERSON_WAIT" mv_is "$1" "$2" && return 0
  mv_add "within $MV_PERSON_WAIT s $3 did not happen"
  return 1
}

# The runtime's own copy of the window state, read without asking a helper
# or making a request that has to do with windows (a method of the test host).
mv_ledger_closed() {
  mv_user testhost.window "{\"env\":\"$MV_ENV\"}"
  jq -e '.result.snapshot.open == false and .result.gate == "closed"' "$OUT" >/dev/null 2>&1
}

# Whatever is typed into a guest goes, byte for byte, into a file there.
mv_reader() { # env|target
  if [ "$1" = env ]; then
    mv_login 'sh /work/mv/desktop-window.sh typed' >/dev/null 2>&1
    return $?
  fi
  MV_N=$((MV_N + 1))
  mv_serial "systemctl stop getty@tty1.service; [ -z \"\$MVR\" ] || kill \$MVR; sleep 1; printf '\\033[2J\\033[HMV: type here' >/dev/tty1; (stty raw -echo; exec cat) </dev/tty1 >>/tmp/mv-typed & MVR=\$!; sleep 1; echo MV-REA\"\"DY-$MV_N="
  mv_until 20 mv_serial_has "MV-READY-$MV_N="
}
mv_typed_reset() { # env|target
  if [ "$1" = env ]; then
    mv_login ': > /home/dev/mv-typed' >/dev/null 2>&1
    return $?
  fi
  MV_N=$((MV_N + 1))
  mv_serial ": >/tmp/mv-typed; echo MV-EMP\"\"TY-$MV_N="
  mv_until 20 mv_serial_has "MV-EMPTY-$MV_N="
}
mv_typed() { # env|target; the bytes so far, hexadecimal, in MV_HEX
  MV_HEX=""
  if [ "$1" = env ]; then
    mv_login 'od -An -tx1 -v /home/dev/mv-typed' >"$MV_DIR/out/typed.txt" 2>/dev/null || { MV_HEX=unreadable; return 1; }
    MV_HEX=$(tr -d ' \r\n' <"$MV_DIR/out/typed.txt")
    return 0
  fi
  MV_N=$((MV_N + 1))
  mv_serial "echo MV-TY\"\"PED-$MV_N=\$(od -An -tx1 -v /tmp/mv-typed | tr -d ' \\n')=END"
  if ! mv_until 20 mv_typed_line "$MV_N"; then MV_HEX=unreadable; return 1; fi
}
mv_typed_line() { # number
  local line
  line=$(tr -d '\r' <"$(mv_serial_log)" 2>/dev/null | sed -n "s/.*MV-TYPED-$1=\([0-9a-f]*\)=END.*/\1=/p" | tail -n 1)
  [ -n "$line" ] || return 1
  MV_HEX=${line%=}
}
mv_expect_typed() { # env|target want-file what
  sleep 1
  mv_typed "$1" || { mv_add "$3: what the guest received could not be read"; return 0; }
  mv_found "$3" "$(mv_judge_typed "$2" "$MV_HEX")"
}
mv_expect_nothing_typed() { # env|target what
  : >"$MV_DIR/out/nothing"
  mv_expect_typed "$1" "$MV_DIR/out/nothing" "$2"
}
mv_received() { # env|target bytes
  mv_typed "$1" || return 1
  [ "${#MV_HEX}" -ge "$(( $2 * 2 ))" ]
}

# This replaces what the person has in the clipboard.
mv_clipboard() { # file
  pbcopy <"$1" || mv_add "pbcopy failed"
}

r610() {
  mv_stage "opening the windows" peer || return 0
  local which method said
  for which in env target; do
    method=$(mv_method "$which"); said="window: open"
    [ "$which" = env ] || said="window: $MV_PEER open"
    mv_mark
    mv_open "$which" || return 0
    jq -e --argjson w "$MV_WIDTH" --argjson h "$MV_HEIGHT" \
      '.result | .fullscreen == false and .resizes == false and .width == $w and .height == $h' "$OUT" >/dev/null 2>&1 \
      || mv_add "$method result: $(jq -c '.result' "$OUT" 2>/dev/null)"
    mv_expect "$which" true false
    mv_expect_rows "$method" app user "$said"
    mv_expect_rows "$method" ui:window user
    mv_close "$which"
    mv_expect "$which" false false
    mv_expect_rows "$method" app user "$said" "${said%open}close"
  done
  mv_done "R610 both windows opened and closed: status follows, one history row for each request"
}

r611() {
  mv_stage "full screen" || return 0
  mv_mark
  mv_open env true || return 0
  mv_expect env true true
  mv_open env false || return 0
  mv_expect env true false
  mv_expect_rows env.window app user "window: open fullscreen on" "window: open fullscreen off"
  mv_mark
  mv_do "Put the window of $MV_ENV in full screen with its green button."
  mv_wait_state env '.fullscreen == true' "full screen by the window's button" || { mv_close env; mv_done ""; return 0; }
  mv_confirm "Is there a strip above the picture that names $MV_ENV and says that input goes to the guest, with no part of the picture under it?"
  mv_do "Leave full screen with the window's button or the system's gesture."
  mv_wait_state env '.fullscreen == false and .open == true' "leaving full screen" || true
  mv_expect_rows env.window ui:window user "进入全屏" "退出全屏"
  mv_close env
  mv_done "R611 full screen in and out, by request and by the window: status right each time, one history row each, the strip is there"
}

r612() {
  mv_stage "enlarging a window" peer || return 0
  local shape n r c rows cols box size
  # The button: drawn on the peer target's text console, where a row and a
  # column are a place in pixels.
  MV_N=$((MV_N + 1)); n=$MV_N
  mv_serial "systemctl stop getty@tty1.service; sleep 1; set -- \$(stty size </dev/tty1); r=\$((\$1 / 2)); c=\$((\$2 / 2 - 6)); printf '\\033[2J\\033[7m\\033[%d;%dH            \\033[%d;%dH[ CLICK ME ]\\033[%d;%dH            \\033[0m' \$((r - 1)) \$c \$r \$c \$((r + 1)) \$c >/dev/tty1; echo MV-BUT\"\"TON-$n=\$1,\$2,\$r,\$c="
  mv_until 20 mv_serial_has "MV-BUTTON-$n=" || { fail "R612 the button was not drawn"; return 0; }
  shape=$(tr -d '\r' <"$(mv_serial_log)" | sed -n "s/.*MV-BUTTON-$n=\([0-9,]*\)=.*/\1/p" | tail -n 1)
  IFS=, read -r rows cols r c <<<"$shape"
  case "$rows$cols$r$c" in ''|0*|*[!0-9]*) fail "R612 the console has no size: [$shape]"; return 0 ;; esac
  box=$(mv_button_pixels "$MV_WIDTH" "$MV_HEIGHT" "$rows" "$cols" "$r" "$c")
  local x0 y0 x1 y1
  read -r x0 y0 x1 y1 <<<"$box"

  mv_open env || return 0
  mv_open target || return 0
  mv_confirm "Drag a corner of each of the two windows ($MV_ENV and $MV_ENV / $MV_PEER) to make it larger and much wider. Is each picture enlarged in proportion, in the middle, with black at its sides?"
  local which
  for which in env target; do
    # The guest's size is not the window's.
    mv_expect "$which" true false
    size=$(mv_frame_size "$which")
    [ "$size" = "${MV_WIDTH}x${MV_HEIGHT}" ] || mv_add "the $which frame beside the large window is $size, status says ${MV_WIDTH}x${MV_HEIGHT}"
  done
  # Beside a window the other way in is shut.
  mv_user target.input "{\"env\":\"$MV_ENV\",\"name\":\"$MV_PEER\",\"pointer\":[\"move:1,1\"]}"
  mv_found "target.input beside the window" "$(mv_judge_refusal "$OUT" SYSEMBLE_BUSY '在窗口里操作，或先关窗口')"
  cp "$(mv_serial_log)" "$MV_DIR/out/r612-before.txt" 2>/dev/null
  local skipped; skipped=$(wc -c <"$MV_DIR/out/r612-before.txt" | tr -d ' ')
  mv_serial "mp-events $((MV_PERSON_WAIT + 60)) & MVE=\$!"
  mv_until 20 mv_new_serial "$skipped" 'MP-EV-READY' || mv_add "the pointer reader did not start"
  mv_do "In the enlarged window of $MV_ENV / $MV_PEER, click once on the bar that says CLICK ME."
  mv_until "$MV_PERSON_WAIT" mv_new_serial "$skipped" '^E 1 272 0' || mv_add "within $MV_PERSON_WAIT s no click reached the guest"
  mv_close env
  mv_close target
  # The same place by the coordinates of the frame.
  mv_user target.input "{\"env\":\"$MV_ENV\",\"name\":\"$MV_PEER\",\"pointer\":[\"click:$(( (x0 + x1) / 2 )),$(( (y0 + y1) / 2 ))\"]}"
  size=$(jqr '"\(.result.screen.width)x\(.result.screen.height)"' "$OUT")
  [ "$size" = "${MV_WIDTH}x${MV_HEIGHT}" ] || mv_add "the pointer's range is $size, status and frame say ${MV_WIDTH}x${MV_HEIGHT}: $(mv_show "$OUT" 200)"
  sleep 1
  mv_serial "kill \$MVE"
  tail -c "+$((skipped + 1))" "$(mv_serial_log)" >"$MV_DIR/out/r612-serial.txt"
  local verdict
  # shellcheck disable=SC2086 # the four pixels are four arguments
  verdict=$(python3 "$MV_FIX/mv-click-check.py" "$MV_DIR/out/r612-serial.txt" "$MV_WIDTH" "$MV_HEIGHT" $box 2)
  case "$verdict" in OK*) ;; *) mv_add "$verdict" ;; esac
  mv_done "R612 enlarged windows: in proportion; frame, status and pointer range all ${MV_WIDTH}x${MV_HEIGHT}; clicks hit: $verdict"
}
mv_new_serial() { # bytes-to-pass pattern
  tail -c "+$(($1 + 1))" "$(mv_serial_log)" 2>/dev/null | tr -d '\r' | grep -Eq -- "$2"
}

r613() {
  mv_stage "the close button" || return 0
  mv_open env || return 0
  mv_mark
  mv_do "Click the close button of the window of $MV_ENV."
  if ! mv_until "$MV_PERSON_WAIT" mv_ledger_closed; then
    mv_add "within $MV_PERSON_WAIT s the window was not closed"
    mv_close env
    mv_done ""
    return 0
  fi
  # Nothing has been asked about the window since; this is the next status.
  mv_expect env false false
  mv_expect_rows env.window ui:window user "窗口关闭了（关闭按钮）"
  mv_expect_rows env.window app user
  local digest; digest=$(mv_rows env.window ui:window | jq -r '.[0].params_sha256 // empty' 2>/dev/null)
  [ "$digest" = "$(mv_event_digest close window)" ] || mv_add "params_sha256=$digest is not the digest of the event"
  run_cli_timeout 30 env status "$MV_ENV" --json
  [ "$(mv_value '.data.state')" = ready ] || mv_add "the workspace is $(mv_value '.data.state') after its window was closed"
  mv_done "R613 close button: the next status says not open, one history row from the window, the workspace runs on"
}

r614() {
  mv_stage "typing a text with line breaks" || return 0
  local text="$MV_DIR/out/r614-text"
  printf 'echo "MV one"\nLine 2: A-Z {a|b} ~$HOME\n\tthree' >"$text"
  mv_reader env || { fail "R614 the terminal in the workspace did not start"; return 0; }
  mv_open env || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  mv_mark
  mv_clipboard "$text"
  mv_do "Click into the terminal in the window, then choose Edit > type the text of the clipboard. A sheet appears: read it, then confirm it."
  mv_until "$MV_PERSON_WAIT" mv_rows_reach env.window ui:window 1 || mv_add "within $MV_PERSON_WAIT s nothing was typed"
  mv_expect_typed env "$text" "the text"
  mv_expect_rows env.window ui:window user "敲入了 $(wc -m <"$text" | tr -d ' ') 个字符"
  mv_rows env.window ui:window | grep -q 'MV one' && mv_add "the history has the text"
  mv_confirm "Did the sheet come before anything was typed, and did it give the number of lines and say that each line is run as if Enter was pressed?"
  mv_close env
  mv_done "R614 a text with two line breaks typed after the sheet was confirmed: the same characters in the guest, one history row with their number only"
}

r615() {
  mv_stage "the two shortcuts" || return 0
  local text="$MV_DIR/out/r615-text"
  # No capital V in it: one in the guest would be the shortcut's.
  printf 'shortcut text 123' >"$text"
  mv_reader env || { fail "R615 the terminal in the workspace did not start"; return 0; }
  mv_open env || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  mv_mark
  mv_clipboard "$text"
  mv_do "Click into the terminal in the window, then press Command-Shift-V."
  mv_until "$MV_PERSON_WAIT" mv_rows_reach env.window ui:window 1 || mv_add "within $MV_PERSON_WAIT s nothing was typed"
  mv_expect_typed env "$text" "after Command-Shift-V"
  mv_open env true || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  mv_do "The window is in full screen: press Control-Command-F."
  mv_wait_state env '.fullscreen == false and .open == true' "leaving full screen" || true
  mv_expect_nothing_typed env "after Control-Command-F"
  mv_close env
  mv_done "R615 Command-Shift-V types the clipboard and Control-Command-F leaves full screen; neither key reached the guest"
}

# The same 600 characters ten times: every printable character of the
# table, in changing neighbourhoods.
mv_long_text() { # file
  python3 - "$1" <<'PY'
import sys
table = [chr(code) for code in range(32, 127)]
text = "".join(table[(i * 37 + i // 95) % 95] for i in range(600))
open(sys.argv[1], "w", encoding="ascii", newline="").write(text)
PY
}

mv_type_often() { # env|target where
  local which=$1 method text="$MV_DIR/out/long-text" round wrong=0
  method=$(mv_method "$which")
  mv_long_text "$text"
  mv_reader "$which" || { fail "$ID the reader in the guest did not start"; return 0; }
  mv_open "$which" || return 0
  mv_mark
  mv_clipboard "$text"
  for round in 1 2 3 4 5 6 7 8 9 10; do
    mv_typed_reset "$which" || mv_add "round $round: the reader's file could not be emptied"
    mv_do "Round $round of 10: click into $2, press Command-Shift-V once and wait about ten seconds."
    if ! mv_until "$MV_PERSON_WAIT" mv_rows_reach "$method" ui:window "$round"; then
      mv_add "round $round: within $MV_PERSON_WAIT s nothing was typed"
      break
    fi
    sleep 1
    mv_typed "$which" || MV_HEX=""
    local said; said=$(mv_judge_typed "$text" "$MV_HEX")
    [ -z "$said" ] || { wrong=$((wrong + 1)); mv_add "round $round: $said"; }
  done
  local prefix=""; [ "$which" = env ] || prefix="$MV_PEER: "
  local one="${prefix}敲入了 600 个字符"
  mv_expect_rows "$method" ui:window user "$one" "$one" "$one" "$one" "$one" "$one" "$one" "$one" "$one" "$one"
  mv_close "$which"
  mv_done "$ID 600 characters ten times into $2: the same every time"
}

r616() {
  mv_stage "600 characters ten times into the workspace" || return 0
  mv_type_often env "the terminal in the window of $MV_ENV"
}

r617() {
  mv_stage "600 characters ten times into the peer target" peer || return 0
  mv_type_often target "the window of $MV_ENV / $MV_PEER"
}

r618() {
  mv_stage "a copied file in the clipboard" || return 0
  local file="$MV_DIR/out/copy-this-file.txt"
  printf 'not to be typed\n' >"$file"
  mv_reader env || { fail "R618 the terminal in the workspace did not start"; return 0; }
  mv_open env || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  mv_mark
  mv_confirm "In Finder select $file and press Command-C. Then click the title of the window of $MV_ENV and choose Edit > type the text of the clipboard. Does the window say that there is no text?"
  mv_expect_nothing_typed env "with a copied file in the clipboard"
  mv_expect_rows env.window ui:window user
  mv_close env
  mv_done "R618 a file copied in Finder is not typed: the window says so, 0 bytes in the guest, no history row"
}

r619() {
  mv_stage "the rate of the picture" || return 0
  mv_login 'sh /work/mv/desktop-window.sh draw' >/dev/null 2>&1 || { fail "R619 the drawing terminal did not start"; return 0; }
  mv_open env || return 0
  sleep 2
  local seen rate how="counted in the frames of env.frame"
  seen=$(python3 "$MV_FIX/mv-frame-rate.py" "$(dirname "$SOCKET")/user-door.sock" "$MV_ENV" 5 4 2>&1)
  rate=$(printf '%s' "$seen" | jq -r '.changes // empty' 2>/dev/null)
  if [ -n "$(mv_judge_rate "$rate")" ]; then
    # Frames may not be had fast enough to see 20 changes: then this says
    # nothing about the screen, and somebody at the screen has to.
    if mv_ask "env.frame showed only $seen a second, which may be its own limit. Count the different pictures the window shows in one second: in a recording of 5 seconds, or as the changes of the machine's surface on the host (whole number)." "NUMBER"; then
      rate=$MV_ANSWER; how="counted at the screen; env.frame: $seen"
      mv_found "the count" "$(mv_judge_rate "$rate")"
    else
      mv_add "env.frame showed $seen a second and nobody gave a count"
    fi
  fi
  mv_login 'sh /work/mv/desktop-window.sh stop' >/dev/null 2>&1 || true
  mv_close env
  mv_done "R619 an even load in a window on the screen: $rate changes a second ($how)"
}

r620() {
  mv_stage "a checkpoint while a key is held" || return 0
  mv_reader env || { fail "R620 the terminal in the workspace did not start"; return 0; }
  mv_open env || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  mv_mark
  mv_do "Click into the terminal in the window, then hold down the J key until the window is gone."
  if ! mv_until "$MV_PERSON_WAIT" mv_received env 20; then
    mv_add "within $MV_PERSON_WAIT s the guest did not receive 20 characters"
    mv_close env
    mv_done ""
    return 0
  fi
  mv_user env.checkpoint "{\"env\":\"$MV_ENV\"}"
  local cp at_once later saved
  cp=$(mv_value '.result.checkpoint // empty')
  [ -n "$cp" ] || { fail "R620 env.checkpoint: $(mv_show "$OUT" 400)"; return 0; }
  mv_typed env; at_once=$MV_HEX
  mv_expect env false false
  mv_expect_rows env.window system system "窗口关闭了（检查点）"
  # The window went first: its row is older than the checkpoint's.
  local closed taken
  closed=$(mv_rows env.window system | jq -r '.[0].seq // empty' 2>/dev/null)
  taken=$(mv_rows env.checkpoint app | jq -r '.[0].seq // empty' 2>/dev/null)
  [ -n "$closed" ] && [ -n "$taken" ] && [ "$closed" -lt "$taken" ] || mv_add "history order: window closed at [$closed], checkpoint at [$taken]"
  sleep 3
  mv_typed env; later=$MV_HEX
  [ "$later" = "$at_once" ] || mv_add "after the checkpoint the guest received $(( (${#later} - ${#at_once}) / 2 )) more character(s)"
  # What is on the checkpoint's disk, seen from a workspace made from it.
  mv_drop_after_control || mv_add "the control could not be given back: $(mv_show "$OUT" 300)"
  local copy="$MV_ENV-k"
  run_cli_timeout 400 env up --name "$copy" --from "$MV_ENV:$cp" --cpus 2 --memory-mb 2048 --wait=300 --json
  if [ "$RC" -eq 0 ]; then
    run_cli_timeout 30 env exec "$copy" --json -- od -An -tx1 -v /home/dev/mv-typed
    saved=$(mv_value '.data.stdout' | tr -d ' \r\n')
    [ "$saved" = "$later" ] || mv_add "the checkpoint's disk has $(( ${#saved} / 2 )) character(s), the machine that went on has $(( ${#later} / 2 ))"
  else
    mv_add "no workspace from $cp rc=$RC $(mv_code): $(mv_show "$OUT" 300)"
  fi
  run_cli_timeout 120 env rm "$copy" --json >/dev/null 2>&1 || true
  # No key is stuck: one key gives one small letter.
  mv_take || mv_add "second takeover: $(mv_show "$OUT" 300)"
  mv_open env || return 0
  mv_typed_reset env || mv_add "the reader's file could not be emptied"
  printf 'a' >"$MV_DIR/out/r620-key"
  mv_do "Click into the terminal in the window, then press the A key once."
  mv_until "$MV_PERSON_WAIT" mv_received env 1 || mv_add "within $MV_PERSON_WAIT s no key reached the guest"
  sleep 2
  mv_expect_typed env "$MV_DIR/out/r620-key" "one key after the checkpoint"
  mv_close env
  mv_done "R620 checkpoint $cp with a key held: the window closed first, the same $(( ${#later} / 2 )) characters on its disk and in the machine that went on, none came later, no key stuck"
}
# The agent in control and no target in the way of a third machine's memory.
mv_drop_after_control() {
  mv_give || return 1
  mv_drop_all
}

r621() {
  mv_stage "handing back with the windows open" peer || return 0
  mv_open env || return 0
  mv_open target || return 0
  mv_mark
  mv_give || { fail "R621 handback: $(mv_show "$OUT" 400)"; return 0; }
  [ "$(mv_value '.result.warnings | length')" = 0 ] || mv_add "handback warnings: $(jq -c '.result.warnings' "$OUT" 2>/dev/null)"
  # The rows are there when the handback answers: no waiting here.
  mv_found "env.window history" "$(mv_judge_rows "$(mv_rows env.window system)" env.window system system "$MV_ENV" "窗口关闭了（交还）")"
  mv_found "target.window history" "$(mv_judge_rows "$(mv_rows target.window system)" target.window system system "$MV_ENV" "$MV_PEER: 窗口关闭了（交还）")"
  mv_expect env false false
  mv_expect target false false
  run_cli_timeout 30 env status "$MV_ENV" --json
  [ "$(mv_value '.data.owner')" = agent ] || mv_add "owner=$(mv_value '.data.owner'), expected agent"
  run_cli_timeout 60 env frame "$MV_ENV" --out "$MV_DIR/out/r621.png" --json
  [ "$(jqr '"\(.data.frame.width)x\(.data.frame.height)"' "$OUT")" = "${MV_WIDTH}x${MV_HEIGHT}" ] \
    || mv_add "the agent's frame is $(jq -c '.data.frame' "$OUT" 2>/dev/null), status says ${MV_WIDTH}x${MV_HEIGHT}"
  mv_confirm "Are both windows gone from the screen?"
  mv_done "R621 handback with two windows open: both closed, their rows written, the agent in control, frame ${MV_WIDTH}x${MV_HEIGHT}"
}

# ---------------------------------------------------------------- the run

mv_check() {
  local started; started=$(now_ms)
  local before=$((PASS + FAIL + SKIP))
  check "$@"
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

mv_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,MV,*|*,R6[0-9][0-9],*) return 0 ;;
  esac
  return 1
}

mv_segment_run() {
  mv_wanted || return 0
  printf '\n--- MV segment (the native window 0027, first package V1) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r600
  printf '     %-4s took %s s\n' R600 "$(( ($(now_ms) - started) / 1000 ))"
  mv_check R601 "no window capability, never shown" r601
  mv_check R602 "window state without a window" r602
  mv_check R603 "who may ask for a window" r603
  mv_check R604 "pointer range of a peer target" r604
  mv_check R605 "checkpoint with a display" r605
  mv_check R606 "handback with a display" r606
  mv_check R607 "peer target never shown" r607
  mv_check R608 "restore with a display" r608
  mv_check R609 "verdict machine never shown" r609
  mv_check R610 "on screen: open and close" r610
  mv_check R611 "on screen: full screen" r611
  mv_check R612 "on screen: enlarge and click" r612
  mv_check R613 "on screen: close button" r613
  mv_check R614 "on screen: type lines" r614
  mv_check R615 "on screen: shortcuts" r615
  mv_check R616 "on screen: 600 characters, workspace" r616
  mv_check R617 "on screen: 600 characters, peer target" r617
  mv_check R618 "on screen: copied file" r618
  mv_check R619 "on screen: picture rate" r619
  mv_check R620 "on screen: checkpoint with a key held" r620
  mv_check R621 "on screen: handback" r621
  mv_end
  MV_SECONDS=$(( ($(now_ms) - started) / 1000 ))
  printf 'MV segment took %s s\n' "$MV_SECONDS"
}
